import io
import json

import httpx
from PIL import Image

from app.providers.public_data.pill_id import PillIdApiClient, to_identity
from app.providers.vision.qwen import QwenVision, prepare_image, to_look
from app.repositories.pill_identities import InMemoryPillIdentitiesRepository
from app.rules.pill_match import Look, Pill, color_set, form_kind, imprint_key, needs_refresh, score_pill
from app.schemas.pill import PillIdentity, PillLook
from app.services.pill_photo import find_candidates, refresh_all
from tests.conftest import assert_error, assert_ok


def _png() -> bytes:
    buf = io.BytesIO()
    Image.new("RGB", (40, 20), "white").save(buf, format="PNG")
    return buf.getvalue()


def test_prepare_image_reads_heic():
    """아이폰 기본 사진(HEIC)도 연다 — main.py가 pillow-heif를 등록한다 (API로 바로 올린 HEIC용)"""
    import app.main  # noqa: F401 — HEIC 열기 등록
    buf = io.BytesIO()
    Image.new("RGB", (40, 80), "white").save(buf, format="HEIF")
    out = Image.open(io.BytesIO(prepare_image(buf.getvalue())))
    assert out.format == "JPEG" and out.size == (40, 80)


# ─── 규칙 ───

def test_imprint_key_removes_mark_words():
    assert imprint_key("V분할선T") == "VT"
    assert imprint_key("TONEX-F 마크") == "TONEXF"
    assert imprint_key(" yh ") == "YH"


def test_color_and_form_helpers():
    assert color_set("초록, 투명") == {"초록"}
    assert form_kind("연질캡슐제, 액상") == "연질캡슐"
    assert form_kind("경질캡슐제, 산제") == "경질캡슐"
    assert form_kind("필름코팅정") == "정제"


def test_score_full_match_is_100():
    pill = Pill(print_front="YH", print_back="LT", drug_shape="원형", color_front="노랑", line_front="", form_name="필름코팅정")
    m = score_pill(Look("YH", "원형", "노랑", "없음", "정제"), Look("LT", "원형", "노랑", "없음", "정제"), pill)
    assert m.score == 100 and "각인" in m.matched


def test_score_handles_flipped_sides():
    """앞뒤를 바꿔 찍어도 각인이 맞는다."""
    pill = Pill(print_front="YH", print_back="LT")
    assert score_pill(Look("LT"), Look("YH"), pill).matched == ("각인",)
    # 한 면만 찍었으면 앞·뒤 중 닮은 쪽
    assert score_pill(Look("LT"), None, pill).score == 60


def test_score_unread_fields_are_not_different():
    m = score_pill(Look("YH"), None, Pill(print_front="YH", drug_shape="원형", color_front="노랑"))
    assert m.different == ()


def test_wrong_shape_lowers_score_but_keeps_candidate():
    m = score_pill(Look("YH", "타원형", "노랑"), None, Pill(print_front="YH", drug_shape="원형", color_front="노랑"))
    assert m.score == 75 and "모양" in m.different


def test_capsule_kind_and_oval_oblong_are_not_told_apart():
    """AI가 연질캡슐을 경질캡슐·장방형으로 읽어도 모양·제형이 맞는다 (실측: 맥시부펜콜드연질캡슐 MXD)."""
    pill = Pill(print_front="MXD", drug_shape="타원형", color_front="주황, 투명", form_name="연질캡슐제, 액상")
    m = score_pill(Look("MXD", "장방형", "주황", "없음", "경질캡슐"), None, pill)
    assert m.score == 100 and m.different == ()
    # 정제는 그대로 엄격하게
    tablet = Pill(print_front="MXD", drug_shape="타원형", form_name="필름코팅정")
    assert "모양" in score_pill(Look("MXD", "장방형", form="정제"), None, tablet).different
    # 캡슐 사진이 정제와 견줘지면 타원형·장방형을 같게 보지 않는다
    assert "모양" in score_pill(Look("MXD", "장방형", form="연질캡슐"), None, tablet).different


def test_find_candidates_without_imprint_capsule_includes_both_shapes():
    repo = InMemoryPillIdentitiesRepository([
        PillIdentity(item_seq="1", item_name="가 (예시)", drug_shape="타원형", color_front="주황", form_name="연질캡슐제"),
        PillIdentity(item_seq="2", item_name="나 (예시)", drug_shape="장방형", color_front="주황", form_name="경질캡슐제"),
        PillIdentity(item_seq="3", item_name="다 (예시)", drug_shape="원형", color_front="주황", form_name="연질캡슐제"),
    ])
    found, _ = find_candidates(repo, PillLook(shape="장방형", color="주황", form="경질캡슐"), None)
    assert {c.item_seq for c in found} == {"1", "2"}


def test_no_imprint_photo_gets_no_imprint_points():
    """각인을 못 읽은 사진은 각인 없는 약이라도 각인 점수를 주지 않는다 (최고 40점)."""
    m = score_pill(Look(shape="원형", color="하양"), None, Pill(drug_shape="원형", color_front="하양"))
    assert m.score == 30 and "각인" not in m.matched + m.different


def test_needs_refresh():
    assert needs_refresh(None, None)  # 후보 없음, 받은 적 없음
    assert needs_refresh(50, 8)
    assert not needs_refresh(50, 3)  # 7일 안
    assert not needs_refresh(80, 30)  # 점수 높음
    assert not needs_refresh(30, 30, imprint_read=False)  # 각인 없는 사진은 자료가 있으면 다시 받지 않음
    assert needs_refresh(30, None, imprint_read=False)


# ─── 후보 찾기 ───

def test_find_candidates_by_imprint_ignores_shape_filter():
    """각인을 읽었으면 모양이 틀려도 후보에 남는다 (사용자 결정: 점수만)."""
    repo = InMemoryPillIdentitiesRepository([
        PillIdentity(item_seq="1", item_name="가 (예시)", print_front="AB", drug_shape="원형", color_front="하양"),
        PillIdentity(item_seq="2", item_name="나 (예시)", print_front="ZZ", drug_shape="타원형", color_front="하양"),
    ])
    found, no_imprint = find_candidates(repo, PillLook(imprint="AB", shape="타원형", color="하양"), None)
    assert not no_imprint
    assert [c.item_seq for c in found] == ["1"]


def test_find_candidates_without_imprint_filters_by_look():
    repo = InMemoryPillIdentitiesRepository([
        PillIdentity(item_seq="1", item_name="가 (예시)", drug_shape="원형", color_front="하양"),
        PillIdentity(item_seq="2", item_name="나 (예시)", drug_shape="원형", color_front="노랑"),
    ])
    found, no_imprint = find_candidates(repo, PillLook(shape="원형", color="하양"), None)
    assert no_imprint and [c.item_seq for c in found] == ["1"]
    # 모양도 색도 못 읽으면 후보 없음
    assert find_candidates(repo, PillLook(), None)[0] == []


def test_refresh_all_pages_and_upserts():
    pages = {
        1: [PillIdentity(item_seq="1", item_name="가"), PillIdentity(item_seq="2", item_name="나")],
        2: [PillIdentity(item_seq="2", item_name="나 바뀜")],
    }

    class Client:
        def fetch_page(self, page, rows):
            return 3, pages.get(page, [])

    repo = InMemoryPillIdentitiesRepository()
    refresh_all(Client(), repo, rows=2)
    assert repo.count() == 2 and repo.last_refresh() is not None
    assert repo.find_by_look(set(), set()) and {p.item_name for p in repo.find_by_look(set(), set())} == {"가", "나 바뀜"}


# ─── 외부 연동 (가짜 응답) ───

def test_pill_id_client_parses_page():
    item = {"ITEM_SEQ": "200808877", "ITEM_NAME": "예시정", "PRINT_FRONT": "YH", "PRINT_BACK": None,
            "DRUG_SHAPE": "원형", "COLOR_CLASS1": "노랑", "FORM_CODE_NAME": "필름코팅정"}
    transport = httpx.MockTransport(lambda req: httpx.Response(200, json={"body": {"totalCount": 1, "items": [item]}}))
    total, pills = PillIdApiClient("https://example.test/svc", "key", 5, transport).fetch_page(1)
    assert total == 1 and pills[0].print_front == "YH" and pills[0].print_back == ""
    assert to_identity({"ITEM_NAME": "번호 없음"}) is None


def test_qwen_vision_reads_json_and_drops_unknown_values():
    answer = {"form": "soft capsule", "shape": "oval", "colors": ["yellow", "gold"], "imprint": " MODC ", "score_line": "none"}
    sent = {}

    def handler(req):
        sent.update(json.loads(req.content))
        return httpx.Response(200, json={"choices": [{"message": {"content": json.dumps(answer, ensure_ascii=False)}}]})

    look = QwenVision("http://llm.test/v1", "qwen-vl", 5, httpx.MockTransport(handler)).read_pill(_png())
    # 영어 값을 식약처 한국어 이름으로 바꾸고, 목록 밖 값(gold)은 버린다
    assert look == PillLook(imprint="MODC", shape="타원형", color="노랑", line="없음", form="연질캡슐")
    assert sent["model"] == "qwen-vl" and sent["response_format"]["type"] == "json_schema"
    assert to_look({"shape": "star"}).shape == ""
    # AI가 읽은 모양을 덮어쓰지 않는다 (캡슐 모양은 점수 매길 때 맞춤)
    assert to_look({"form": "hard capsule", "shape": "oval"}).shape == "타원형"


# ─── API ───

def test_identify_pill_returns_candidates(client, auth_headers):
    files = {"front": ("front.jpg", _png(), "image/png")}
    body = assert_ok(client.post("/api/v1/pills/identify", files=files, headers=auth_headers))
    assert body["front"]["imprint"] == "EX" and body["back"] is None
    assert body["candidates"][0]["item_name"] == "해열진통정 500mg (예시)"
    assert body["candidates"][0]["score"] == 100
    assert body["refreshing"] is False  # mock이면 다시 받지 않는다


def test_identify_pill_with_back_photo(client, auth_headers):
    files = {"front": ("front.jpg", _png(), "image/png"), "back": ("back.jpg", _png(), "image/png")}
    body = assert_ok(client.post("/api/v1/pills/identify", files=files, headers=auth_headers))
    assert body["back"] is not None


def test_identify_pill_requires_front_and_image(client, auth_headers):
    assert client.post("/api/v1/pills/identify", headers=auth_headers).status_code == 422
    files = {"front": ("a.txt", b"hello", "text/plain")}
    assert_error(client.post("/api/v1/pills/identify", files=files, headers=auth_headers), 400, "INVALID_FILE")

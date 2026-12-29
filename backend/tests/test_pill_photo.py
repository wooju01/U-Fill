import base64
import io
import json

import httpx
import pytest
from PIL import Image

from app.providers.public_data.pill_id import PillIdApiClient, to_identity
from app.core.exceptions import AppError
from app.providers.vision.llamacpp import LlamaVision, brightness, prepare_image, to_imprint, to_look
from app.repositories.pill_identities import InMemoryPillIdentitiesRepository
from app.rules.pill_match import Look, Pill, color_set, form_kind, imprint_key, light_plan, needs_refresh, score_pill
from app.schemas.pill import PillIdentity, PillLook
from app.services import pill_photo as service
from app.services.pill_photo import find_candidates, refresh_all, search
from tests.conftest import assert_error, assert_ok


@pytest.fixture(autouse=True)
def _agree_before_photo_api(request):
    """API를 부르는 테스트는 건강정보 동의를 먼저 한다 (사진 분석은 동의가 있어야 한다, 2026-12-29)."""
    if "auth_headers" in request.fixturenames:
        request.getfixturevalue("health_consent")


def _png(color="white", size=(40, 20)) -> bytes:
    buf = io.BytesIO()
    Image.new("RGB", size, color).save(buf, format="PNG")
    return buf.getvalue()


def test_prepare_image_reads_heic():
    """아이폰 기본 사진(HEIC)도 연다 — main.py가 pillow-heif를 등록한다 (API로 바로 올린 HEIC용)"""
    import app.main  # noqa: F401 — HEIC 열기 등록
    buf = io.BytesIO()
    Image.new("RGB", (40, 80), "white").save(buf, format="HEIF")
    jpeg, brightened = prepare_image(buf.getvalue())
    out = Image.open(io.BytesIO(jpeg))
    assert out.format == "JPEG" and out.size == (40, 80) and not brightened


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
    # 캡슐 사진이 정제와 견줘지면 타원형·장방형을 같게 보지 않는다
    tablet = Pill(print_front="MXD", drug_shape="타원형", form_name="필름코팅정")
    assert "모양" in score_pill(Look("MXD", "장방형", form="연질캡슐"), None, tablet).different


def test_tablet_oval_oblong_get_half_shape_points():
    """정제끼리 타원형·장방형은 '비슷한 모양'으로 모양 점수 절반 (실측: 장방형 낙센에프정을 타원형으로 읽음, 사용자 결정)."""
    tablet = Pill(print_front="MXD", drug_shape="장방형", form_name="필름코팅정")
    m = score_pill(Look("MXD", "타원형", form="정제"), None, tablet)
    assert m.score == 72 and "모양" not in m.matched + m.different  # 각인 60 + 모양 절반 7.5 + 제형 5
    # 원형은 여전히 다른 모양
    assert "모양" in score_pill(Look("MXD", "원형", form="정제"), None, tablet).different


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


def test_needs_refresh_every_7_days_regardless_of_score():
    assert needs_refresh(None)  # 받은 적 없음
    assert needs_refresh(8)
    assert not needs_refresh(3)  # 7일 안


def test_light_plan():
    """밝기 상위 5% 값: 90 이상 그대로, 50~90 밝기 올리기, 50 미만 다시 찍기 (실측 기준)."""
    assert light_plan(200, 180) == ("ok", 1.0)
    assert light_plan(40, 20) == ("too_dark", 1.0)
    action, gain = light_plan(70, 40)
    assert action == "brighten" and 1 < gain <= 8
    assert light_plan(60, 1)[1] == 8.0  # 최대 8배


def test_prepare_image_brightens_dim_photo_and_rejects_very_dark():
    jpeg, brightened = prepare_image(_png((70, 70, 70), (60, 60)))
    assert brightened and brightness(Image.open(io.BytesIO(jpeg)))[0] > 70
    try:
        prepare_image(_png((20, 20, 20)))
        raise AssertionError("너무 어두운 사진을 받아들임")
    except AppError as exc:
        assert exc.code == "PHOTO_TOO_DARK"


def test_black_pill_on_light_background_is_not_dark():
    """검은 알약도 배경이 밝으면 그대로 읽는다 (가장 밝은 부분으로 판정)."""
    img = Image.new("RGB", (100, 100), (200, 200, 200))
    img.paste((10, 10, 10), (20, 20, 80, 80))
    buf = io.BytesIO()
    img.save(buf, format="PNG")
    assert prepare_image(buf.getvalue())[1] is False


# ─── 후보 찾기 ───

def test_find_candidates_by_imprint_ignores_shape_filter_and_mixes_look():
    """각인을 읽었으면 모양이 틀려도 후보에 남고(점수만), 모양·색이 맞는 약도 함께 견준다 (각인을 틀리게 읽었을 때를 위해)."""
    repo = InMemoryPillIdentitiesRepository([
        PillIdentity(item_seq="1", item_name="가 (예시)", print_front="AB", drug_shape="원형", color_front="하양"),
        PillIdentity(item_seq="2", item_name="나 (예시)", print_front="ZZ", drug_shape="타원형", color_front="하양"),
        PillIdentity(item_seq="3", item_name="다 (예시)", print_front="QQ", drug_shape="삼각형", color_front="빨강"),
    ])
    found, no_imprint = find_candidates(repo, PillLook(imprint="AB", shape="타원형", color="하양"), None)
    assert not no_imprint
    assert [c.item_seq for c in found] == ["1", "2"]


def test_misread_imprint_still_finds_pill_by_look():
    """각인을 한 글자 틀리게 읽어(TON → T0N) 각인 후보에 없어도 모양·색 후보에서 찾는다."""
    repo = InMemoryPillIdentitiesRepository([
        PillIdentity(item_seq="1", item_name="가 (예시)", print_front="KL", drug_shape="원형", color_front="노랑"),
    ])
    found, _ = find_candidates(repo, PillLook(imprint="XYZW", shape="원형", color="노랑"), None)
    assert [c.item_seq for c in found] == ["1"]


def test_search_marks_low_score_and_refresh():
    from datetime import datetime, timezone
    repo = InMemoryPillIdentitiesRepository([PillIdentity(item_seq="1", item_name="가 (예시)", drug_shape="원형", color_front="하양")])
    res = search(repo, PillLook(shape="원형", color="하양"), None, datetime.now(timezone.utc), True)
    assert res.no_imprint and res.low_score and res.refreshing  # 받은 적 없음
    repo.record_refresh(1)
    assert not search(repo, PillLook(shape="원형"), None, datetime.now(timezone.utc), True).refreshing
    assert not search(repo, PillLook(shape="원형"), None, datetime.now(timezone.utc), False).refreshing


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


def _fake_router(answers: dict, sent: list):
    def handler(req):
        body = json.loads(req.content)
        sent.append(body)
        return httpx.Response(200, json={"choices": [{"message": {"content": json.dumps(answers[body["model"]], ensure_ascii=False)}}]})
    return httpx.MockTransport(handler)


def test_llama_vision_reads_look_and_imprint_with_one_model():
    answers = [
        # 겉모습만 (목록 밖 값 gold는 버림)
        {"form": "soft capsule", "shape": "oval", "colors": ["yellow", "gold"], "score_line": ""},
        # 각인 질문: 다른 칸도 답하지만 각인만 쓴다
        {"form": "tablet", "shape": "round", "colors": ["white"], "imprint": " MODC ", "score_line": "none"},
    ]
    sent: list = []

    def handler(req):
        sent.append(json.loads(req.content))
        return httpx.Response(200, json={"choices": [{"message": {"content": json.dumps(answers[len(sent) - 1])}}]})

    vision = LlamaVision("http://llm.test/v1", "qwen35", 5, httpx.MockTransport(handler))
    look, brightened = vision.read_look(_png())
    assert look == PillLook(imprint="", shape="타원형", color="노랑", line="", form="연질캡슐") and not brightened
    assert vision.read_imprint(_png()) == "MODC"
    # 같은 모델 하나, 생각은 끈다
    assert [s["model"] for s in sent] == ["qwen35", "qwen35"]
    assert all(s["temperature"] == 0 and s["response_format"]["type"] == "json_schema" for s in sent)
    assert all(s["chat_template_kwargs"] == {"enable_thinking": False} for s in sent)
    # 겉모습 스키마에는 각인 칸이 없다 (각인은 따로 묻는다)
    assert "imprint" not in sent[0]["response_format"]["json_schema"]["schema"]["properties"]
    assert to_look({"shape": "star"}).shape == ""
    assert to_look({"imprint": "AB"}).imprint == ""
    assert to_imprint({"imprint": None}) == ""


def _sent_size(body: dict) -> tuple[int, int]:
    url = body["messages"][0]["content"][0]["image_url"]["url"]
    return Image.open(io.BytesIO(base64.b64decode(url.split(",", 1)[1]))).size


def test_blank_imprint_is_not_read_again_from_enlarged_photo():
    # Qwen3.5는 키운 사진에서 각인을 지어내서(실측 'SANTH') 못 읽으면 빈칸 그대로 — 사용자가 넣는다
    sent: list = []
    vision = LlamaVision("http://llm.test/v1", "qwen35", 5, _fake_router({"qwen35": {"imprint": ""}}, sent))
    assert vision.read_imprint(_png(size=(160, 186))) == "" and len(sent) == 1


def test_llama_vision_server_error_names_the_step():
    vision = LlamaVision("http://llm.test/v1", "qwen35", 5, httpx.MockTransport(lambda req: httpx.Response(500)))
    try:
        vision.read_imprint(_png())
        raise AssertionError("오류가 나지 않음")
    except AppError as exc:
        assert exc.code == "VISION_ERROR" and "각인" in exc.message and exc.details["model"] == "qwen35"


# ─── API ───

def test_pill_steps_look_imprint_candidates(client, auth_headers):
    files = {"front": ("front.jpg", _png(), "image/png")}
    look = assert_ok(client.post("/api/v1/pills/look", files=files, headers=auth_headers))
    assert look["front"]["shape"] == "장방형" and look["front"]["imprint"] == "" and look["back"] is None
    imprint = assert_ok(client.post("/api/v1/pills/imprint", files=files, headers=auth_headers))
    assert imprint["front"] == "EX" and imprint["back"] is None and "front_enlarged" not in imprint
    front = {**look["front"], "imprint": imprint["front"]}
    body = assert_ok(client.post("/api/v1/pills/candidates", json={"front": front}, headers=auth_headers))
    assert body["candidates"][0]["item_name"] == "해열진통정 500mg (예시)"
    assert body["candidates"][0]["score"] == 100 and body["low_score"] is False
    assert body["refreshing"] is False  # mock이면 다시 받지 않는다


def test_pill_steps_with_back_photo(client, auth_headers):
    files = {"front": ("front.jpg", _png(), "image/png"), "back": ("back.jpg", _png(), "image/png")}
    assert assert_ok(client.post("/api/v1/pills/look", files=files, headers=auth_headers))["back"] is not None
    assert assert_ok(client.post("/api/v1/pills/imprint", files=files, headers=auth_headers))["back"] == "EX"


def test_edited_imprint_searches_again_without_ai(client, auth_headers):
    """사용자가 각인을 고치면 약 찾기만 다시 부른다 (사진 없이)."""
    body = assert_ok(client.post("/api/v1/pills/candidates", json={"front": {"imprint": "ZZZZ", "shape": "원형"}}, headers=auth_headers))
    assert body["no_imprint"] is False and body["low_score"] is True


def test_pill_steps_require_front_and_image(client, auth_headers):
    assert client.post("/api/v1/pills/look", headers=auth_headers).status_code == 422
    files = {"front": ("a.txt", b"hello", "text/plain")}
    assert_error(client.post("/api/v1/pills/imprint", files=files, headers=auth_headers), 400, "INVALID_FILE")
    long = {"front": {"imprint": "A" * 41}}
    assert client.post("/api/v1/pills/candidates", json=long, headers=auth_headers).status_code == 422


def test_imprint_prompt_ignores_package_text():
    # 은박의 제조번호('25007')를 각인 '250'으로 읽은 실측 때문에 넣은 문장 (2026-12-22)
    from app.prompts.pill import PILL_IMPRINT

    assert "ignore any text printed on the package or foil" in PILL_IMPRINT
    assert "empty string if none or unreadable" in PILL_IMPRINT


def test_turned_photo_is_read_upside_down_when_blank():
    # 화면이 세워 보낸 알약: 그대로는 빈칸, 뒤집으니 읽음
    answers = iter([{"imprint": ""}, {"imprint": "PENZAL"}])
    sent: list = []

    def handler(req):
        sent.append(json.loads(req.content))
        return httpx.Response(200, json={"choices": [{"message": {"content": json.dumps(next(answers))}}]})

    vision = LlamaVision("http://llm.test/v1", "qwen35", 5, httpx.MockTransport(handler))
    assert vision.read_imprint(_png(size=(300, 120)), turned=True) == "PENZAL"
    assert len(sent) == 2 and [_sent_size(s) for s in sent] == [(300, 120), (300, 120)]
    # 세우지 않은 사진은 다시 읽지 않는다
    answers = iter([{"imprint": ""}])
    sent.clear()
    assert vision.read_imprint(_png(size=(300, 120))) == "" and len(sent) == 1


def test_imprint_api_passes_turned_flag(client, auth_headers):
    files = {"front": ("front.jpg", _png(), "image/png")}
    body = assert_ok(client.post("/api/v1/pills/imprint", files=files, data={"front_turned": "true"}, headers=auth_headers))
    assert body["front"] == "EX"


def test_rare_part_of_imprint_counts_as_match():
    """읽은 각인이 드문 부분으로 들어 있으면 각인 맞음 (쿨넥신캡슐 각인 '쿨넥신 쿨넥신', 사용자 결정 2026-12-28)."""
    pill = Pill(print_front="쿨넥신 쿨넥신", drug_shape="장방형", color_front="갈색", form_name="경질캡슐제")
    look = Look("넥신", "장방형", "갈색", "", "경질캡슐")
    assert "각인" not in score_pill(look, None, pill).matched  # 부분 일치 정보 없으면 0.5
    m = score_pill(look, None, pill, {"넥신": [("넥신", 0.85)]})
    assert "각인" in m.matched and m.score == round(60 * 0.85 + 15 + 15 + 5)
    # 글자가 똑같은 약이 부분 일치보다 높다
    exact = Pill(print_front="넥신", drug_shape="장방형", color_front="갈색", form_name="경질캡슐제")
    assert score_pill(look, None, exact, {"넥신": [("넥신", 0.85)]}).score > m.score


def test_find_candidates_uses_part_match_only_when_rare():
    repo = InMemoryPillIdentitiesRepository([
        PillIdentity(item_seq="1", item_name="쿨넥신캡슐 (예시)", print_front="쿨넥신 쿨넥신", drug_shape="장방형",
                     color_front="갈색", form_name="경질캡슐제"),
        PillIdentity(item_seq="2", item_name="가나캡슐 (예시)", print_front="AB", drug_shape="장방형",
                     color_front="갈색", form_name="경질캡슐제"),
    ])
    look = PillLook(imprint="넥신", shape="장방형", color="갈색", form="경질캡슐")
    found, _ = service.find_candidates(repo, look, None)
    assert found[0].item_name == "쿨넥신캡슐 (예시)" and "각인" in found[0].matched
    # 한 글자·흔한 글자는 부분 일치로 올리지 않는다
    assert service._rare_parts(repo, ["신"]) == {}
    many = InMemoryPillIdentitiesRepository([
        PillIdentity(item_seq=str(i), item_name=f"{i} (예시)", print_front=f"R{i}") for i in range(4)
    ])
    assert service._rare_parts(many, ["R1"]) == {"R1": [("R1", 0.9)]}
    assert service._rare_parts(many, ["R"]) == {}


def test_misread_first_letter_finds_pill_by_dropping_one_letter():
    """읽은 각인이 어느 약에도 없으면 앞·뒤 한 글자를 빼고 본다 ('풀넥신' → '넥신', 사용자 결정 2026-12-28)."""
    repo = InMemoryPillIdentitiesRepository([
        PillIdentity(item_seq="1", item_name="쿨넥신캡슐 (예시)", print_front="쿨넥신 쿨넥신", drug_shape="장방형",
                     color_front="갈색", form_name="경질캡슐제"),
        PillIdentity(item_seq="2", item_name="가나캡슐 (예시)", print_front="AB", drug_shape="장방형",
                     color_front="갈색", form_name="경질캡슐제"),
    ])
    parts = service._rare_parts(repo, ["풀넥신"])
    assert dict(parts["풀넥신"])["넥신"] == pytest.approx(0.85)
    found, _ = service.find_candidates(repo, PillLook(imprint="풀넥신", shape="장방형", color="갈색", form="경질캡슐"), None)
    assert found[0].item_name == "쿨넥신캡슐 (예시)" and "각인" in found[0].matched
    # 읽은 글자가 그대로 들어 있는 약이 있으면 한 글자 빼기는 하지 않는다
    assert service._rare_parts(repo, ["쿨넥신"]) == {"쿨넥신": [("쿨넥신", 0.9)]}


# ─── 분석한 사진 저장 (2026-12-29) ───


def test_pill_look_saves_full_photos(client, auth_headers, health_consent):
    # 자른 알약과 함께 원래 사진을 보내면 원래 사진(줄인 것)을 남긴다
    files = {
        "front": ("front.jpg", _png(), "image/png"),
        "back": ("back.jpg", _png(), "image/png"),
        "front_photo": ("front_full.jpg", _png(), "image/png"),
        "back_photo": ("back_full.jpg", _png(), "image/png"),
    }
    assert_ok(client.post("/api/v1/pills/look", files=files, headers=auth_headers))
    assert [p[1] for p in health_consent._items] == ["pill_front", "pill_back"]
    # 각인·약 찾기는 사진을 더 남기지 않는다
    assert_ok(client.post("/api/v1/pills/imprint", files={"front": files["front"]}, headers=auth_headers))
    assert len(health_consent._items) == 2


def test_pill_look_without_full_photo_saves_crop(client, auth_headers, health_consent):
    assert_ok(client.post("/api/v1/pills/look", files={"front": ("front.jpg", _png(), "image/png")}, headers=auth_headers))
    assert [p[1] for p in health_consent._items] == ["pill_front"]


def test_withdraw_account_deletes_analysis_photos(client, auth_headers, health_consent):
    assert_ok(client.post("/api/v1/pills/look", files={"front": ("front.jpg", _png(), "image/png")}, headers=auth_headers))
    body = assert_ok(client.delete("/api/v1/auth/me", headers=auth_headers))
    assert body["deleted_analysis_photos"] == 1 and health_consent._items == []

"""F07 채팅 사진 첨부: 사진에서 약 이름을 찾고 실제 약인지 확인한다 (mock OCR)."""

from app.providers.ocr.base import OcrReading
from app.services.chat_photo import ask_name, drug_name_candidates, find_photo_drugs
import pytest

from app.dependencies import consents_repo_dep
from app.main import app
from app.repositories.consents import InMemoryConsentsRepository
from app.repositories.consents import InMemoryConsentFormsRepository
from app.services.consents import HEALTH_INFO_KEY
from tests.conftest import assert_error, assert_ok

IMAGE = {"image": ("envelope.jpg", b"fake-image", "image/jpeg")}


@pytest.fixture
def consents(client):
    """이 테스트만 쓰는 빈 동의 저장소 (다른 테스트의 동의가 섞이지 않게)."""
    repo = InMemoryConsentsRepository()
    app.dependency_overrides[consents_repo_dep] = lambda: repo
    yield repo
    app.dependency_overrides.pop(consents_repo_dep, None)


@pytest.fixture
def agreed(client, auth_headers, consents):
    """건강정보 동의를 마친 사용자의 헤더 (사진 분석은 동의가 있어야 한다)."""
    version = InMemoryConsentFormsRepository().get(HEALTH_INFO_KEY).version
    assert_ok(client.post(f"/api/v1/consents/{HEALTH_INFO_KEY}", json={"version": version}, headers=auth_headers))
    return auth_headers


def test_chat_photo_needs_health_info_consent_before_ocr(client, auth_headers, consents):
    # 동의 전에는 사진을 읽지 않는다 (OCR 전에 403)
    assert_error(client.post("/api/v1/chat/photo", files=IMAGE, headers=auth_headers), 403, "CONSENT_REQUIRED")


def test_candidates_cut_dose_and_skip_non_drug_lines():
    lines = [
        "예시약국 복약안내",
        "환자 성명 홍길동",
        "타이레놀정500mg 1일 3회",
        "판콜에이내복액 30ml",
        "프라네어캡슐(프란루카스트수화물) 1일 2회",
        "식후 30분",
        "아침 저녁",
        "타이레놀정500mg 1일 3회",  # 같은 약은 한 번만
    ]
    assert drug_name_candidates(lines) == ["타이레놀정500mg", "판콜에이내복액", "프라네어캡슐"]


def test_ask_name_drops_ingredient_in_parentheses():
    assert ask_name("프라네어캡슐(프란루카스트수화물)") == "프라네어캡슐"


def test_chat_photo_confirms_and_flags_misread(client, agreed):
    body = assert_ok(client.post("/api/v1/chat/photo", files=IMAGE, headers=agreed))
    drugs = {d["text"]: d for d in body["drugs"]}
    # mock 약 봉투: 해열진통정·항응고정은 우리 약 정보로 확인, '소염진퉁정'(잘못 읽음)은 확인 필요
    assert list(drugs) == ["해열진통정500mg", "항응고정", "소염진퉁정"]
    assert drugs["해열진통정500mg"]["confirmed"] and drugs["해열진통정500mg"]["name"] == "해열진통정500mg"
    assert drugs["해열진통정500mg"]["source"] == "우리 약 정보"
    assert drugs["소염진퉁정"]["confirmed"] is False and drugs["소염진퉁정"]["name"] is None
    # 사진에서 읽은 조제일자를 함께 넘긴다 ('내 정보에 추가'가 쓴다. mock 봉투는 날짜가 없으면 None)
    assert "dispense_date" in body


def test_chat_photo_rejects_non_image(client, agreed):
    files = {"image": ("a.txt", b"hello", "text/plain")}
    assert_error(client.post("/api/v1/chat/photo", files=files, headers=agreed), 400, "INVALID_FILE")


def test_candidates_read_envelope_table_cells():
    # Surya는 표 칸을 ' | '로 잇고, 그림을 보고 영어 설명 줄을 지어내기도 한다
    lines = [
        "환자정보 : 홍길동",
        "약품명 | 투약량 | 횟수 | 일수",
        "세브론캡슐 | 1 | 3 | 5",
        "레보프라이드정 | 1 | 3 | 5",
        "An illustration showing a white round tablet",
    ]
    assert drug_name_candidates(lines) == ["세브론캡슐", "레보프라이드정"]


def test_chat_photo_ocr_uses_surya_like_envelope():
    from app.core.config import get_settings
    from app.providers import factory
    from app.providers.ocr.surya import SuryaOCR

    settings = get_settings().model_copy(update={"mock_ocr": False, "ocr_base_url": "http://127.0.0.1:8112/v1"})
    assert isinstance(factory.make_ocr(settings), SuryaOCR)
    assert isinstance(factory.make_envelope_ocr(settings), SuryaOCR)


def test_envelope_ocr_falls_back_to_router_without_base_url():
    """OCR_BASE_URL을 비우면 8080 라우터(LLM_BASE_URL)의 Surya를 쓴다. 단독 서버 주소를 적으면 그곳을 쓴다."""
    from app.core.config import get_settings
    from app.providers import factory
    from app.providers.ocr.surya import SuryaOCR

    ocr = factory.make_envelope_ocr(get_settings().model_copy(update={"mock_ocr": False, "ocr_base_url": ""}))
    assert isinstance(ocr, SuryaOCR) and ocr.base_url == "http://localhost:8080/v1"  # conftest의 LLM_BASE_URL
    ocr = factory.make_envelope_ocr(
        get_settings().model_copy(update={"mock_ocr": False, "ocr_base_url": "http://127.0.0.1:8112/v1"}))
    assert isinstance(ocr, SuryaOCR) and ocr.base_url == "http://127.0.0.1:8112/v1"


def test_photo_uses_envelope_analysis_result():
    """약 봉투 분석(F05) 결과를 채팅 확인 카드로: 확인됨·제안·흐린 글자·잘린 이름."""
    from app.schemas.ocr import EnvelopeDrug, OcrEnvelopeResponse
    from app.services.chat_photo import from_envelope

    result = OcrEnvelopeResponse(
        job_id="j", status="done", extracted_names=[],
        drugs=[
            EnvelopeDrug(name="탁센400이부프로펜연질캡슐", verified=True),
            EnvelopeDrug(name="타이레놀정500밀리그램", suggestions=["타이레놀정500밀리그람(아세트아미노펜)", "우먼스타이레놀정"]),
            EnvelopeDrug(unclear=True, read_text="자?토정10밀리그램", suggestions=["자렐토정10밀리그램(리바록사반)"]),
            EnvelopeDrug(name="울트라셋이알세미", truncated=True, verified=True),
        ],
    )
    drugs = find_photo_drugs(b"x", lambda image: result)
    assert drugs[0].confirmed and drugs[0].source == "우리 약 정보"
    assert not drugs[1].confirmed and drugs[1].suggestions == ["타이레놀정500밀리그람(아세트아미노펜)", "우먼스타이레놀정"]
    assert drugs[2].unclear and drugs[2].text == "자?토정10밀리그램" and drugs[2].suggestion == "자렐토정10밀리그램(리바록사반)"
    # 잘린 이름은 똑같은 약이 있어도 확인됨으로 보지 않는다 (약 봉투 분석과 같음)
    assert not drugs[3].confirmed and drugs[3].text == "울트라셋이알세미…"
    assert from_envelope(EnvelopeDrug(unclear=True)).text == "읽을 수 없는 글자"
    # 복용방법도 그대로 넘긴다 (흐린 값은 비우고 unclear_fields로)
    dosed = from_envelope(EnvelopeDrug(name="타론캡슐", verified=True, amount="1", unit="캡슐", times_per_day=3, unclear_fields=["days"], timing="식후 30분"))
    assert (dosed.amount, dosed.unit, dosed.times_per_day, dosed.days, dosed.timing) == ("1", "캡슐", 3, None, "식후 30분")
    assert dosed.unclear_fields == ["days"]
    # 이름이 잘림·허가 목록에 없음도 약 봉투 화면처럼 알린다
    assert drugs[3].truncated and not drugs[3].not_found
    assert from_envelope(EnvelopeDrug(name="없는약정", not_found=True)).not_found


def _photo(lines, tokens, products, lookup=None):
    """약 상자 사진처럼 봉투 규칙으로는 약을 못 찾는 글자를 채팅 사진과 같은 길로 분석한다."""
    from app.services.ocr import analyze_envelope

    class Ocr:
        def read(self, image, progress=None):
            return OcrReading(lines=lines, tokens=tokens)

        def read_larger(self, image, on_start=None):
            return None

    class Jobs:
        def save(self, job):
            pass

    class Catalog:
        def similar_names(self, kind, name, limit):
            from app.services.ocr import _match_key
            return [n for n in products if _match_key(n) == _match_key(name)][:limit]

        def names_containing(self, kind, part, limit):
            return [n for n in products if part in n][:limit]

        def names_starting(self, kind, prefix, limit):
            return [n for n in products if n.startswith(prefix)][:limit]

        def names_by_letters(self, kind, name, limit):
            return []

    return find_photo_drugs(b"x", lambda image: analyze_envelope(
        Ocr(), Jobs(), Catalog(), image, lookup, other_names=drug_name_candidates))


def test_box_photo_is_searched_like_envelope():
    # 약 상자도 봉투와 같은 방식: 똑같은 이름만 확인됨, 흐린 글자는 '?', 앞의 또렷한 글자('동광')로도 찾기 (사용자 결정)
    [d] = _photo(["타이레놀정 500mg"], (("타이레놀정 500mg", 0.99),), ["타이레놀정500밀리그람(아세트아미노펜)"])
    assert d.confirmed and d.name == "타이레놀정500밀리그람"

    asked, products = [], []

    def lookup(terms, near=None):
        asked.append(terms)
        products[:] = ["제이알록시스로마이신정", "동광록시트로마이신정"]

    [d] = _photo(["동광복시스로마이신정"], (("동광", 0.95), ("복", 0.4), ("시스로마이신정", 0.99)), products, lookup)
    assert asked == [["시스로마이신정", "동광"]]
    assert d.unclear and not d.confirmed and d.text == "동광?시스로마이신정"
    assert d.suggestions == ["동광록시트로마이신정"]

    # 앞부분만 같은 약은 확인됨으로 보지 않는다
    [d] = _photo(["가나다정"], (("가나다정", 0.99),), ["가나다정플러스정"])
    assert not d.confirmed


def test_photo_does_not_guess_names_from_receipt():
    # 봉투·영수증인데 약을 못 찾았으면 '약제비총액'·'장용정' 같은 글자를 약으로 보여 주지 않는다 (실측)
    lines = ["약제비 계산서. 영수증", "약 제 비 출 액 | 22,310", "노랑색 장용정 (실은보관)"]
    assert _photo(lines, (), []) == []
    assert _photo(["식후 30분"], (), []) == []


def test_chat_photo_card_is_saved_in_conversation_but_not_given_to_ai(client, agreed):
    # 확인 카드는 대화 기록에 남아 다른 대화로 갔다 와도 보인다 (사진 원본은 남기지 않음)
    body = assert_ok(client.post("/api/v1/chat/photo", files=IMAGE, data={"question": "이 약 뭐야?"}, headers=agreed))
    cid, mid = body["conversation_id"], body["message_id"]
    detail = assert_ok(client.get(f"/api/v1/chat/conversations/{cid}", headers=agreed))
    asked, card = detail["messages"]
    assert (asked["role"], asked["content"]) == ("user", "이 약 뭐야?") and asked["extra"]["photo"] is True
    saved = card["extra"]["photo_card"]
    assert card["id"] == mid and saved["used"] is False and saved["added"] is False
    assert [d["name"] for d in saved["drugs"]] == [d["name"] for d in body["drugs"]]
    assert "image" not in str(saved) and detail["conversation"]["title"] == "이 약 뭐야?"

    # 같은 대화방에 두 번째 사진, 그리고 '질문함'·'추가함' 남기기
    again = assert_ok(client.post("/api/v1/chat/photo", files=IMAGE, data={"conversation_id": str(cid)}, headers=agreed))
    assert again["conversation_id"] == cid
    marked = assert_ok(client.patch(f"/api/v1/chat/photo-cards/{mid}", json={"used": True}, headers=agreed))["card"]
    assert marked["used"] is True and marked["added"] is False
    marked = assert_ok(client.patch(f"/api/v1/chat/photo-cards/{mid}", json={"added": True}, headers=agreed))["card"]
    assert marked["used"] is True and marked["added"] is True
    detail = assert_ok(client.get(f"/api/v1/chat/conversations/{cid}", headers=agreed))
    assert len(detail["messages"]) == 4 and detail["messages"][1]["extra"]["photo_card"]["added"] is True


def test_photo_cards_stay_out_of_ai_history():
    from app.repositories.chat_history import InMemoryChatHistoryRepository
    from app.services.chat_jobs import ChatJobs, history_messages, save_photo_card, start_answer

    history, jobs = InMemoryChatHistoryRepository(), ChatJobs()
    first = start_answer(history, jobs, 1, None, "타이레놀 뭐야?")
    history.finish_message(first.answer.id, "해열진통제예요.", "done", None)
    save_photo_card(history, jobs, 1, first.conversation.id, "이 약은?", {"drugs": [], "dispense_date": None, "question": "이 약은?"})
    assert [m.content for m in history_messages(history, first.conversation.id)] == ["타이레놀 뭐야?", "해열진통제예요."]


def _big_photo() -> dict:
    """진짜 사진 파일 (긴 쪽 3000px) — 줄인 사진을 남기는지 보려고."""
    import io

    from PIL import Image

    buf = io.BytesIO()
    Image.new("RGB", (3000, 2000), "white").save(buf, format="JPEG")
    return {"image": ("envelope.jpg", buf.getvalue(), "image/jpeg")}


def _photo_message(client, headers, cid: int) -> dict:
    detail = assert_ok(client.get(f"/api/v1/chat/conversations/{cid}", headers=headers))
    return next(m for m in detail["messages"] if m["role"] == "user" and (m["extra"] or {}).get("photo"))


def test_chat_photo_keeps_shrunk_photo_for_owner_only(client, agreed):
    import io

    from PIL import Image

    body = assert_ok(client.post("/api/v1/chat/photo", files=_big_photo(), headers=agreed))
    asked = _photo_message(client, agreed, body["conversation_id"])
    assert asked["extra"]["photo_stored"] is True
    res = client.get(f"/api/v1/chat/photos/{asked['id']}", headers=agreed)
    assert res.status_code == 200 and res.headers["content-type"] == "image/jpeg"
    assert "no-store" in res.headers["cache-control"]
    # 원본(3000px)이 아니라 긴 쪽 1600px로 줄인 사진
    assert max(Image.open(io.BytesIO(res.content)).size) == 1600

    # 다른 사용자는 볼 수 없다 (없는 사진처럼 404)
    assert client.post("/api/v1/auth/signup", json={"login_id": "photo2", "password": "hongpass-2026"}).status_code == 201
    token = client.post("/api/v1/auth/login", json={"login_id": "photo2", "password": "hongpass-2026"}).json()["access_token"]
    assert_error(client.get(f"/api/v1/chat/photos/{asked['id']}", headers={"Authorization": f"Bearer {token}"}), 404, "NOT_FOUND")


def test_chat_photo_unreadable_image_keeps_card_without_photo(client, agreed):
    # 그림으로 읽지 못하는 파일이면 카드만 남기고 사진은 남기지 않는다
    body = assert_ok(client.post("/api/v1/chat/photo", files=IMAGE, headers=agreed))
    asked = _photo_message(client, agreed, body["conversation_id"])
    assert asked["extra"]["photo_stored"] is False
    assert_error(client.get(f"/api/v1/chat/photos/{asked['id']}", headers=agreed), 404, "NOT_FOUND")


def test_chat_photo_is_deleted_with_conversation(client, agreed):
    body = assert_ok(client.post("/api/v1/chat/photo", files=_big_photo(), headers=agreed))
    asked = _photo_message(client, agreed, body["conversation_id"])
    assert_ok(client.delete(f"/api/v1/chat/conversations/{body['conversation_id']}", headers=agreed))
    assert_error(client.get(f"/api/v1/chat/photos/{asked['id']}", headers=agreed), 404, "NOT_FOUND")


def test_consent_withdrawal_deletes_chat_photos_but_keeps_conversation(client, agreed):
    body = assert_ok(client.post("/api/v1/chat/photo", files=_big_photo(), headers=agreed))
    asked = _photo_message(client, agreed, body["conversation_id"])
    withdrawn = assert_ok(client.delete(f"/api/v1/consents/{HEALTH_INFO_KEY}", headers=agreed))
    # 메모리 대화 기록은 테스트끼리 같이 써서 앞 테스트의 사진도 함께 지워질 수 있다
    assert withdrawn["deleted_chat_photos"] >= 1
    assert_error(client.get(f"/api/v1/chat/photos/{asked['id']}", headers=agreed), 404, "NOT_FOUND")
    # 대화(글·카드)는 남는다
    assert_ok(client.get(f"/api/v1/chat/conversations/{body['conversation_id']}", headers=agreed))


def test_photo_card_is_saved_first_and_blocks_only_its_room_until_filled():
    # 사진을 받자마자 '분석 중' 카드를 먼저 남긴다 (분석 중에 다른 곳에 갔다 와도 보이게)
    from app.core.exceptions import AppError
    from app.repositories.chat_history import InMemoryChatHistoryRepository
    from app.services.chat_jobs import ChatJobs, finish_photo_card, history_messages, start_answer, start_photo_card

    history, jobs = InMemoryChatHistoryRepository(), ChatJobs()
    other = start_answer(history, jobs, 1, None, "타이레놀 뭐야?")
    history.finish_message(other.answer.id, "해열진통제예요.", "done", None)
    room = history.create_conversation(1, "사진 방")
    started = start_photo_card(history, jobs, 1, room.id, "이 약은?", b"jpg")
    asked, card = history.list_messages(room.id)
    assert asked.extra == {"photo": True, "photo_stored": True} and history.get_photo(1, asked.id) == (b"jpg", "image/jpeg")
    assert card.status == "pending" and card.extra["photo_card"]["analyzing"] is True
    assert history_messages(history, room.id) == []  # 분석 중 카드는 AI에게 넘기지 않는다

    # 분석 중에는 그 방에서만 새 질문·사진을 막는다 (다른 방은 그대로)
    with pytest.raises(AppError) as busy:
        start_answer(history, jobs, 1, room.id, "부작용은?")
    assert busy.value.status == 409
    with pytest.raises(AppError):
        start_photo_card(history, jobs, 1, room.id, "또 사진")
    start_answer(history, jobs, 1, other.conversation.id, "부작용은?")

    finish_photo_card(history, jobs, started, {"drugs": [], "dispense_date": None, "question": "이 약은?"})
    filled = history.get_message(started.answer.id)
    assert filled.status == "done" and "analyzing" not in filled.extra["photo_card"]
    assert filled.extra["photo_card"]["used"] is False
    start_answer(history, jobs, 1, room.id, "부작용은?")  # 끝나면 다시 물을 수 있다


def test_failed_or_interrupted_photo_card_is_kept_as_error():
    from app.repositories.chat_history import InMemoryChatHistoryRepository
    from app.services.chat_jobs import ChatJobs, fail_photo_card, start_photo_card

    history, jobs = InMemoryChatHistoryRepository(), ChatJobs()
    failed = start_photo_card(history, jobs, 1, None, "이 약은?")
    fail_photo_card(history, jobs, failed, "OCR 서버에 연결할 수 없어요.")
    msg = history.get_message(failed.answer.id)
    assert msg.status == "error" and msg.extra["photo_card"]["failed"] == "OCR 서버에 연결할 수 없어요."
    assert not jobs.photo_in(failed.conversation.id)

    # 분석 중에 서버가 다시 켜지면 '분석 중' 카드는 error가 된다 (화면은 '분석이 중단됐어요')
    stuck = start_photo_card(history, jobs, 1, None, "이 약은?")
    assert history.fail_pending() == 1
    assert history.get_message(stuck.answer.id).status == "error"


def test_chat_photo_analysis_error_leaves_failed_card(client, agreed, monkeypatch):
    from app.core.exceptions import AppError
    from app.routers import chat as chat_router

    def broken(*_args, **_kwargs):
        raise AppError("OCR_ERROR", "OCR 서버에 연결할 수 없어요.", 502)

    monkeypatch.setattr(chat_router.chat_photo, "find_photo_drugs", broken)
    assert_error(client.post("/api/v1/chat/photo", files=_big_photo(), headers=agreed), 502, "OCR_ERROR")
    # 사진과 실패 카드는 남아 다른 곳에 갔다 와도 왜 카드가 없는지 보인다
    newest = assert_ok(client.get("/api/v1/chat/conversations", headers=agreed))["items"][0]
    asked, card = assert_ok(client.get(f"/api/v1/chat/conversations/{newest['id']}", headers=agreed))["messages"]
    assert asked["extra"]["photo_stored"] is True
    assert card["status"] == "error" and card["extra"]["photo_card"]["failed"] == "OCR 서버에 연결할 수 없어요."


# ---------- 채팅의 약 봉투 모달 (2026-12-28): 모달에서 끝난 분석 결과를 대화에 남긴다 ----------
import json  # noqa: E402

MODAL_CARD = {
    "drugs": [
        {"name": "타이레놀정500밀리그람", "amount": "1", "unit": "정", "times_per_day": 3, "days": 3, "timing": "식후 30분"},
        {"name": "무코스타정", "times_per_day": 3},
    ],
    "dispense_date": "20261228",
}


def test_envelope_record_needs_consent(client, auth_headers, consents):
    data = {"card": json.dumps(MODAL_CARD)}
    assert_error(client.post("/api/v1/chat/envelope-record", data=data, files=IMAGE, headers=auth_headers), 403, "CONSENT_REQUIRED")


def test_envelope_record_saves_photo_and_card(client, agreed):
    data = {"card": json.dumps(MODAL_CARD), "question": "타이레놀정500밀리그람 어떤 약이야?"}
    body = assert_ok(client.post("/api/v1/chat/envelope-record", data=data, files=_big_photo(), headers=agreed))
    detail = assert_ok(client.get(f"/api/v1/chat/conversations/{body['conversation_id']}", headers=agreed))
    asked, card = detail["messages"]
    assert asked["extra"]["photo"] is True and asked["extra"]["photo_stored"] is True
    saved = card["extra"]["photo_card"]
    assert card["id"] == body["message_id"] and card["status"] == "done"
    assert saved["source"] == "envelope_modal" and saved["dispense_date"] == "20261228"
    assert [d["name"] for d in saved["drugs"]] == ["타이레놀정500밀리그람", "무코스타정"]
    assert detail["conversation"]["title"] == "타이레놀정500밀리그람 어떤 약이야?"
    # 줄인 사진은 내 것만 받는다
    assert client.get(f"/api/v1/chat/photos/{asked['id']}", headers=agreed).status_code == 200


def test_envelope_record_rejects_bad_card(client, agreed):
    bad = {"card": json.dumps({"drugs": [], "dispense_date": None})}
    assert_error(client.post("/api/v1/chat/envelope-record", data=bad, headers=agreed), 422, "VALIDATION_ERROR")
    assert_error(client.post("/api/v1/chat/envelope-record", data={"card": "not json"}, headers=agreed), 422, "VALIDATION_ERROR")


def test_envelope_modal_card_is_given_to_ai_as_found_drug_list():
    from app.repositories.chat_history import InMemoryChatHistoryRepository
    from app.services.chat_jobs import ChatJobs, history_messages, save_photo_card, start_answer

    history, jobs = InMemoryChatHistoryRepository(), ChatJobs()
    card = {**MODAL_CARD, "question": "", "source": "envelope_modal"}
    started = save_photo_card(history, jobs, 1, None, "", card)
    asked = start_answer(history, jobs, 1, started.conversation.id, "나머지 약은 뭐야?")
    turns = history_messages(history, started.conversation.id)
    assert [t.role for t in turns] == ["user", "assistant", "user"]
    assert turns[0].content == "(약 봉투 사진을 올렸어요)"
    assert turns[1].content == (
        "사진에서 찾은 약 (조제일자 2026-12-28): 타이레놀정500밀리그람 (1회 1정 · 하루 3번 · 3일 · 식후 30분), 무코스타정 (하루 3번)"
    )
    assert turns[2].content == asked.question.content


# ---------- 채팅의 알약 모달 (2026-12-29): 후보 중 고른 약 하나와 사진을 대화에 남긴다 ----------
PILL_CARD = {"kind": "pill", "drugs": [{"name": "타이레놀정500밀리그람(아세트아미노펜)", "imprint": "TY / 500"}]}


def test_pill_record_saves_photo_and_one_drug(client, agreed):
    data = {"card": json.dumps(PILL_CARD)}
    body = assert_ok(client.post("/api/v1/chat/envelope-record", data=data, files=_big_photo(), headers=agreed))
    asked, card = assert_ok(client.get(f"/api/v1/chat/conversations/{body['conversation_id']}", headers=agreed))["messages"]
    assert asked["extra"]["photo_stored"] is True
    saved = card["extra"]["photo_card"]
    assert saved["source"] == "pill_modal" and saved["kind"] == "pill"
    assert saved["drugs"][0]["name"] == "타이레놀정500밀리그람(아세트아미노펜)" and saved["drugs"][0]["imprint"] == "TY / 500"


def test_pill_record_needs_exactly_one_drug(client, agreed):
    two = {**PILL_CARD, "drugs": PILL_CARD["drugs"] * 2}
    assert_error(client.post("/api/v1/chat/envelope-record", data={"card": json.dumps(two)}, headers=agreed), 422, "VALIDATION_ERROR")


def test_pill_modal_card_is_given_to_ai_as_picked_candidate():
    from app.repositories.chat_history import InMemoryChatHistoryRepository
    from app.services.chat_jobs import ChatJobs, history_messages, save_photo_card, start_answer

    history, jobs = InMemoryChatHistoryRepository(), ChatJobs()
    started = save_photo_card(history, jobs, 1, None, "", {**PILL_CARD, "question": "", "source": "pill_modal"})
    start_answer(history, jobs, 1, started.conversation.id, "이 약 부작용은?")
    turns = history_messages(history, started.conversation.id)
    assert turns[0].content == "(알약 사진을 올렸어요)"
    assert "사용자가 고른 약 (식약처 각인 TY / 500): 타이레놀정500밀리그람(아세트아미노펜)" in turns[1].content

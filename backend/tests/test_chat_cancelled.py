"""채팅 글자 질문: 식약처 허가가 끝난 약 안내, 이름에 글자가 끼어든 다른 약 거르기 (실측: 알비스정 ↔ 알비스톨정)."""

from types import SimpleNamespace

import httpx
import pytest

from app.dependencies import drug_label_dep, web_search_dep
from app.main import app
from app.providers.drug_label.base import DrugLabel, LabelList, LabelSection
from app.providers.drug_label.mfds import MfdsDrugLabel
from app.rules.chat_guard import LOOKUP_FAILED_NOTE, SUGGEST_REPLY, cancelled_note
from app.services.chat_tools.base import is_other_drug
from tests.test_chat import _ask, _EmptyWeb, _login, _PlanningLLM, _stream, _use_llm  # noqa: F401

NOTE = "가나정은 식약처 허가가 취하된 약이에요 (2024년 2월 7일). 지금 드시고 있다면 약사에게 확인해 주세요."


def _label(name="가나정", cancelled="취하"):
    sections = [LabelSection("효능", "위염에 사용합니다."), LabelSection("부작용", "두통이 나타날 수 있습니다.")]
    return DrugLabel(name, "가", "식약처 의약품 제품 허가정보", "https://x", sections, cancelled=cancelled,
                     cancelled_date="20240207" if cancelled else None)


class _Label:
    def __init__(self, labels):
        self.labels = labels

    def lookup(self, query, max_results=3, need=()):
        return self.labels

    def find_by_efficacy(self, term, max_results=100):
        return []


@pytest.fixture
def use_label(client):
    def use(labels):
        app.dependency_overrides[drug_label_dep] = lambda: _Label(labels)
        app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()

    yield use
    app.dependency_overrides.pop(drug_label_dep, None)
    app.dependency_overrides.pop(web_search_dep, None)


def _shown(response):
    """화면에 실제로 보이는 글 (화면은 blocks만 그린다)."""
    return "".join(b["text"] for b in response["blocks"] if b["kind"] == "answer")


def test_note_wording():
    assert cancelled_note("가나정(성분)", "취하", "20240207") == NOTE
    assert cancelled_note("다라캡슐", "유효기간만료", None).startswith("다라캡슐은 식약처 허가 유효기간이 끝난 약이에요. 지금")


def test_cancelled_drug_is_told_first(client, use_label):
    use_label([_label()])
    _use_llm(_PlanningLLM(("lookup_drug_label", "가나정")))
    response = _stream(client, "가나정 부작용 알려줘")[-1]["response"]
    assert response["reply"].startswith(NOTE) and response["reply"].count("취하된") == 1
    assert _shown(response).startswith(NOTE)


def test_cancelled_note_for_each_of_several_drugs(client, use_label):
    use_label([_label()])
    _use_llm(_PlanningLLM(("lookup_drug_label", "가나정")))
    response = _stream(client, "부작용 알려줘", drug_names=["가나정", "가나정2"])[-1]["response"]
    assert response["reply"].count(NOTE) == 2 and _shown(response).count(NOTE) == 2


def test_active_drug_has_no_note(client, use_label):
    use_label([_label(cancelled="")])
    _use_llm(_PlanningLLM(("lookup_drug_label", "가나정")))
    assert "허가가" not in _ask(client, "가나정 부작용 알려줘")["reply"]


def test_failed_lookup_is_told_and_visible(client, use_label):
    failed = LabelList()
    failed.failed = True
    use_label(failed)
    _use_llm(_PlanningLLM(("lookup_drug_label", "가나정")))
    response = _stream(client, "가나정 부작용 알려줘")[-1]["response"]
    assert response["reply"].startswith(LOOKUP_FAILED_NOTE)
    assert _shown(response).startswith(LOOKUP_FAILED_NOTE)


def test_not_found_reply_is_visible_in_blocks(client, use_label):
    use_label([])
    _use_llm(_PlanningLLM(("lookup_drug_label", "가나정")))
    response = _stream(client, "가나정 부작용 알려줘")[-1]["response"]
    assert LOOKUP_FAILED_NOTE not in response["reply"]
    assert _shown(response) == response["reply"] != ""


@pytest.mark.parametrize(
    ("question", "product", "other"),
    [
        ("알비스정 뭐야?", "알비스톨정5밀리그램(네비보롤염산염)", True),
        ("알비스 뭐야?", "알비스톨정5밀리그램(네비보롤염산염)", True),
        ("알비스는 무슨 약이야?", "알비스톨정5밀리그램", True),
        ("알비스 뭐야?", "알비스정", False),
        ("알비스톨 뭐야?", "알비스톨정5밀리그램", False),
        ("알비스정이랑 알비스톨정 같이 먹어도 돼?", "알비스톨정5밀리그램", False),
        ("네비보롤 뭐야?", "알비스톨정5밀리그램(네비보롤염산염)", False),
        ("타이레놀 뭐야?", "타이레놀정500밀리그람(아세트아미노펜)", False),
        ("타이레놀 뭐야?", "타이레놀8시간이알서방정(아세트아미노펜)", False),
        ("타이레놀 뭐야?", "타이레놀콜드-에스정", True),
        ("타이레놀 콜드에스 뭐야?", "타이레놀콜드-에스정", False),
        ("탁센 뭐야?", "탁센400이부프로펜연질캡슐", False),
        ("탁센 뭐야?", "탁센연질캡슐(나프록센)", False),
        ("판콜에이 알아?", "판콜에이내복액", False),
        ("판콜에이가 뭐야?", "판콜에이내복액", False),
        ("와파린 부작용", "대화와파린나트륨정2밀리그램", False),
        ("뮤테란 뭐야?", "뮤테란캡슐200밀리그램(아세틸시스테인)", False),
        ("카두라 뭐야?", "카두라엑스엘서방정4mg", False),
    ],
)
def test_similar_name_is_not_taken_as_the_asked_drug(question, product, other):
    ctx = SimpleNamespace(last_question=question, asked=question, unsure=[])
    assert is_other_drug(ctx, product) is other
    assert bool(ctx.unsure) is other


def test_follow_up_uses_earlier_name():
    ctx = SimpleNamespace(last_question="부작용은?", asked="알비스 뭐야? 부작용은?", unsure=[])
    assert is_other_drug(ctx, "알비스톨정5밀리그램") and ctx.unsure == [("알비스", "알비스톨정")]


def test_similar_name_is_asked_not_answered(client, use_label):
    # '알비스'라고만 물으면 알비스톨정으로 답하지 않고 그 약인지 묻는다 (사용자 결정)
    use_label([_label("알비스톨정5밀리그램(네비보롤염산염)", ""), _label("알비스톨정2.5밀리그램(네비보롤염산염)", "")])
    llm = _PlanningLLM(("lookup_drug_label", "알비스톨정"))
    _use_llm(llm)
    response = _stream(client, "알비스 부작용 알려줘")[-1]["response"]
    assert response["reply"] == SUGGEST_REPLY == _shown(response)
    assert response["suggestions"] == [{"original": "알비스", "name": "알비스톨정"}]
    assert llm.systems == [] and response["label_sources"] == []


def _permit(*rows):
    doc = '<DOC><SECTION><ARTICLE title="위염"></ARTICLE></SECTION></DOC>'
    return {"body": {"items": [
        {"ITEM_NAME": n, "ITEM_SEQ": str(i), "EE_DOC_DATA": doc, "CANCEL_NAME": s, "CANCEL_DATE": "20240207" if s != "정상" else None}
        for i, (n, s) in enumerate(rows)
    ]}}


def _mfds(permit):
    def handler(request):
        if request.url.path == "/e":
            return httpx.Response(200, json={"body": {"items": []}})
        return permit()

    return MfdsDrugLabel("http://x/e", "http://x/p", "k", 1, transport=httpx.MockTransport(handler))


def test_lookup_prefers_active_of_same_name_only():
    rows = [("가나정10밀리그램", "취하"), ("가나정20밀리그램", "정상")]
    found = _mfds(lambda: httpx.Response(200, json=_permit(*rows))).lookup("가나정")
    assert [lb.cancelled for lb in found] == ["", "취하"] and found[1].cancelled_date == "20240207"
    # 이름이 다른 약은 살아 있어도 앞으로 오지 않는다
    rows = [("알비스정", "취하"), ("알비스톨정5밀리그램", "정상")]
    assert _mfds(lambda: httpx.Response(200, json=_permit(*rows))).lookup("알비스")[0].product_name == "알비스정"


def test_lookup_tells_failure_from_missing():
    def timeout():
        raise httpx.ReadTimeout("x")

    assert _mfds(timeout).lookup("가나정").failed
    assert not _mfds(lambda: httpx.Response(200, json={"body": {"items": []}})).lookup("가나정").failed

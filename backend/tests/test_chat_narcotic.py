"""마약류 구분(식약처 허가정보 NARCOTIC_KIND_CODE): 읽기·저장 값·채팅 자료 표시·내 약 개수·답 지시.

코드는 마약류인지와 개수만 알려 주고, 같이 먹을 때 위험한지는 AI가 판단한다 (2026-12-17 사용자 결정).
"""

from types import SimpleNamespace

from app.providers.drug_label.base import DrugLabel, LabelSection
from app.providers.drug_label.mfds import parse_permit
from app.prompts import PROMPTS
from app.services.chat_tools.labels import _label_result, narcotic_label
from app.services.chat_tools.records import _list_line, _marked, _narcotic_summary
from app.services.drug_loader import label_to_fetched

_DOC = "<DOC><SECTION><ARTICLE title='1. 이상반응'><PARAGRAPH>졸음</PARAGRAPH></ARTICLE></SECTION></DOC>"


def test_parse_permit_reads_narcotic_kind():
    data = {"body": {"items": [
        {"ITEM_NAME": "수면정", "ENTP_NAME": "가", "ITEM_SEQ": "1", "NARCOTIC_KIND_CODE": "향정", "NB_DOC_DATA": _DOC},
        {"ITEM_NAME": "해열정", "ENTP_NAME": "나", "ITEM_SEQ": "2", "NB_DOC_DATA": _DOC},
    ]}}
    assert [(lb.product_name, lb.narcotic) for lb in parse_permit(data)] == [("수면정", "향정"), ("해열정", "")]


def test_saved_value_tells_checked_from_unknown():
    # 허가정보로 확인했으면 ''(마약류 아님)도 저장, e약은요처럼 모르면 None(저장하지 않음)
    permit = DrugLabel("해열정", "나", "식약처 의약품 제품 허가정보", "u", [LabelSection("효능", "열")], item_code="2", narcotic="")
    e_drug = DrugLabel("해열정", "나", "식약처 e약은요", "u", [LabelSection("효능", "열")], item_code="2")
    assert label_to_fetched(permit).narcotic_kind == ""
    assert label_to_fetched(e_drug).narcotic_kind is None


def test_narcotic_label_words():
    assert narcotic_label("향정") == "마약류(향정신성의약품)"
    assert narcotic_label("마약") == "마약류(마약)"
    assert narcotic_label("") == "" and narcotic_label(None) == ""


def test_label_result_marks_narcotic():
    label = DrugLabel("수면정", "가", "식약처 의약품 제품 허가정보", "u", [LabelSection("효능", "불면증")], narcotic="향정")
    assert "- 마약류 구분: 마약류(향정신성의약품) (식약처 허가정보)" in _label_result([label], "수면정 뭐야?").observation
    plain = DrugLabel("해열정", "나", "식약처 의약품 제품 허가정보", "u", [LabelSection("효능", "열")], narcotic="")
    assert "마약류" not in _label_result([plain], "해열정 뭐야?").observation


def _med(name):
    return SimpleNamespace(product_name=name, drug_name=name, drug_id=None)


def test_my_meds_marks_and_counts_narcotics():
    meds = [_med("수면정"), _med("안정정"), _med("해열정")]
    narcotics = {"수면정": "향정", "안정정": "향정", "해열정": ""}
    assert _marked(meds[0], narcotics) == "수면정 [마약류(향정신성의약품)]"
    assert _marked(meds[2], narcotics) == "해열정"
    assert _narcotic_summary("지금 먹는 약", meds, narcotics) == (
        "[지금 먹는 약 중 마약류 2개: 수면정(향정신성의약품), 안정정(향정신성의약품)]"
    )
    assert _narcotic_summary("지금 먹는 약", [meds[2]], narcotics) == ""
    assert _list_line(meds[0], {"수면정": "불면증"}, None, narcotics) == "- **수면정 · 마약류(향정신성의약품)** — 불면증"


def test_answer_prompt_adds_narcotic_rule_only_when_asked():
    prompts = PROMPTS["medgemma2"]
    assert prompts.narcotic_rule in prompts.answer("자료", "짧게", narcotic=True)
    assert prompts.narcotic_rule not in prompts.answer("자료", "짧게")


def test_chat_passes_narcotic_fact_and_rule_to_ai(client, auth_headers):
    from app.dependencies import drug_label_dep, web_search_dep
    from app.main import app
    from tests.test_chat import _ask, _EmptyWeb, _PlanningLLM, _use_llm
    from tests.test_chat_cancelled import _Label

    label = DrugLabel("수면정", "가", "식약처 의약품 제품 허가정보", "u",
                      [LabelSection("효능", "불면증"), LabelSection("부작용", "졸음")], narcotic="향정")
    llm = _PlanningLLM(("lookup_drug_label", "수면정"))
    _use_llm(llm)
    client.headers.update(auth_headers)
    app.dependency_overrides[drug_label_dep] = lambda: _Label([label])
    app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()
    try:
        _ask(client, "수면정 뭐야?")
    finally:
        app.dependency_overrides.pop(drug_label_dep, None)
        app.dependency_overrides.pop(web_search_dep, None)
    system = llm.systems[-1]
    assert "마약류(향정신성의약품)" in system
    assert PROMPTS["medgemma"].narcotic_rule in system



def test_my_meds_counts_past_narcotics_when_nothing_is_current(monkeypatch):
    # (2026-12-18) 지금 먹는 약이 없으면 지난 약의 마약류도 '지금 먹는 약 아님'으로 센다
    # (실측 E4B: 지난 약의 마약류를 '복용 기록에 포함'으로 뭉뚱그려 지금 먹는 것처럼 말함)
    from app.services.chat_tools import records

    def past(name):
        return SimpleNamespace(
            product_name=name, drug_name=name, drug_id=None, dispense_date="20261120", days_total="3",
            time_slots=[], dose_once="", doses_daily="", memo="",
        )

    def fake_efficacies(ctx, meds, ids, narcotics):
        narcotics.update({"수면정": "향정", "해열정": ""})
        return {}

    monkeypatch.setattr(records, "_efficacies", fake_efficacies)
    ctx = SimpleNamespace(user_id="1", my_meds=SimpleNamespace(list=lambda uid: [past("수면정"), past("해열정")]), my_drugs={})
    text = records.get_my_meds(ctx).observation
    assert "- 오늘이 복용 기간인 약은 없어요" in text
    assert "[지난 약(지금 먹는 약 아님) 중 마약류 1개: 수면정(향정신성의약품)]" in text

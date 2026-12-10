"""증상으로 약 찾기 (F07): '술 마시고 잠 깨는 약 뭐 있어?' — 규칙이 식약처 e약은요 효능 검색으로 찾고 정리한다."""

import pytest

from app.rules.symptoms import CLARIFY_REPLY, SYMPTOM_TOOL, SymptomDrug, compose_symptom_reply, pick_drugs, symptom_request
from tests.conftest import assert_ok
from tests.test_chat import _PlanningLLM, _use_llm


@pytest.fixture(autouse=True)
def _login(client, auth_headers):
    client.headers.update(auth_headers)


def _ask(client, *texts):
    roles = ["user", "assistant"]
    messages = [{"role": roles[i % 2], "content": t} for i, t in enumerate(texts)]
    return assert_ok(client.post("/api/v1/chat", json={"messages": messages}))


@pytest.mark.parametrize(
    ("question", "terms"),
    [
        ("술마시고 잠깨는약 뭐잇어?", ["졸음"]),  # '술 마시고'는 상황이지 증상(숙취)이 아니다
        ("머리 아픈데 무슨 약 먹어?", ["두통"]),
        ("목 아프고 열나는데 약 뭐 먹지", ["인후통", "발열"]),
        ("아픈데 무슨 약 먹어?", []),  # 흐릿하면 되묻는다
        ("타이레놀 두통에 먹는 약이야?", None),  # 약을 찾아 달라는 말이 아니다
        ("와파린이랑 같이 먹으면 안 되는 약 뭐 있어", None),  # 병용 질문
        ("강아지 설사 약 추천", None),  # 동물은 수의사
        ("이 약 뭐야", None),
    ],
)
def test_symptom_request(question, terms):
    assert symptom_request(question) == terms


def test_symptom_after_clarify_needs_no_drug_words():
    assert symptom_request("머리가 지끈거려요") is None
    assert symptom_request("머리가 지끈거려요", clarified=True) == ["두통"]


def test_pick_drugs_prefers_narrow_efficacy_and_dedupes():
    wide = SymptomDrug("종합정 (예시)", "이 약은 두통, 치통, 발열, 오한, 근육통에 사용합니다.")
    narrow = SymptomDrug("두통정500밀리그램 (예시)", "이 약은 두통에 사용합니다.")
    same = SymptomDrug("두통정250밀리그램 (예시)", "이 약은 두통에 사용합니다.")
    assert pick_drugs({"두통": [wide, narrow, same]}) == [narrow, wide]


def test_compose_symptom_reply_mentions_alcohol_caution_from_label():
    drugs = [SymptomDrug("졸음정 (예시)", "이 약은 졸음에 사용합니다. 다음 문장.", "임부는 상의할 것. 음주 후에는 복용하지 마십시오.")]
    reply = compose_symptom_reply(["졸음"], drugs, "술 마시고 잠 깨는 약")
    assert "효능에 '졸음'이 적힌 약" in reply
    # 근거: 설명서 원문을 바꾸지 않고 그대로 인용한다 (해요체로 바꾸거나 줄이지 않음)
    assert "졸음정 (예시)\n  효능 원문: “이 약은 졸음에 사용합니다.”" in reply
    assert "주의 원문: “음주 후에는 복용하지 마십시오.”" in reply
    assert "고른 기준:" in reply
    assert "약사나 의사에게 꼭 확인하세요" in reply


def test_chat_finds_drugs_for_symptom_without_ai(client):
    llm = _PlanningLLM()
    _use_llm(llm)
    body = _ask(client, "술마시고 잠깨는약 뭐잇어?")
    assert "졸음방지정 (예시)" in body["reply"] and "두통진통정" not in body["reply"]
    assert "술(음주) 이야기가 있는 약" in body["reply"]
    assert body["tools_used"] == [SYMPTOM_TOOL]
    # 근거 카드: 효능 원문과 음주 주의 원문
    cards = [(c["product_name"], c["section_type"], c["quote"]) for c in body["label_sources"]]
    assert cards == [
        ("졸음방지정 (예시)", "효능", "이 약은 졸음, 피로회복에 사용합니다."),
        ("졸음방지정 (예시)", "주의사항", "음주 후에는 복용 전에 약사와 상의하라는 예시 문장입니다."),
    ]
    assert llm.plans == [] and llm.systems == []  # 어떤 약을 보여 줄지는 AI가 정하지 않는다


def test_chat_clarifies_vague_symptom_then_finds(client):
    body = _ask(client, "아픈데 무슨 약 먹어?")
    assert body["reply"] == CLARIFY_REPLY
    body = _ask(client, "아픈데 무슨 약 먹어?", CLARIFY_REPLY, "머리가 지끈거려요")
    assert "두통진통정 (예시)" in body["reply"]


def test_chat_symptom_without_results_says_ask_pharmacist(client):
    body = _ask(client, "변비약 추천해줘")
    assert "찾지 못했어요" in body["reply"] and "약사" in body["reply"]

"""증상으로 약 찾기 (F07): '술 마시고 잠 깨는 약 뭐 있어?' — 규칙이 식약처 e약은요 효능 검색으로 찾고 정리한다."""

import pytest

from app.rules.symptoms import ALCOHOL_PAINKILLER_NOTE, SymptomDrug, drop_unlisted_drugs, pick_drugs, symptom_evidence, symptom_request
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
        # 증상만 말해도 찾는다 (실측: '두통에 관련된거 뭐있어?', '두통에 필요한 약'이 백과사전 글 조각으로 답함)
        ("두통에 관련된거 뭐있어?", ["두통"]),
        ("두통에 필요한 약", ["두통"]),
        ("배가 너무 아파요", ["복통"]),
        ("배 아플 때 먹는 약 뭐 있어", ["복통"]),
        ("속이 쓰려", ["속쓰림"]),
        ("머리가 어지러워", ["어지러움"]),
        ("아파", []),
        # 약 이름 같은 다른 낱말이 있거나 증상 자체를 물으면 일반 채팅
        ("타이레놀 먹었는데 머리 아파", None),
        ("두통이 뭐야?", None),
        ("왜 머리가 아파?", None),
        ("타이레놀 먹고 술 마셔도 돼?", None),
    ],
)
def test_symptom_request(question, terms):
    assert symptom_request(question) == terms


def test_symptom_after_clarify_needs_no_drug_words():
    # 되묻기 다음에는 다른 낱말이 섞여도 증상으로 찾는다 (증상만 말했으면 되묻기 없이도 찾는다)
    assert symptom_request("머리가 지끈거려요") == ["두통"]
    assert symptom_request("머리가 지끈거려서 일을 못하겠어요") is None
    assert symptom_request("머리가 지끈거려서 일을 못하겠어요", clarified=True) == ["두통"]


def test_pick_drugs_prefers_narrow_efficacy_and_dedupes():
    wide = SymptomDrug("종합정 (예시)", "이 약은 두통, 치통, 발열, 오한, 근육통에 사용합니다.")
    narrow = SymptomDrug("두통정500밀리그램 (예시)", "이 약은 두통에 사용합니다.")
    same = SymptomDrug("두통정250밀리그램 (예시)", "이 약은 두통에 사용합니다.")
    assert pick_drugs({"두통": [wide, narrow, same]}) == [narrow, wide]
    # 괄호 속 성분이 같은 약도 하나만
    a = SymptomDrug("가정(클로닉신) (예시)", "이 약은 두통, 치통에 사용합니다.")
    b = SymptomDrug("나정(클로닉신) (예시)", "이 약은 근육통, 두통, 치통에 사용합니다.")
    assert pick_drugs({"두통": [a, b]}) == [a]


def test_symptom_evidence_quotes_label_text():
    drugs = [SymptomDrug("졸음정 (예시)", "이 약은 졸음에 사용합니다. 다음 문장.", "임부는 상의할 것. 음주 후에는 복용하지 마십시오.")]
    evidence = symptom_evidence(["졸음"], drugs, "술 마시고 잠 깨는 약", [])
    assert "효능에 '졸음'이 적힌 약" in evidence
    # 근거: 설명서 원문을 바꾸지 않고 그대로 인용한다 (해요체로 바꾸거나 줄이지 않음)
    assert "- **졸음정 (예시)** — 효능 원문: “이 약은 졸음에 사용합니다.”" in evidence
    assert "주의 원문: “음주 후에는 복용하지 마십시오.”" in evidence
    assert "**고른 기준**" in evidence and "약사나 의사에게 꼭 확인하세요" in evidence


def test_drop_unlisted_drugs():
    # AI가 찾은 목록 밖의 제품명을 말한 문장은 뺀다 ('어느 정도'의 '정도'는 약 이름이 아니다)
    reply = "가나정은 졸음에 써요. 다라정도 좋아요. 어느 정도 도움이 돼요."
    assert drop_unlisted_drugs(reply, ["가나정(카페인) (예시)"]) == "가나정은 졸음에 써요. 어느 정도 도움이 돼요."


class _SymptomLLM(_PlanningLLM):
    """계획은 정해 둔 대로, 답은 정해 둔 글로."""

    def __init__(self, reply, *actions):
        super().__init__(*actions)
        self.reply = reply

    def chat(self, system, turns):
        self.systems.append(system)
        return self.reply


def test_dizziness_gets_consult_not_drugs(client):
    # 어지러움은 원인이 여러 가지라 약을 찾지 않고 상담을 안내한다 (e약은요의 어지러움은 거의 '멀미에 의한 어지러움')
    _use_llm(_SymptomLLM("어지러울 때는 쉬세요.", ("find_drugs_by_symptom", "어지러움")))
    body = _ask(client, "머리가 어지러워")
    assert "원인이 여러 가지" in body["reply"] and "119" in body["reply"]
    assert body["label_sources"] == []


def test_alcohol_quote_ignores_surgery_words():
    # 실측: 크로낙정 주의사항의 '관상동맥 우회로술(CABG)'을 음주 주의 원문으로 보여 줌.
    # '…마십시오.이 약을'처럼 마침표 뒤에 띄어쓰기가 없어도 문장을 나눈다
    from app.rules.symptoms import ALCOHOL_TALK, SymptomDrug, alcohol_quote

    cautions = "관상동맥 우회로술(CABG) 전후 환자는 복용하지 마십시오.매일 세잔 이상 정기적 음주자는 상의하십시오."
    assert alcohol_quote(SymptomDrug("가나정", "두통", cautions)) == "매일 세잔 이상 정기적 음주자는 상의하십시오."
    assert alcohol_quote(SymptomDrug("가나정", "두통", "수술 후 통증에 쓰십시오.")) == ""
    assert ALCOHOL_TALK.search("어제술마시고 머리아파") and not ALCOHOL_TALK.search("수술 후 아플 때 먹는 약")


def test_symptom_evidence_groups_same_alcohol_quotes_and_warns_painkillers():
    # 실측: '술마시고 머리 아플때 먹는 약'에 같은 '매일 세 잔 이상…' 원문이 약마다 4번 붙음
    caution = "매일 세잔 이상 정기적 음주자가 이 약을 복용할 때는 상의하십시오."
    drugs = [
        SymptomDrug("가정 (예시)", "이 약은 두통에 사용합니다.", caution),
        SymptomDrug("나정 (예시)", "이 약은 두통, 치통에 사용합니다.", caution.replace("세잔", "세 잔")),
    ]
    evidence = symptom_evidence(["두통"], drugs, "술마시고 머리 아플때 먹는 약", [])
    assert evidence.count("주의 원문") == 1 and "- **가정 (예시)·나정 (예시)** — 주의 원문" in evidence
    # 해열진통제 증상이면 술과 함께 먹을 때의 위험을 규칙이 먼저 알린다
    assert evidence.startswith(ALCOHOL_PAINKILLER_NOTE)
    # 술 이야기가 없으면 붙이지 않는다
    assert ALCOHOL_PAINKILLER_NOTE not in symptom_evidence(["두통"], drugs, "머리 아플때 먹는 약", [])


def _no_web():
    # 백과사전 mock은 늘 결과를 준다 — 자료가 하나도 없는 경우를 만들려고 비운다
    from app.dependencies import web_search_dep
    from app.main import app
    from tests.test_chat import _EmptyWeb

    app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()


class _GeneralLLM(_PlanningLLM):
    def chat(self, system, turns):
        self.systems.append(system)
        return (
            "기침이 오래가면 감기 뒤끝이나 알레르기일 수 있어요. 물을 자주 마시고 실내를 촉촉하게 해 주세요. "
            "3주 넘게 이어지면 병원에 가 보세요. 기침약정을 드셔 보세요. "
            "숨이 차거나 피가 섞여 나오면 바로 병원에 가세요. 약이 필요하면 '기침에 먹는 약 뭐 있어?'처럼 물어봐 주세요."
        )



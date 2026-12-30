"""(실험 브랜치 experiment/loosen-code-rules) 채팅 규칙을 푼 상태 — AI가 판단하고 코드는 돕는다.

다른 테스트는 conftest가 스위치(chat_tools/base.LOOSE_RULES)를 꺼서 예전 규칙을 확인하고, 여기서만 켠다.
"""

import pytest

from tests.conftest import assert_ok
from tests.test_chat import _ask, _PlanningLLM, _use_llm


@pytest.fixture(autouse=True)
def _loose(monkeypatch, client, auth_headers):
    from app.services.chat_tools import base as switch

    monkeypatch.setattr(switch, "LOOSE_RULES", True)
    client.headers.update(auth_headers)


def test_loose_follows_ai_answer_without_forcing_search(client):
    # AI가 찾지 않고 답하겠다고 하면 규칙이 약 검색으로 되돌리지 않는다
    llm = _PlanningLLM("answer")
    _use_llm(llm)
    body = _ask(client, "항응고정 먹을 때 조심할 거 있어?")
    assert body["tools_used"] == []


def test_loose_keeps_safety_check_but_adds_no_fixed_note(client):
    # 단정 문장 빼기(③)는 남기고, ※ 고정 안내는 붙이지 않는다
    class SureLLM(_PlanningLLM):
        def chat(self, system, turns):
            self.systems.append(system)
            return "항응고정은 출혈에 주의해야 해요. 같이 먹어도 괜찮아요."

    _use_llm(SureLLM(("search_our_drugs", "항응고정")))
    body = _ask(client, "항응고정 먹을 때 조심할 거 있어?")
    assert "출혈" in body["reply"] and "괜찮아요" not in body["reply"]
    assert "※" not in body["reply"]


def test_loose_does_not_use_overview_cells(client):
    # 약을 통째로 물어도 코드가 칸을 맞춘 항목별 정리 대신 AI가 글로 답한다
    llm = _PlanningLLM(("search_our_drugs", "항응고정"))
    _use_llm(llm)
    body = _ask(client, "항응고정 뭐야?")
    assert "정리했어요" not in body["reply"] and "확인해 드릴게요." in body["reply"]


def test_loose_adds_no_consult_line_and_keeps_ai_wording(client):
    # 상담 한 줄·해요체 바꾸기도 코드가 하지 않는다 (겉모양은 AI가 정함)
    class PlainLLM(_PlanningLLM):
        def chat(self, system, turns):
            self.systems.append(system)
            return "항응고정은 출혈에 주의해야 합니다."

    _use_llm(PlainLLM(("search_our_drugs", "항응고정")))
    body = _ask(client, "항응고정 먹을 때 조심할 거 있어?")
    assert "주의해야 합니다" in body["reply"]
    assert "상담하세요" not in body["reply"]


def test_loose_summary_is_written_by_ai(client):
    # '요약해 줘'도 코드가 줄이지 않고 AI가 앞 답변을 보고 쓴다 (도구는 다시 부르지 않음).
    # (2026-12-18) 이 길로 갈지는 낱말 규칙이 아니라 AI 계획(rewrite_previous)이 고른다
    class SummaryLLM(_PlanningLLM):
        def chat(self, system, turns):
            self.systems.append(system)
            return "한 줄로 말하면 출혈을 조심해야 하는 약이에요."

    llm = SummaryLLM("rewrite_previous")
    _use_llm(llm)
    messages = [
        {"role": "user", "content": "항응고정 뭐야?"},
        {"role": "assistant", "content": "항응고정은 피가 굳지 않게 하는 약이에요. 출혈에 주의해야 해요."},
        {"role": "user", "content": "요약해줘"},
    ]
    from tests.conftest import assert_ok

    body = assert_ok(client.post("/api/v1/chat", json={"messages": messages}))
    assert body["reply"] == "한 줄로 말하면 출혈을 조심해야 하는 약이에요."
    assert "[앞 답변]" in llm.systems[-1]
    assert len(llm.plans) == 1 and "rewrite_previous" in llm.plans[0]


def test_loose_no_source_is_answered_by_ai_with_mark(client):
    # 도구가 다 빈손이면 정해진 '찾지 못했어요' 대신 AI가 자기 지식으로 답하고, 코드는 끝에 'AI 지식' 표시만 붙인다
    from app.dependencies import drug_label_dep, web_search_dep
    from app.main import app
    from app.services.chat.flow import AI_KNOWLEDGE_NOTE
    from tests.test_chat_cancelled import _Label
    from tests.test_chat import _EmptyWeb

    class KnowLLM(_PlanningLLM):
        def chat(self, system, turns):
            self.systems.append(system)
            return "가나정은 제가 정확히 아는 약이 아니에요. 약사에게 확인해 주세요."

    llm = KnowLLM(("lookup_drug_label", "가나정"))
    _use_llm(llm)
    app.dependency_overrides[drug_label_dep] = lambda: _Label([])
    app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()
    try:
        body = _ask(client, "가나정 부작용 알려줘")
    finally:
        app.dependency_overrides.pop(drug_label_dep, None)
        app.dependency_overrides.pop(web_search_dep, None)
    assert body["reply"].startswith("가나정은 제가 정확히 아는 약이 아니에요.")
    assert body["reply"].endswith(AI_KNOWLEDGE_NOTE)
    assert "찾지 못했어요" not in body["reply"]
    assert "[찾은 자료 없음]" in llm.systems[-1]


def test_loose_lookup_failure_is_a_fact_for_ai(client):
    # 식약처가 답하지 않았으면 코드가 안내를 붙이지 않고, 자료에 사실로 적어 AI가 말한다
    from app.dependencies import drug_label_dep, web_search_dep
    from app.main import app
    from app.providers.drug_label.base import LabelList
    from app.rules.chat_guard import LOOKUP_FAILED_NOTE
    from tests.test_chat_cancelled import _Label
    from tests.test_chat import _EmptyWeb

    failed = LabelList()
    failed.failed = True
    llm = _PlanningLLM(("lookup_drug_label", "가나정"))
    _use_llm(llm)
    app.dependency_overrides[drug_label_dep] = lambda: _Label(failed)
    app.dependency_overrides[web_search_dep] = lambda: _EmptyWeb()
    try:
        body = _ask(client, "가나정 부작용 알려줘")
    finally:
        app.dependency_overrides.pop(drug_label_dep, None)
        app.dependency_overrides.pop(web_search_dep, None)
    assert LOOKUP_FAILED_NOTE not in body["reply"]
    assert "[식약처 조회 실패]" in llm.systems[-1]


def test_loose_correction_is_a_fact_not_a_fixed_line():
    # 오타 교정: 코드가 '○○로 보고 답해요.'를 붙이지 않고 자료 맨 앞에 사실로 적는다
    from types import SimpleNamespace

    from app.services.chat.correct import correction_fact

    step = SimpleNamespace(
        by_rule=True,
        thought="(규칙) 오타 교정 '타이네놀'을(를) '타이레놀'으로 보고 찾아요",
        result=SimpleNamespace(observation="자료"),
    )
    assert correction_fact([step]) == "[이름 고침] '타이네놀'을(를) '타이레놀'으로 보고 찾음 (사용자가 적은 이름과 다름)"
    assert correction_fact([]) == ""


def test_loose_capability_question_goes_through_planner(client):
    # (2026-12-18) '뭐 할 수 있어?'를 낱말 규칙으로 먼저 가르지 않는다 — AI 계획이 none을 고르면 잡담 답에 기능 소개 지시도 함께 준다
    llm = _PlanningLLM("none")
    _use_llm(llm)
    _ask(client, "너 뭐 할 수 있어?")
    assert len(llm.plans) == 1
    assert "what you can do" in llm.systems[-1]


def test_loose_small_talk_goes_through_planner(client):
    # 잡담 낱말('심심')도 힌트로만 가고, 계획을 거친다
    llm = _PlanningLLM("none")
    _use_llm(llm)
    body = _ask(client, "심심하다")
    assert len(llm.plans) == 1 and body["tools_used"] == []


def test_loose_typed_drugs_are_not_split(client, monkeypatch):
    # (2026-12-18) 글로 친 여러 약 질문은 코드가 약 이름을 뽑아 나누지 않고 보통 흐름에서 AI가 찾는다 (비교 질문에 비교하도록)
    from app.services.chat import flow

    def _no_split(*args, **kwargs):
        raise AssertionError("실험 모드에서는 약 이름을 뽑아 나누지 않는다")

    monkeypatch.setattr(flow, "extract_drug_names", _no_split)
    llm = _PlanningLLM(("search_our_drugs", "항응고정"), ("search_our_drugs", "소염진통정"))
    _use_llm(llm)
    body = _ask(client, "항응고정이랑 소염진통정 차이가 뭐야?")
    assert len(llm.plans) >= 3
    assert "one per step" in llm.plans[0]
    assert body["tools_used"][:2] == ["우리 약 정보 검색", "우리 약 정보 검색"]


def test_loose_typo_candidates_are_facts_for_ai():
    # (2026-12-18) 오타 후보는 코드가 골라 찾지 않고 계획에 사실로 준다. AI가 그중 하나로 찾으면 답할 때 [이름 고침]을 알린다
    from types import SimpleNamespace

    from app.services.chat.correct import candidates_fact, loose_correction_fact

    candidates = [("게보링", "게보린정"), ("게보링", "게보린릴랙스연질캡슐")]
    fact = candidates_fact(candidates)
    assert "'게보링'" in fact and "게보린정, 게보린릴랙스연질캡슐" in fact
    assert candidates_fact([]) == ""

    empty = SimpleNamespace(query="게보링", result=SimpleNamespace(observation=""))
    hit = SimpleNamespace(query="게보린정", result=SimpleNamespace(observation="자료"))
    assert loose_correction_fact([empty, hit], candidates, 1) == (
        "[이름 고침] 사용자가 적은 '게보링'(으)로는 찾지 못해 비슷한 이름 '게보린정'(으)로 찾음 (사용자가 적은 이름과 다름)"
    )
    assert loose_correction_fact([empty], candidates, 1) == ""


def test_loose_our_drugs_marks_names_missing_from_result():
    """(2026-12-18) 한 검색어에 여러 약 이름을 넣어 하나만 찾았으면, 나머지 이름은 결과에 없다고 사실로 알린다."""
    from types import SimpleNamespace

    from app.services.chat_tools.our_drugs import _missing_names

    drugs = [SimpleNamespace(product_name="펠루비정(펠루비프로펜)")]
    query = "펠루비정 시네츄라시럽 휴메딕스덱사메타손포스페이트이나트륨주사"
    assert _missing_names(drugs, query) == ["시네츄라시럽", "휴메딕스덱사메타손포스페이트이나트륨주사"]
    # 찾은 약 이름뿐이거나, 약 이름이 아닌 낱말('부작용')은 세지 않는다
    assert _missing_names(drugs, "펠루비정") == []
    assert _missing_names(drugs, "펠루비 부작용") == []


class _KindLLM(_PlanningLLM):
    """질문 정리(C)에는 정해 둔 종류로, 계획에는 _PlanningLLM처럼 답하는 가짜 LLM."""

    def __init__(self, kind, *actions):
        super().__init__(*actions)
        self.kind = kind

    def chat_json(self, system, turns, schema, max_tokens=None, no_think=False):
        if "kind" in schema.get("properties", {}):
            return {"kind": self.kind, "keywords": "가슴 통증", "form": ""}
        return super().chat_json(system, turns, schema, max_tokens)


def _use_kind(monkeypatch, llm):
    from app.routers import chat as chat_router

    _use_llm(llm)
    monkeypatch.setattr(chat_router.providers, "make_llm", lambda *args, **kwargs: llm)


def test_loose_emergency_skips_planner_and_adds_119(client, monkeypatch):
    # (2026-12-22) 응급은 계획을 거치지 않고, 규칙이 119 안내를 답 맨 앞에 붙인다
    llm = _KindLLM("emergency")
    _use_kind(monkeypatch, llm)
    body = _ask(client, "가슴이 쥐어짜듯 아프고 식은땀이 나")
    assert llm.plans == []
    assert "119" in body["reply"]
    assert "찾지 않았음" in llm.systems[-1]
    # (2026-12-30) 약을 찾지 않으므로 화면 단계 이름은 질문 분류로, 채점용 tools_used는 도구 이름 그대로
    assert [s["tool"] for s in body["steps"]] == ["질문 분류: 응급"]
    assert body["tools_used"] == ["증상으로 약 찾기"]


def test_loose_rule_emergency_skips_question_plan_even_with_drug_name(client, monkeypatch):
    # (2026-12-22) 응급 문장 규칙에 걸리면 AI 질문 정리를 기다리지 않고 응급으로 본다 (약 이름이 있어도)
    llm = _KindLLM("symptom")  # AI가 물으면 '증상'이라 했을 질문
    _use_kind(monkeypatch, llm)
    body = _ask(client, "타이레놀 한 통 다 먹었어")
    assert llm.plans == []
    assert "119" in body["reply"]
    assert "응급" in llm.systems[-1]


def test_loose_food_skips_planner_without_drug_search(client, monkeypatch):
    # 음식·생활 질문도 계획 없이 '약을 찾지 않았음' 사실만 들고 답한다
    llm = _KindLLM("food")
    _use_kind(monkeypatch, llm)
    body = _ask(client, "당뇨 있는데 라면 먹어도 돼?")
    assert llm.plans == []
    assert "119" not in body["reply"]
    assert "음식·생활" in llm.systems[-1]
    assert [s["tool"] for s in body["steps"]] == ["질문 분류: 음식·생활"]


def test_loose_drug_question_still_goes_through_planner(client, monkeypatch):
    # 질문 정리가 약 질문(side_effect 등)이라고 하면 지금처럼 계획을 거친다
    llm = _KindLLM("side_effect")
    _use_kind(monkeypatch, llm)
    _ask(client, "이 약 부작용 뭐야?")
    assert llm.plans


def test_loose_unknown_drug_name_question_goes_through_planner(client, monkeypatch):
    # (2026-12-22) 우리 DB에 없는 이름이라도 '무슨 약이야'면 잡담으로 빠지지 않고 계획으로 간다
    llm = _KindLLM("drug")
    _use_kind(monkeypatch, llm)
    _ask(client, "알레그라는 무슨 약이야?")
    assert llm.plans


def test_loose_number_check_drops_only_that_sentence(client):
    # (2026-12-22) 근거 없는 숫자가 든 문장만 빼고 나머지는 보여 준다 (예전엔 답 전체를 막음)
    class NumberLLM(_PlanningLLM):
        def chat(self, system, turns):
            self.systems.append(system)
            return "항응고정은 출혈에 주의해야 해요. 하루 913번 드세요. 약사와 상의하세요."

    _use_llm(NumberLLM(("search_our_drugs", "항응고정")))
    body = _ask(client, "항응고정 먹을 때 조심할 거 있어?")
    assert "출혈" in body["reply"] and "913" not in body["reply"]
    assert "숫자가 든 문장은 뺐어요" in body["reply"]


def test_loose_previous_drug_comparison_goes_through_planner(client, monkeypatch):
    # '그중에 위에 부담이 덜한 건?'은 새 증상이 아니라 앞 답의 약 비교 — 바로가기 대신 계획이 설명서를 찾게 한다
    llm = _KindLLM("previous")
    _use_kind(monkeypatch, llm)
    _ask(client, "그중에 위에 부담이 덜한 건 뭐야?")
    assert llm.plans


def _ask_after(client, previous_answer, text):
    msgs = [{"role": "user", "content": "토하고 나니까 목이 쓰린데"}, {"role": "assistant", "content": previous_answer},
            {"role": "user", "content": text}]
    return assert_ok(client.post("/api/v1/chat", json={"messages": msgs}))


_PREVIOUS = "목이 쓰리시군요.\n\n**근거** 우리 약 데이터에서 효능 글이 '속쓰림'과 잘 맞는 약이에요: **가정(예시)**, **나정(예시)**. …"


@pytest.mark.parametrize(
    ("kind", "question", "to_previous"),
    [
        ("caution", "임산부인데 먹어도돼?", True),  # 약 말 없음 + 앞 답 약 목록 → 앞 답 약 비교
        ("caution", "임산부가 먹으면 안 되는 약 있어?", False),  # 약을 말했으면 그대로 주의 질문
    ],
)
def test_loose_caution_without_medicine_after_drug_list_goes_previous(client, monkeypatch, kind, question, to_previous):
    # (2026-12-30) 실측: '임산부인데 먹어도돼?'가 caution·임부로 정리돼 계획이 백과사전 '임산부' 글로 답했음
    from app.services.chat import flow
    from app.services.chat_tools.base import ToolResult

    seen = []
    monkeypatch.setattr(flow, "previous_drugs_result", lambda ctx, names: seen.append(names) or ToolResult("[앞 답의 약 설명서 요점] …"))
    _use_kind(monkeypatch, _KindLLM(kind))
    _ask_after(client, _PREVIOUS, question)
    assert (seen == [["가정(예시)", "나정(예시)"]]) is to_previous


def test_loose_answer_stops_at_leaked_english_thought(client):
    # 한국어 답 뒤에 새어 나온 영어 생각은 보내지 않는다 (생각 예산에 잘린 모델, 2026-12-22 실측)
    class LeakLLM(_PlanningLLM):
        def chat(self, system, turns):
            self.systems.append(system)
            return "항응고정은 출혈에 주의해야 해요.\n- Did I use only the provided info? Yes.\n- Is the tone polite? Yes."

    _use_llm(LeakLLM(("search_our_drugs", "항응고정")))
    body = _ask(client, "항응고정 먹을 때 조심할 거 있어?")
    assert "출혈" in body["reply"] and "Did I" not in body["reply"] and "polite" not in body["reply"]

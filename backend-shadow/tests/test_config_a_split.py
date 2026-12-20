"""구성 A 배선 단위 테스트: 결정(judge·plan)은 decision_llm이, 답변은 llm이 맡는다."""

from app.providers.llm.base import ChatTurn, LLMProvider


class _DecisionLLM(LLMProvider):
    """결정 전용 스텁. 답변(chat)에 쓰이면 실패한다."""

    def __init__(self):
        self.judge_calls = 0
        self.plan_calls = 0

    def chat(self, system, turns):
        raise AssertionError("답변은 메인 LLM이 써야 한다")

    def chat_json(self, system, turns, schema, max_tokens=None):
        props = schema.get("properties", {})
        if "verdict" in props:
            self.judge_calls += 1
            return {"thought": "판단", "verdict": "drugs", "drugs": [], "my_drugs": False}
        self.plan_calls += 1
        return {"thought": "바로 답", "action": "answer", "query": ""}


class _AnswerLLM(LLMProvider):
    """답변 담당 스텁. judge·plan 결정 스키마가 오면 실패한다 (요약 합성은 답변 성형이라 허용)."""

    def __init__(self):
        self.calls = []

    def chat(self, system, turns):
        return "답변은 메드젬마가 씁니다."

    def chat_json(self, system, turns, schema, max_tokens=None):
        props = schema.get("properties", {})
        assert "verdict" not in props and "action" not in props, "결정은 decision_llm이 해야 한다"
        self.calls.append(sorted(props))
        return {k: ([] if k == "efficacy" else "") for k in props}


def test_decision_split_uses_each_llm_for_its_role(client, auth_headers, monkeypatch):
    from app.main import app
    from app.dependencies import llm_dep

    decision = _DecisionLLM()
    monkeypatch.setattr("app.routers.chat.make_planner_llm", lambda settings: decision)
    app.dependency_overrides[llm_dep] = lambda: _AnswerLLM()
    try:
        from tests.test_chat import _ask
        body = _ask(client, "아픈데 무슨 약 먹어?", auth_headers)
    finally:
        app.dependency_overrides.pop(llm_dep, None)
    assert decision.judge_calls >= 1
    assert decision.plan_calls >= 1
    assert body["reply"] == "답변은 메드젬마가 씁니다."


def test_no_decision_llm_behaves_as_before(client, auth_headers):
    # 플래너 없음(기본)에서는 기존과 동일하게 llm 하나로 돈다
    from app.main import app
    from app.dependencies import llm_dep
    from tests.test_chat import _JudgeLLM

    app.dependency_overrides[llm_dep] = lambda: _JudgeLLM(
        ("answer", ""), verdict="drugs", chat_text="답변은 메드젬마가 씁니다."
    )
    try:
        from tests.test_chat import _ask
        body = _ask(client, "아픈데 무슨 약 먹어?", auth_headers)
    finally:
        app.dependency_overrides.pop(llm_dep, None)
    assert "답변은 메드젬마가 씁니다." in body["reply"]

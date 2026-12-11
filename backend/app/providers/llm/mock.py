from app.providers.llm.base import ChatTurn, LLMProvider


class MockLLM(LLMProvider):
    """고정된 문장을 돌려주는 mock."""

    def generate(self, system: str, user: str) -> str:
        return f"[mock 설명] {user[:80]}"

    def chat(self, system: str, turns: list[ChatTurn]) -> str:
        # 숫자를 넣지 않는다 (근거에 없는 숫자는 rules/chat_guard/safety.py가 막는다)
        question = turns[-1].content
        history = "지난 대화 참고" if len(turns) > 1 else "첫 질문"
        return f"[mock 답변] '{question[:60]}'에 대한 답변 자리입니다. ({history})"

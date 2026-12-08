from app.providers.llm.base import LLMProvider


class MockLLM(LLMProvider):
    """고정된 설명 문장을 돌려주는 mock."""

    def generate(self, system: str, user: str) -> str:
        return f"[mock 설명] {user[:80]}"

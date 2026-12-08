from app.providers.llm.base import LLMProvider


class MockLLM(LLMProvider):
    """고정된 설명 문장을 돌려주는 mock."""

    def generate(self, system: str, user: str) -> str:
        return "[mock] 채팅 모델이 아직 연결되지 않아 AI 설명 문장은 없습니다."

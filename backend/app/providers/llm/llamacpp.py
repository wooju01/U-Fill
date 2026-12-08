"""llama.cpp llama-server (OpenAI 호환 API) 채팅 클라이언트 자리. 모델: MedGemma 4B GGUF."""

from app.core.exceptions import NotImplementedYetError
from app.providers.llm.base import LLMProvider


class LlamaCppLLM(LLMProvider):
    def __init__(self, base_url: str, timeout: float) -> None:
        self.base_url = base_url  # 예: CHAT_BASE_URL
        self.timeout = timeout

    def generate(self, system: str, user: str) -> str:
        # TODO: httpx로 POST {base_url}/chat/completions 호출
        raise NotImplementedYetError("llama.cpp 채팅 연동은 아직 구현되지 않았습니다. USE_MOCK=true로 실행하세요.")

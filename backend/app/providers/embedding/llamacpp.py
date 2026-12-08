"""llama.cpp llama-server 임베딩 클라이언트 자리. 모델: bge-m3 GGUF (채팅 서버와 포트 분리)."""

from app.core.exceptions import NotImplementedYetError
from app.providers.embedding.base import EmbeddingProvider


class LlamaCppEmbedding(EmbeddingProvider):
    def __init__(self, base_url: str, model: str, dim: int, timeout: float) -> None:
        self.base_url = base_url  # LLM_BASE_URL (라우터, 포트 하나)
        self.model = model  # EMBED_MODEL — 요청 본문의 "model" 값
        self.dim = dim
        self.timeout = timeout

    def embed(self, texts: list[str]) -> list[list[float]]:
        # TODO: httpx로 POST {base_url}/embeddings 호출 후 차원(dim) 확인
        raise NotImplementedYetError("llama.cpp 임베딩 연동은 아직 구현되지 않았습니다. USE_MOCK=true로 실행하세요.")

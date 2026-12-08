"""llama.cpp llama-server 라우터 임베딩 클라이언트. 모델: bge-m3 (EMBED_MODEL, 1024차원)."""

import httpx

from app.core.exceptions import AppError
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llamacpp_http import post_json


class LlamaCppEmbedding(EmbeddingProvider):
    def __init__(
        self,
        base_url: str,
        model: str,
        dim: int,
        timeout: float,
        transport: httpx.BaseTransport | None = None,
    ) -> None:
        self.base_url = base_url.rstrip("/")  # LLM_BASE_URL (라우터, 포트 하나)
        self.model = model  # EMBED_MODEL — 라우터가 이 이름으로 모델을 골라 올린다
        self.dim = dim  # EMBEDDING_DIM — DB의 vector(차원)과 같아야 한다
        self.timeout = timeout
        self.transport = transport  # 테스트용 가짜 응답

    def embed(self, texts: list[str]) -> list[list[float]]:
        data = post_json(
            f"{self.base_url}/embeddings",
            {"model": self.model, "input": texts},
            self.timeout,
            self.transport,
        )
        try:
            items = sorted(data["data"], key=lambda d: d["index"])
            vectors = [list(map(float, d["embedding"])) for d in items]
        except (KeyError, TypeError, ValueError) as exc:
            raise AppError("LLM_BAD_RESPONSE", "임베딩 응답 형식이 올바르지 않습니다.", 502) from exc

        if len(vectors) != len(texts):
            raise AppError("LLM_BAD_RESPONSE", "임베딩 개수가 입력 개수와 다릅니다.", 502)
        wrong = {len(v) for v in vectors if len(v) != self.dim}
        if wrong:
            raise AppError(
                "EMBEDDING_DIM_MISMATCH",
                "임베딩 차원이 설정(EMBEDDING_DIM)과 다릅니다.",
                500,
                {"expected": self.dim, "got": sorted(wrong)},
            )
        return vectors

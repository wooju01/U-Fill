"""llama.cpp llama-server 임베딩 클라이언트. 모델: bge-m3 GGUF (채팅 서버와 포트 분리).

서버 실행 예: llama-server -m bge-m3-Q8_0.gguf --embedding --pooling cls -ub 8192 -b 8192 -c 8192 --port 8081
"""

import time

import httpx

from app.core.exceptions import AppError
from app.providers.embedding.base import EmbeddingProvider

# 한 번에 보내는 문장 수 (CPU에서 요청이 너무 길어지지 않게)
_BATCH = 16
# 연결이 끊기거나 거부될 때 다시 시도하는 횟수 (서버가 바쁘거나 막 켜지는 중일 때)
_RETRIES = 3


class LlamaCppEmbedding(EmbeddingProvider):
    def __init__(self, base_url: str, model: str, dim: int, timeout: float) -> None:
        self.base_url = base_url.rstrip("/")  # LLM_BASE_URL (라우터, 포트 하나)
        self.model = model  # EMBED_MODEL — 요청 본문의 "model" 값
        self.dim = dim
        self.timeout = timeout

    def embed(self, texts: list[str]) -> list[list[float]]:
        vectors: list[list[float]] = []
        with httpx.Client(timeout=self.timeout) as client:
            for start in range(0, len(texts), _BATCH):
                vectors.extend(self._embed_batch(client, texts[start : start + _BATCH]))
        return vectors

    def _embed_batch(self, client: httpx.Client, batch: list[str]) -> list[list[float]]:
        for attempt in range(_RETRIES + 1):
            try:
                res = client.post(f"{self.base_url}/embeddings", json={"input": batch, "model": self.model})
                res.raise_for_status()
                break
            except httpx.TransportError as e:
                # 연결 끊김·거부는 잠깐 기다렸다 다시 시도 (1, 2, 4초)
                if attempt < _RETRIES:
                    time.sleep(2**attempt)
                    continue
                raise AppError("EMBEDDING_UNAVAILABLE", f"임베딩 서버 호출 실패: {e}", 503) from e
            except httpx.HTTPError as e:
                raise AppError("EMBEDDING_UNAVAILABLE", f"임베딩 서버 호출 실패: {e}", 503) from e

        # OpenAI 호환 응답: data[i].embedding, index 순서로 정렬
        data = sorted(res.json()["data"], key=lambda d: d["index"])
        vectors = [d["embedding"] for d in data]
        if any(len(v) != self.dim for v in vectors):
            raise AppError("EMBEDDING_DIM_MISMATCH", f"임베딩 차원이 EMBEDDING_DIM({self.dim})과 다릅니다.", 500)
        return vectors

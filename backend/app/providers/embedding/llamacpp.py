"""llama.cpp llama-server 라우터 임베딩 클라이언트. 모델: 기본 임베딩 모델(models.jsonc의 default_embedding, 1024차원).

채팅과 같은 라우터(포트 하나, LLM_BASE_URL)에 "model": 기본 임베딩 모델로 요청한다 — 임베딩 전용 서버를 따로 띄우지 않는다.
(Windows 등에서 임베딩 단독 서버를 띄웠다면 LLM_BASE_URL을 그 주소로 — 단독 서버는 model 값을 무시한다.)
약 정보 적재처럼 문장이 많으면 _BATCH개씩 나눠 보낸다 (요청 하나가 너무 길어지지 않게).
"""

import time

import httpx

from app.core.exceptions import AppError
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llamacpp_http import post_json

# 한 번에 보내는 문장 수 (CPU에서 요청이 너무 길어지지 않게)
_BATCH = 16
# 연결이 끊기거나 거부될 때 다시 시도하는 횟수 (서버가 바쁘거나 막 켜지는 중일 때)
_RETRIES = 3


class LlamaCppEmbedding(EmbeddingProvider):
    def __init__(
        self,
        base_url: str,
        model: str,
        dim: int,
        timeout: float,
        transport: httpx.BaseTransport | None = None,
        retry_wait: float = 1.0,
    ) -> None:
        self.base_url = base_url.rstrip("/")  # LLM_BASE_URL (라우터, 포트 하나)
        self.model = model  # models.jsonc 이름 — 라우터가 이 이름으로 모델을 골라 올린다
        self.dim = dim  # EMBEDDING_DIM — DB의 vector(차원)과 같아야 한다
        self.timeout = timeout
        self.transport = transport  # 테스트용 가짜 응답
        self.retry_wait = retry_wait  # 다시 시도 전 기다리는 시간의 기준(1, 2, 4배). 테스트에서는 0

    def embed(self, texts: list[str]) -> list[list[float]]:
        vectors: list[list[float]] = []
        for start in range(0, len(texts), _BATCH):
            vectors.extend(self._embed_batch(texts[start : start + _BATCH]))
        return vectors

    def _post(self, texts: list[str]) -> dict:
        """연결 끊김·거부(LLM_UNAVAILABLE)만 잠깐 기다렸다 다시 시도한다. 시간 초과·서버 오류는 바로 올린다."""
        for attempt in range(_RETRIES + 1):
            try:
                return post_json(
                    f"{self.base_url}/embeddings",
                    {"model": self.model, "input": texts},
                    self.timeout,
                    self.transport,
                )
            except AppError as exc:
                if exc.code != "LLM_UNAVAILABLE" or attempt == _RETRIES:
                    raise
                time.sleep(self.retry_wait * 2**attempt)
        raise AssertionError("도달하지 않음")

    def _embed_batch(self, texts: list[str]) -> list[list[float]]:
        data = self._post(texts)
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

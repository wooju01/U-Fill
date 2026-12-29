"""llama.cpp 라우터의 리랭커(bge-reranker-v2-m3, models.jsonc 'bge-reranker').

채팅·임베딩과 같은 라우터(LLM_BASE_URL)의 /rerank에 "model": "bge-reranker"로 요청한다.
처음 부르면 라우터가 모델(606MB)을 받는다. 원점수(logit)에 sigmoid를 씌워 0~1로 돌려준다 (scripts/embed_eval.py와 같음).
"""

import math

import httpx

from app.providers.llamacpp_http import post_json
from app.providers.rerank.base import Reranker

RERANK_MODEL = "bge-reranker"


def _sigmoid(x: float) -> float:
    return 1 / (1 + math.exp(-x))


class LlamaCppReranker(Reranker):
    def __init__(self, base_url: str, timeout: float, model: str = RERANK_MODEL,
                 transport: httpx.BaseTransport | None = None) -> None:
        self.base_url = base_url.rstrip("/")
        self.timeout = timeout
        self.model = model
        self.transport = transport

    def rerank(self, query: str, docs: list[str]) -> list[float]:
        if not docs:
            return []
        data = post_json(
            f"{self.base_url}/rerank",
            {"model": self.model, "query": query, "documents": docs, "top_n": len(docs)},
            self.timeout,
            self.transport,
        )
        scores = [0.0] * len(docs)
        for item in data.get("results", []):
            scores[item["index"]] = _sigmoid(float(item["relevance_score"]))
        return scores

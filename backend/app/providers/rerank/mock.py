"""mock 리랭커: 질문 낱말이 문서에 몇 개 들어 있는지로 점수를 낸다."""

from app.providers.rerank.base import Reranker


class MockReranker(Reranker):
    def rerank(self, query: str, docs: list[str]) -> list[float]:
        words = [w for w in query.split() if w]
        if not words:
            return [0.0] * len(docs)
        return [sum(w in d for w in words) / len(words) for d in docs]

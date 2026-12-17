"""임베딩 인터페이스."""

from abc import ABC, abstractmethod


class EmbeddingProvider(ABC):
    @abstractmethod
    def embed(self, texts: list[str]) -> list[list[float]]:
        """문장 목록을 벡터 목록으로 바꾼다. 벡터 차원은 EMBEDDING_DIM."""

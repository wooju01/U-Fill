import hashlib

from app.providers.embedding.base import EmbeddingProvider


class MockEmbedding(EmbeddingProvider):
    """문장 해시로 만든 고정 벡터를 돌려주는 mock (같은 문장 → 같은 벡터)."""

    def __init__(self, dim: int) -> None:
        self.dim = dim

    def embed(self, texts: list[str]) -> list[list[float]]:
        vectors = []
        for text in texts:
            digest = hashlib.sha256(text.encode("utf-8")).digest()
            vectors.append([digest[i % len(digest)] / 255.0 for i in range(self.dim)])
        return vectors

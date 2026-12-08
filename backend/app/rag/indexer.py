"""약 정보 → 청크 → 임베딩 → drug_chunks 저장 자리."""

from dataclasses import dataclass

from app.providers.embedding.base import EmbeddingProvider
from app.rag.chunker import chunk_text
from app.schemas.drugs import DrugDetail


@dataclass(frozen=True)
class ChunkVector:
    drug_id: int
    section_type: str
    body: str
    embedding: list[float]


def build_chunk_vectors(drug: DrugDetail, embedder: EmbeddingProvider) -> list[ChunkVector]:
    """약 하나의 항목들을 청크로 자르고 임베딩한다. DB 저장은 호출하는 쪽(스크립트)이 맡는다."""
    pairs = [(s.section_type, c) for s in drug.sections for c in chunk_text(s.body)]
    if not pairs:
        return []
    vectors = embedder.embed([c for _, c in pairs])
    return [ChunkVector(drug.id, st, body, vec) for (st, body), vec in zip(pairs, vectors)]

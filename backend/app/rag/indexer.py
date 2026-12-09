"""약 정보 → 청크 → 임베딩. DB 저장은 호출하는 쪽(scripts/ingest_e_drug.py)이 맡는다."""

from dataclasses import dataclass

from app.providers.embedding.base import EmbeddingProvider
from app.rag.chunker import chunk_text
from app.schemas.drugs import DrugSection


@dataclass(frozen=True)
class ChunkVector:
    section_index: int  # sections 목록에서의 위치 (저장 시 section id와 연결)
    section_type: str
    body: str
    embedding: list[float]


def embedding_input(product_name: str, section_type: str, body: str) -> str:
    """임베딩할 문장. 제품명과 항목 이름을 앞에 붙여 '타이레놀 부작용' 같은 질문도 잘 맞게 한다."""
    return f"{product_name} · {section_type}: {body}"


def build_chunk_vectors(
    product_name: str,
    sections: list[DrugSection],
    embedder: EmbeddingProvider,
    skip_types: frozenset[str] = frozenset(),
) -> list[ChunkVector]:
    """약 하나의 항목들을 청크로 자르고 임베딩한다. skip_types 항목은 저장만 하고 임베딩하지 않는다."""
    items = [
        (i, s.section_type, c)
        for i, s in enumerate(sections)
        if s.section_type not in skip_types
        for c in chunk_text(s.body)
    ]
    if not items:
        return []
    vectors = embedder.embed([embedding_input(product_name, st, c) for _, st, c in items])
    return [ChunkVector(i, st, body, vec) for (i, st, body), vec in zip(items, vectors)]

"""F06 임베딩 기반 통합 검색 (RAG)."""

from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.rag.retriever import Retriever
from app.schemas.drugs import DrugKind
from app.schemas.search import SearchResponse

_SYSTEM = "검색된 약 정보만 근거로, 의학적 판단 없이 2문장 이내로 설명하라."


def unified_search(
    embedder: EmbeddingProvider,
    retriever: Retriever,
    llm: LLMProvider,
    query: str,
    kind: DrugKind | None,
    top_k: int = 5,
) -> SearchResponse:
    vector = embedder.embed([query])[0]
    hits = retriever.search(query, vector, kind, top_k)
    if hits:
        context = " / ".join(h.snippet for h in hits)
        answer = llm.generate(_SYSTEM, f"질문: {query}\n근거: {context}")
    else:
        answer = "관련 정보를 찾지 못했습니다."
    return SearchResponse(query=query, answer=answer, hits=hits)

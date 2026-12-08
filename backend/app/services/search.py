"""F06 임베딩 기반 통합 검색 (RAG)."""

from collections.abc import Callable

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
    load_by_name: Callable[[str], int] | None = None,
) -> SearchResponse:
    """load_by_name: 제품명 일치 결과가 없을 때 공공 API에서 받아 와 저장하는 함수 (새로 저장한 건수를 돌려줌)."""
    vector = embedder.embed([query])[0]
    hits = retriever.search(query, vector, kind, top_k)
    # 제품명에 검색어가 그대로 들어간 약(score 1.0)이 없을 때만 공공 API에서 찾는다
    # (오타 허용으로 비슷한 이름만 걸린 경우에도 찾아본다. 예: '리피토' → '리피클')
    exact = any(h.match == "name" and h.score >= 1.0 for h in hits)
    if load_by_name and not exact and load_by_name(query) > 0:
        hits = retriever.search(query, vector, kind, top_k)
    if hits:
        context = " / ".join(h.snippet for h in hits)
        answer = llm.generate(_SYSTEM, f"질문: {query}\n근거: {context}")
    else:
        answer = "관련 정보를 찾지 못했습니다."
    return SearchResponse(query=query, answer=answer, hits=hits)

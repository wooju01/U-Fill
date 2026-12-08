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
    # 공공 API에서 같은 이름의 약을 더 받아 온다 (DB에 일부만 있어도 나머지를 채움).
    # 언제 실제로 API를 부를지(제품명처럼 보이는지, 이미 찾아본 이름인지)는 load_by_name이 정한다.
    if load_by_name and load_by_name(query) > 0:
        hits = retriever.search(query, vector, kind, top_k)
    exact = any(h.match == "name" and h.score >= 1.0 for h in hits)
    # 제품명 검색이면(이름에 검색어가 그대로 들어간 약이 있으면) 그 약들만 보여 준다
    # (의미 검색 결과로 빈자리를 채우면 '콜대원'에 상관없는 약이 섞임)
    if exact:
        hits = [h for h in hits if h.match == "name" and h.score >= 1.0]
    if hits:
        context = " / ".join(h.snippet for h in hits)
        answer = llm.generate(_SYSTEM, f"질문: {query}\n근거: {context}")
    else:
        answer = "관련 정보를 찾지 못했습니다."
    return SearchResponse(query=query, answer=answer, hits=hits)

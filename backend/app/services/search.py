"""F06 임베딩 기반 통합 검색 (RAG)."""

from collections.abc import Callable, Iterator

from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.core.exceptions import AppError
from app.rag.retriever import Retriever
from app.schemas.drugs import DrugKind
from app.schemas.search import SearchHit, SearchResponse

_SYSTEM = "검색된 약 정보만 근거로, 의학적 판단 없이 2문장 이내로 설명하라."


def unified_search(
    embedder: EmbeddingProvider,
    retriever: Retriever,
    llm: LLMProvider,
    query: str,
    kind: DrugKind | None,
    top_k: int = 5,
    load_by_name: Callable[[str, DrugKind | None], int] | None = None,
) -> SearchResponse:
    """kind: human/animal로 좁혀 검색 (None이면 전체).

    load_by_name: 검색어를 공공 API에서 실시간으로 찾아 새 약을 저장하는 함수 (새로 저장한 건수를 돌려줌).
    """
    vector = embedder.embed([query])[0]
    hits = retriever.search(query, vector, kind, top_k)
    # 공공 API에서 같은 이름의 약을 더 받아 온다 (DB에 일부만 있어도 나머지를 채움).
    # 언제 실제로 API를 부를지(제품명처럼 보이는지, 이미 찾아본 이름인지)는 load_by_name이 정한다.
    if load_by_name and load_by_name(query, kind) > 0:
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


def _answer(llm: LLMProvider, query: str, hits: list[SearchHit]) -> str:
    if not hits:
        return "관련 정보를 찾지 못했습니다."
    context = " / ".join(h.snippet for h in hits)
    return llm.generate(_SYSTEM, f"질문: {query}\n근거: {context}")


# API 하나의 결과: (출처 이름, 검색 결과)
ApiResult = tuple[str, list[SearchHit]]


def unified_search_stream(
    embedder: EmbeddingProvider,
    retriever: Retriever,
    llm: LLMProvider,
    query: str,
    kind: DrugKind | None,
    top_k: int,
    api_search: Callable[[str, DrugKind | None], Iterator[ApiResult]] | None,
) -> Iterator[dict]:
    """공공 API 검색 결과를 API 응답이 올 때마다 바로 돌려준다 (DB 검색 결과는 섞지 않음).

    이벤트(dict):
      {"type": "hits", "stage": "api", "source": "식약처 e약은요", "hits": [...]}  API 하나의 결과 (앞 결과 뒤에 붙임)
      {"type": "hits", "stage": "semantic", "hits": [...]}  API에서 하나도 못 찾았을 때만: 저장된 내용의 의미 검색
      {"type": "answer", "answer": "..."}
      {"type": "error", "code": ..., "message": ...}       실패한 단계 (앞서 보낸 결과는 그대로 둠)
      {"type": "done"}
    문장 검색(띄어쓰기 있는 검색어)은 제품명 API로 찾을 수 없어 바로 의미 검색으로 간다.
    """
    hits: list[SearchHit] = []
    try:
        if api_search:
            for source, found in api_search(query, kind):
                hits += found
                yield {"type": "hits", "stage": "api", "source": source, "hits": found}
        if not hits:
            vector = embedder.embed([query])[0]
            hits = retriever.search(query, vector, kind, top_k)
            yield {"type": "hits", "stage": "semantic", "hits": hits}
        yield {"type": "answer", "answer": _answer(llm, query, hits[:top_k])}
    except AppError as e:
        yield {"type": "error", "code": e.code, "message": e.message}
    yield {"type": "done"}

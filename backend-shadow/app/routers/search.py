"""F06 통합 검색: 일반 검색(임베딩 RAG) + 공공 API 실시간 스트리밍 검색."""

import json
from collections.abc import Callable, Iterator

from fastapi import APIRouter, Depends, Query
from fastapi.responses import StreamingResponse

from app.dependencies import api_search_dep, embedding_dep, llm_dep, name_loader_dep, retriever_dep
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.rag.retriever import Retriever
from app.schemas.common import DISCLAIMER
from app.schemas.drugs import DrugKind
from app.schemas.search import SearchResponse
from app.services import search as service

router = APIRouter(prefix="/api/v1/search", tags=["F06 통합 검색"])

KIND_QUERY = Query(None, description="human(사람 약) / animal(동물용 약). 비우면 전체")


@router.get("", response_model=SearchResponse)
def search(
    q: str = Query(..., min_length=1, max_length=200),
    kind: DrugKind | None = KIND_QUERY,
    top_k: int = Query(5, ge=1, le=50),
    embedder: EmbeddingProvider = Depends(embedding_dep),
    retriever: Retriever = Depends(retriever_dep),
    llm: LLMProvider = Depends(llm_dep),
    load_by_name: Callable[[str, DrugKind | None], int] | None = Depends(name_loader_dep),
) -> SearchResponse:
    return service.unified_search(embedder, retriever, llm, q, kind, top_k, load_by_name)


@router.get("/stream", response_class=StreamingResponse)
def search_stream(
    q: str = Query(..., min_length=1, max_length=200),
    kind: DrugKind | None = KIND_QUERY,
    top_k: int = Query(5, ge=1, le=50),
    embedder: EmbeddingProvider = Depends(embedding_dep),
    retriever: Retriever = Depends(retriever_dep),
    llm: LLMProvider = Depends(llm_dep),
    api_search=Depends(api_search_dep),
) -> StreamingResponse:
    """공공 API 검색 결과를 API 응답이 올 때마다 한 줄(NDJSON)씩 보낸다.

    첫 줄은 {"type": "start", "query", "disclaimer"}. 그다음은 services/search.unified_search_stream 참고.
    """

    def lines() -> Iterator[str]:
        yield _line({"type": "start", "query": q, "disclaimer": DISCLAIMER})
        for event in service.unified_search_stream(embedder, retriever, llm, q, kind, top_k, api_search):
            if "hits" in event:
                event = {**event, "hits": [h.model_dump() for h in event["hits"]]}
            yield _line(event)

    # 프록시가 모아서 한꺼번에 보내지 않게
    headers = {"Cache-Control": "no-cache", "X-Accel-Buffering": "no"}
    return StreamingResponse(lines(), media_type="application/x-ndjson", headers=headers)


def _line(event: dict) -> str:
    return json.dumps(event, ensure_ascii=False) + "\n"

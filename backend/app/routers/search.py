"""F06 임베딩 기반 통합 검색 (RAG, pgvector)."""

from collections.abc import Callable

from fastapi import APIRouter, Depends, Query

from app.dependencies import embedding_dep, llm_dep, name_loader_dep, retriever_dep
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.rag.retriever import Retriever
from app.schemas.drugs import DrugKind
from app.schemas.search import SearchResponse
from app.services import search as service

router = APIRouter(prefix="/api/v1/search", tags=["F06 통합 검색"])


@router.get("", response_model=SearchResponse)
def search(
    q: str = Query(..., min_length=1, max_length=200),
    kind: DrugKind | None = Query(None),
    top_k: int = Query(5, ge=1, le=20),
    embedder: EmbeddingProvider = Depends(embedding_dep),
    retriever: Retriever = Depends(retriever_dep),
    llm: LLMProvider = Depends(llm_dep),
    load_by_name: Callable[[str], int] | None = Depends(name_loader_dep),
) -> SearchResponse:
    return service.unified_search(embedder, retriever, llm, q, kind, top_k, load_by_name)

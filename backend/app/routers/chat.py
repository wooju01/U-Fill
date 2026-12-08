"""F07 AI 채팅."""

from fastapi import APIRouter, Depends

from app.core.config import Settings, get_settings
from app.dependencies import embedding_dep, llm_dep, retriever_dep, web_search_dep
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.web_search.base import WebSearchProvider
from app.rag.retriever import Retriever
from app.schemas.chat import ChatRequest, ChatResponse
from app.services import chat as service

router = APIRouter(prefix="/api/v1/chat", tags=["F07 AI 채팅"])


@router.post("", response_model=ChatResponse)
def chat(
    body: ChatRequest,
    embedder: EmbeddingProvider = Depends(embedding_dep),
    retriever: Retriever = Depends(retriever_dep),
    llm: LLMProvider = Depends(llm_dep),
    web: WebSearchProvider = Depends(web_search_dep),
    settings: Settings = Depends(get_settings),
) -> ChatResponse:
    return service.chat(
        embedder, retriever, llm, web, body.messages, web_max_results=settings.web_search_max_results
    )

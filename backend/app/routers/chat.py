"""F07 AI 채팅 (도구를 고르는 에이전트)."""

from fastapi import APIRouter, Depends

from app.core.config import Settings, get_settings
from app.dependencies import (
    drug_label_dep,
    embedding_dep,
    llm_dep,
    my_meds_repo_dep,
    profile_id_dep,
    public_data_dep,
    retriever_dep,
    web_search_dep,
)
from app.providers.drug_label.base import DrugLabelProvider
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.public_data.base import PublicDataClient
from app.providers.web_search.base import WebSearchProvider
from app.rag.retriever import Retriever
from app.repositories.my_meds import MyMedsRepository
from app.schemas.chat import ChatRequest, ChatResponse
from app.services import chat as service
from app.services.chat_tools import ToolContext

router = APIRouter(prefix="/api/v1/chat", tags=["F07 AI 채팅"])


@router.post("", response_model=ChatResponse)
def chat(
    body: ChatRequest,
    embedder: EmbeddingProvider = Depends(embedding_dep),
    llm: LLMProvider = Depends(llm_dep),
    retriever: Retriever = Depends(retriever_dep),
    web: WebSearchProvider = Depends(web_search_dep),
    label: DrugLabelProvider = Depends(drug_label_dep),
    client: PublicDataClient = Depends(public_data_dep),
    my_meds: MyMedsRepository = Depends(my_meds_repo_dep),
    profile_id: str = Depends(profile_id_dep),
    settings: Settings = Depends(get_settings),
) -> ChatResponse:
    # 도구가 쓸 저장소·프로바이더를 묶는다. 검색어·질문 벡터는 서비스가 채운다
    def ctx_factory(search_text: str, query_vector: list[float]) -> ToolContext:
        return ToolContext(
            retriever=retriever,
            web=web,
            label=label,
            client=client,
            my_meds=my_meds,
            profile_id=profile_id,
            search_text=search_text,
            query_vector=query_vector,
            web_max_results=settings.web_search_max_results,
        )

    return service.chat(embedder, llm, ctx_factory, body.messages)

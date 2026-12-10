"""F07 AI 채팅 (생각하고 도구를 부르는 에이전트).

- POST /api/v1/chat: 최종 답변만 한 번에
- POST /api/v1/chat/stream: 진행 상황(생각 중·도구 호출·결과)을 한 줄씩 보내고 마지막 줄에 최종 답변 (NDJSON)
- POST /api/v1/chat/photo: 사진에서 약 이름을 찾아 확인한다 (답변은 사용자가 이름을 확인한 뒤 글자 질문으로)
"""

import logging
from collections.abc import Callable, Iterator

from fastapi import APIRouter, BackgroundTasks, Depends, File, Request, UploadFile
from fastapi.responses import StreamingResponse

from app.core.config import Settings, get_settings
from app.core.errors import get_request_id
from app.core.exceptions import AppError
from app.dependencies import (
    current_user_dep,
    drug_label_dep,
    drugs_repo_dep,
    embedding_dep,
    llm_dep,
    medications_repo_dep,
    ocr_dep,
    prompts_dep,
    public_data_dep,
    retriever_dep,
    save_chat_labels_in_background,
    web_search_dep,
)
from app.prompts import ChatPrompts
from app.providers.drug_label.base import DrugLabel, DrugLabelProvider
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.base import PublicDataClient
from app.providers.web_search.base import WebSearchProvider
from app.rag.retriever import Retriever
from app.repositories.drugs import DrugsRepository
from app.repositories.medications import MedicationsRepository
from app.schemas.auth import UserPublic
from app.routers._image import MAX_IMAGE_BYTES, check_image
from app.schemas.chat import ChatEvent, ChatPhotoResponse, ChatRequest, ChatResponse
from app.schemas.common import ErrorResponse
from app.services import chat as service
from app.services import chat_photo
from app.services.chat_tools import ToolContext

logger = logging.getLogger(__name__)

router = APIRouter(prefix="/api/v1/chat", tags=["F07 AI 채팅"])

CtxFactory = Callable[[str, list[float]], ToolContext]


def ctx_factory_dep(
    background: BackgroundTasks,
    retriever: Retriever = Depends(retriever_dep),
    web: WebSearchProvider = Depends(web_search_dep),
    label: DrugLabelProvider = Depends(drug_label_dep),
    client: PublicDataClient = Depends(public_data_dep),
    drugs: DrugsRepository = Depends(drugs_repo_dep),
    my_meds: MedicationsRepository = Depends(medications_repo_dep),
    user: UserPublic = Depends(current_user_dep),
    settings: Settings = Depends(get_settings),
) -> CtxFactory:
    """도구가 쓸 저장소·프로바이더를 묶는다. 검색어·질문 벡터는 서비스가 채운다.

    식약처에서 찾은 설명서는 응답이 끝난 뒤(스트리밍도 마지막 줄을 보낸 뒤) 우리 약 데이터에 저장·임베딩한다.
    채팅 중에 임베딩하면 llama 서버가 채팅 모델을 내리고 임베딩 모델을 올려 답이 늦어진다.
    """
    found: list[DrugLabel] = []
    background.add_task(save_chat_labels_in_background, found, settings)

    def factory(search_text: str, query_vector: list[float]) -> ToolContext:
        return ToolContext(
            retriever=retriever,
            web=web,
            label=label,
            client=client,
            drugs=drugs,
            my_meds=my_meds,
            # 로그인한 사용자의 내 약 목록 (지훈님 F01: 사용자별 복약 목록)
            profile_id=str(user.id),
            search_text=search_text,
            query_vector=query_vector,
            web_max_results=settings.web_search_max_results,
            found_labels=found,
        )

    return factory


def _error_line(error: ErrorResponse) -> str:
    # 표준 오류 형식은 details가 비어 있어도 키를 남긴다
    return ChatEvent(type="error", message=error.message, error=error).model_dump_json(exclude={"step", "response"}) + "\n"


@router.post("", response_model=ChatResponse)
def chat(
    body: ChatRequest,
    embedder: EmbeddingProvider = Depends(embedding_dep),
    llm: LLMProvider = Depends(llm_dep),
    prompts: ChatPrompts = Depends(prompts_dep),
    ctx_factory: CtxFactory = Depends(ctx_factory_dep),
) -> ChatResponse:
    return service.chat(embedder, llm, prompts, ctx_factory, body.messages, body.drug_names)


@router.post(
    "/stream",
    response_class=StreamingResponse,
    responses={200: {"description": "ChatEvent를 한 줄에 하나씩 (NDJSON)", "content": {"application/x-ndjson": {}}}},
)
def chat_stream(
    request: Request,
    body: ChatRequest,
    embedder: EmbeddingProvider = Depends(embedding_dep),
    llm: LLMProvider = Depends(llm_dep),
    prompts: ChatPrompts = Depends(prompts_dep),
    ctx_factory: CtxFactory = Depends(ctx_factory_dep),
) -> StreamingResponse:
    request_id = get_request_id(request)
    events = service.chat_events(embedder, llm, prompts, ctx_factory, body.messages, body.drug_names)

    def lines() -> Iterator[str]:
        # 응답을 이미 보내기 시작해서 HTTP 상태 코드로 오류를 알릴 수 없다 → 마지막 줄에 표준 오류 형식으로 보낸다
        try:
            for event in events:
                yield event.model_dump_json(exclude_none=True) + "\n"
        except AppError as exc:
            error = ErrorResponse(code=exc.code, message=exc.message, status=exc.status, request_id=request_id, details=exc.details)
            yield _error_line(error)
        except Exception:
            logger.exception("채팅 스트림 처리 중 오류 (request_id=%s)", request_id)
            error = ErrorResponse(code="INTERNAL_ERROR", message="서버 내부 오류가 발생했습니다.", status=500, request_id=request_id)
            yield _error_line(error)

    # 동기 제너레이터는 스레드에서 돌아가므로 LLM·외부 API 호출이 서버를 막지 않는다
    return StreamingResponse(lines(), media_type="application/x-ndjson", headers={"Cache-Control": "no-cache", "X-Accel-Buffering": "no"})


@router.post("/photo", response_model=ChatPhotoResponse)
def chat_photo_drugs(
    image: UploadFile = File(..., description="약 봉투·처방전·약 상자 사진 (저장하지 않음)"),
    ocr: OCRProvider = Depends(ocr_dep),
    drugs: DrugsRepository = Depends(drugs_repo_dep),
    label: DrugLabelProvider = Depends(drug_label_dep),
    web: WebSearchProvider = Depends(web_search_dep),
) -> ChatPhotoResponse:
    # 식약처 조회가 느려서 동기 함수로 둔다 (스레드에서 돌아 서버를 막지 않는다)
    data = check_image(image, image.file.read(MAX_IMAGE_BYTES + 1))
    return ChatPhotoResponse(drugs=chat_photo.find_photo_drugs(ocr, drugs, label, web, data))

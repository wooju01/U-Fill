"""F07 AI 채팅 (생각하고 도구를 부르는 에이전트).

- WS /api/v1/chat/ws: 채팅 화면이 쓰는 주소. 질문(ask)을 받으면 서버가 연결과 상관없이 답을 끝까지 만들어 대화 기록(DB)에
  저장하고, 진행 상황을 실시간으로 보낸다. 새로고침 뒤에는 이어받기(resume)로 받은 곳부터 다시 보낸다
- GET/DELETE /api/v1/chat/conversations[/{id}]: 내 대화 목록·내용·지우기 (다른 기기에서 로그인해도 같은 대화)
- POST /api/v1/chat: 최종 답변만 한 번에 (대화 기록을 화면이 보냄, 저장하지 않음 — 테스트·다른 용도)
- POST /api/v1/chat/stream: 진행 상황을 한 줄씩 (NDJSON, 저장하지 않음)
- POST /api/v1/chat/photo: 사진에서 약 이름을 찾아 확인한다 (답변은 사용자가 이름을 확인한 뒤 글자 질문으로). 2026-12-28부터 화면은 쓰지 않음
- POST /api/v1/chat/envelope-record: 채팅의 약 봉투·알약 모달에서 끝난 분석 결과(찾은 약 목록)와 사진을 대화에 남긴다
"""

import asyncio
import logging
from collections.abc import Callable, Iterator
from dataclasses import dataclass

from fastapi import APIRouter, BackgroundTasks, Depends, File, Form, Request, UploadFile, WebSocket, WebSocketDisconnect
from fastapi.concurrency import run_in_threadpool
from fastapi.responses import Response, StreamingResponse
from pydantic import ValidationError

from app.core.config import Settings, get_settings
from app.core.errors import get_request_id
from app.core.exceptions import AppError, NotFoundError
from app.dependencies import (
    chat_model_parts,
    ChatAnswerDbOpener,
    chat_answer_db_dep,
    care_visits_repo_dep,
    consent_forms_repo_dep,
    consents_repo_dep,
    chat_history_repo_dep,
    chat_jobs_dep,
    make_combo_taboo_fetcher,
    make_ingredient_saver,
    current_user_dep,
    date_memos_repo_dep,
    drug_label_dep,
    drugs_repo_dep,
    embedding_dep,
    envelope_lookup_dep,
    llm_dep,
    medications_repo_dep,
    ocr_dep,
    ocr_jobs_repo_dep,
    prompts_dep,
    retriever_dep,
    save_chat_labels_in_background,
    sessions_repo_dep,
    users_repo_dep,
    verify_access_token,
    web_search_dep,
)
from app.core import llm_server
from app.prompts import PROMPTS, ChatPrompts
from app.prompts.loader import model_defaults
from app.providers.drug_label.base import DrugLabel, DrugLabelProvider
from app.providers.embedding.base import EmbeddingProvider
from app.providers import factory as providers
from app.providers.llm.base import LLMProvider
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.mock import MockPublicDataClient
from app.providers.web_search.base import WebSearchProvider
from app.rag.retriever import Retriever
from app.repositories.care_visits import CareVisitsRepository
from app.repositories.consents import ConsentFormsRepository, ConsentsRepository
from app.repositories.date_memos import DateMemosRepository
from app.repositories.drugs import DrugsRepository
from app.repositories.chat_history import ChatHistoryRepository
from app.repositories.medications import MedicationsRepository
from app.repositories.sessions import SessionsRepository
from app.repositories.users import UsersRepository
from app.schemas.auth import UserPublic
from app.routers._image import MAX_IMAGE_BYTES, check_image
from app.schemas.chat import (
    ChatAsk,
    ChatEvent,
    ChatModelOption,
    ChatModels,
    ChatPhotoResponse,
    EnvelopeRecordCard,
    EnvelopeRecorded,
    PhotoCardMark,
    PhotoCardMarked,
    ChatRequest,
    ChatResponse,
    ChatResume,
)
from app.schemas.chat_history import (
    ConversationDeleted,
    ConversationDetail,
    ConversationList,
    ConversationRename,
    ConversationRenamed,
    StoredMessage,
)
from app.schemas.common import ErrorResponse
from app.services import chat as service
from app.services import chat_photo
from app.services import consents as consent_service
from app.services import ocr as envelope_service
from app.repositories.ocr_jobs import OcrJobsRepository
from app.services.chat_jobs import (
    ChatJob,
    ChatJobs,
    history_messages,
    fail_photo_card,
    finish_photo_card,
    mark_photo_card,
    run_answer,
    save_photo_card,
    start_photo_card,
    start_answer,
    start_in_background,
)
from app.services.chat_tools import ToolContext

logger = logging.getLogger(__name__)

router = APIRouter(prefix="/api/v1/chat", tags=["F07 AI 채팅"])

CtxFactory = Callable[[str, list[float]], ToolContext]


def ctx_factory_dep(
    background: BackgroundTasks,
    retriever: Retriever = Depends(retriever_dep),
    web: WebSearchProvider = Depends(web_search_dep),
    label: DrugLabelProvider = Depends(drug_label_dep),
    drugs: DrugsRepository = Depends(drugs_repo_dep),
    my_meds: MedicationsRepository = Depends(medications_repo_dep),
    care_visits: CareVisitsRepository = Depends(care_visits_repo_dep),
    date_memos: DateMemosRepository = Depends(date_memos_repo_dep),
    user: UserPublic = Depends(current_user_dep),
    settings: Settings = Depends(get_settings),
) -> CtxFactory:
    """도구가 쓸 저장소·프로바이더를 묶는다. 검색어·질문 벡터는 서비스가 채운다.

    식약처에서 찾은 설명서는 응답이 끝난 뒤(스트리밍도 마지막 줄을 보낸 뒤) 우리 약 데이터에 저장·임베딩한다.
    채팅 중에 임베딩하면 llama 서버가 채팅 모델을 내리고 임베딩 모델을 올려 답이 늦어진다.
    """
    found: list[DrugLabel] = []
    background.add_task(save_chat_labels_in_background, found, settings)
    return tool_context_factory(
        retriever, web, label, drugs, my_meds, care_visits, date_memos, user.id, settings, found
    )


def tool_context_factory(
    retriever: Retriever,
    web: WebSearchProvider,
    label: DrugLabelProvider,
    drugs: DrugsRepository,
    my_meds: MedicationsRepository,
    care_visits: CareVisitsRepository,
    date_memos: DateMemosRepository,
    user_id: int,
    settings: Settings,
    found: list[DrugLabel],
) -> CtxFactory:
    """도구가 쓸 저장소·프로바이더를 묶는 함수를 만든다 (HTTP 채팅과 답변 작업이 함께 쓴다)."""
    combo = make_combo_taboo_fetcher(settings, drugs)
    save_ingredients = make_ingredient_saver(settings)
    # 증상으로 약 찾기의 C 방식 (질문 정리는 기본 채팅 모델, 그다음 임베딩·리랭커 — 같은 8080 라우터)
    c_llm, c_embedder, c_reranker = (
        providers.make_llm(settings), providers.make_embedding(settings), providers.make_reranker(settings)
    )

    def factory(search_text: str, query_vector: list[float]) -> ToolContext:
        return ToolContext(
            retriever=retriever,
            web=web,
            label=label,
            # mock 예시 DUR 규칙은 약 데이터가 mock일 때만 (실제 DB에서는 DUR 병용금기 combo_taboos만)
            client=drugs if isinstance(drugs, MockPublicDataClient) else None,
            drugs=drugs,
            my_meds=my_meds,
            # 로그인한 사용자의 내 정보 (F01: 사용자별 복약·진찰·메모)
            care_visits=care_visits,
            date_memos=date_memos,
            user_id=str(user_id),
            search_text=search_text,
            query_vector=query_vector,
            web_max_results=settings.web_search_max_results,
            found_labels=found,
            # 실제 DUR 병용금기 (지원님 상세 화면과 같은 조회·저장). mock DB이거나 키가 없으면 None → mock 규칙만
            combo_taboos=combo,
            llm=c_llm,
            embedder=c_embedder,
            reranker=c_reranker,
            save_ingredients=save_ingredients,
        )

    return factory


@dataclass(frozen=True)
class ChatAnswerer:
    """답변 작업 하나를 끝까지 도는 데 필요한 것. 요청이 끝난 뒤에도 쓰므로 DB 저장소는 작업 안에서 따로 연다."""

    embedder: EmbeddingProvider
    llm: LLMProvider
    prompts: ChatPrompts
    web: WebSearchProvider
    label: DrugLabelProvider
    open_db: ChatAnswerDbOpener
    jobs: ChatJobs
    settings: Settings

    def start(
        self,
        user_id: int,
        conversation_id: int | None,
        question: str,
        drug_names: list[str],
        model: str | None = None,
    ) -> ChatJob:
        """질문·빈 답을 대화 기록에 넣고 백그라운드로 답을 만든다. 돌려준 작업으로 진행 상황을 읽는다.

        model: 화면에서 고른 채팅 모델(비우면 기본 채팅 모델). 고를 수 없는 모델이면 질문을 저장하기 전에 오류를 낸다.
        """
        llm, prompts = (self.llm, self.prompts) if not model else chat_model_parts(self.settings, model)
        with self.open_db() as db:
            started = start_answer(db.history, self.jobs, user_id, conversation_id, question, prompts.model)
        job = ChatJob(
            message_id=started.answer.id, user_id=user_id, conversation_id=started.conversation.id, model=prompts.model
        )
        start_in_background(self.jobs, job, lambda j: self._work(j, drug_names, llm, prompts))
        return job

    def _work(self, job: ChatJob, drug_names: list[str], llm: LLMProvider, prompts: ChatPrompts) -> None:
        found: list[DrugLabel] = []
        with self.jobs.turn(job), self.open_db() as db:
            ctx_factory = tool_context_factory(
                db.retriever, self.web, self.label, db.drugs, db.my_meds,
                db.care_visits, db.date_memos, job.user_id, self.settings, found
            )
            messages = history_messages(db.history, job.conversation_id)
            events = service.chat_events(self.embedder, llm, prompts, ctx_factory, messages, drug_names)
            run_answer(job, events, db.history)
        # 답을 다 만든 뒤: 식약처에서 찾은 설명서를 우리 약 데이터에 저장·임베딩 (HTTP 채팅과 같음)
        save_chat_labels_in_background(found, self.settings)


def chat_answerer_dep(
    embedder: EmbeddingProvider = Depends(embedding_dep),
    llm: LLMProvider = Depends(llm_dep),
    prompts: ChatPrompts = Depends(prompts_dep),
    web: WebSearchProvider = Depends(web_search_dep),
    label: DrugLabelProvider = Depends(drug_label_dep),
    open_db: ChatAnswerDbOpener = Depends(chat_answer_db_dep),
    jobs: ChatJobs = Depends(chat_jobs_dep),
    settings: Settings = Depends(get_settings),
) -> ChatAnswerer:
    return ChatAnswerer(embedder, llm, prompts, web, label, open_db, jobs, settings)


def _error_line(error: ErrorResponse) -> str:
    # 표준 오류 형식은 details가 비어 있어도 키를 남긴다
    return ChatEvent(type="error", message=error.message, error=error).model_dump_json(exclude={"step", "response"}) + "\n"


@router.get("/models", response_model=ChatModels)
def chat_models(settings: Settings = Depends(get_settings)) -> ChatModels:
    """채팅에서 고를 수 있는 모델: 프롬프트가 등록된(팀이 시험한) 모델. 기본값(models.jsonc)이 맨 앞.

    llama 서버 설정에 없는 모델은 available=false (AI가 mock이면 모두 고를 수 있음).
    llama 서버에 묻지 못하면(5초 안에 답이 없음) '모름'으로 보고 모두 고를 수 있게 둔다 — 답을 만드는 중에는 라우터가
    모델을 갈아 끼우느라 늦게 답해, 전부 '설치 안 됨'이 되면 화면이 고른 모델(E4B)을 기본 모델(4B)로 바꿔 버렸다 (실측).
    """
    default = model_defaults()[0]
    served = None if settings.is_mock("llm") else llm_server.served_models(settings.llm_base_url)
    options = [
        ChatModelOption(id=p.model, label=p.label or p.model, available=served is None or p.model in served)
        for p in PROMPTS.values()
    ]
    options.sort(key=lambda o: o.id != default)
    return ChatModels(models=options, default=default)


def _model_parts(body: ChatRequest, settings: Settings, llm: LLMProvider, prompts: ChatPrompts) -> tuple[LLMProvider, ChatPrompts]:
    """요청에 모델을 고르면 그 모델의 AI 연결·프롬프트, 아니면 기본 모델(models.jsonc)."""
    return chat_model_parts(settings, body.model) if body.model else (llm, prompts)


@router.post("", response_model=ChatResponse)
def chat(
    body: ChatRequest,
    settings: Settings = Depends(get_settings),
    embedder: EmbeddingProvider = Depends(embedding_dep),
    llm: LLMProvider = Depends(llm_dep),
    prompts: ChatPrompts = Depends(prompts_dep),
    ctx_factory: CtxFactory = Depends(ctx_factory_dep),
) -> ChatResponse:
    llm, prompts = _model_parts(body, settings, llm, prompts)
    return service.chat(embedder, llm, prompts, ctx_factory, body.messages, body.drug_names)


@router.post(
    "/stream",
    response_class=StreamingResponse,
    responses={200: {"description": "ChatEvent를 한 줄에 하나씩 (NDJSON)", "content": {"application/x-ndjson": {}}}},
)
def chat_stream(
    request: Request,
    body: ChatRequest,
    settings: Settings = Depends(get_settings),
    embedder: EmbeddingProvider = Depends(embedding_dep),
    llm: LLMProvider = Depends(llm_dep),
    prompts: ChatPrompts = Depends(prompts_dep),
    ctx_factory: CtxFactory = Depends(ctx_factory_dep),
) -> StreamingResponse:
    request_id = get_request_id(request)
    llm, prompts = _model_parts(body, settings, llm, prompts)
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
    image: UploadFile = File(..., description="약 봉투·처방전·약 상자 사진 (원본은 저장하지 않고 보기용으로 줄인 사진만 대화에 남김)"),
    question: str = Form("", max_length=2000, description="사진과 함께 적은 글자"),
    conversation_id: int | None = Form(None, description="카드를 남길 대화방 (없으면 새로 만듦)"),
    history: ChatHistoryRepository = Depends(chat_history_repo_dep),
    chat_jobs: ChatJobs = Depends(chat_jobs_dep),
    ocr: OCRProvider = Depends(ocr_dep),
    drugs: DrugsRepository = Depends(drugs_repo_dep),
    jobs: OcrJobsRepository = Depends(ocr_jobs_repo_dep),
    lookup: Callable[[list[str]], None] | None = Depends(envelope_lookup_dep),
    consents: ConsentsRepository = Depends(consents_repo_dep),
    forms: ConsentFormsRepository = Depends(consent_forms_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> ChatPhotoResponse:
    # 사진에는 이름·병원·병명 같은 민감정보가 있어 건강정보 동의 없이는 읽지 않는다 (OCR 전에 막음, 화면이 먼저 동의서를 띄움)
    if not consent_service.has_consent(forms, consents, str(user.id), consent_service.HEALTH_INFO_KEY):
        raise AppError("CONSENT_REQUIRED", "사진을 분석하려면 민감정보(건강정보) 수집·이용에 동의해야 해요.", 403)
    # OCR·식약처 조회가 느려서 동기 함수로 둔다 (스레드에서 돌아 서버를 막지 않는다)
    data = check_image(image, image.file.read(MAX_IMAGE_BYTES + 1))

    # 사진을 받자마자 대화 기록에 먼저 남긴다 (분석 1~3분 중에 다른 곳에 갔다 와도 사진과 '분석 중' 카드가 보이게).
    # 다시 열었을 때 어떤 사진으로 물었는지 보이게 줄인 사진을 함께 남긴다 (원본은 남기지 않음)
    started = start_photo_card(history, chat_jobs, user.id, conversation_id, question, chat_photo.shrink_photo(data))

    # 약 봉투 분석(F05, 소휘님 코드)을 그대로 부른다 — 흐린 글자 가리기·우리 약 데이터 확인·공공 API 조회·제안이 같다
    # 사진에서 읽은 조제일자도 넘긴다 (확인 카드의 '내 정보에 추가'가 쓴다)
    read: dict[str, str | None] = {}

    def analyze(image_bytes: bytes):
        result = envelope_service.analyze_envelope(
            ocr, jobs, drugs, image_bytes, lookup, other_names=chat_photo.drug_name_candidates
        )
        read["dispense_date"] = result.dispense_date
        return result

    # 화면이 떠나 연결이 끊겨도 이 함수는 끝까지 돌아 카드를 채운다 (동기 함수라 스레드에서 끝까지 실행됨)
    try:
        found = chat_photo.find_photo_drugs(data, analyze)
    except AppError as exc:
        fail_photo_card(history, chat_jobs, started, exc.message)
        raise
    except Exception:
        fail_photo_card(history, chat_jobs, started, "사진을 분석하지 못했어요. 다시 올려 주세요.")
        raise
    # 확인 카드를 채운다 (읽은 글자 전체는 남기지 않음)
    card = {"drugs": [d.model_dump(mode="json") for d in found], "dispense_date": read.get("dispense_date"), "question": question.strip()}
    finish_photo_card(history, chat_jobs, started, card)
    return ChatPhotoResponse(
        drugs=found, dispense_date=read.get("dispense_date"),
        conversation_id=started.conversation.id, message_id=started.answer.id,
    )


@router.post("/envelope-record", response_model=EnvelopeRecorded)
def record_envelope(
    card: str = Form(..., max_length=20000, description="찾은 약 목록·조제일자 JSON (EnvelopeRecordCard)"),
    image: UploadFile | None = File(None, description="분석한 약 봉투 사진 (보기용으로 줄여 남김, 없으면 카드만)"),
    question: str = Form("", max_length=2000, description="모달에서 고른 약으로 할 질문 (대화방 제목에 씀)"),
    conversation_id: int | None = Form(None, description="카드를 남길 대화방 (없으면 새로 만듦)"),
    history: ChatHistoryRepository = Depends(chat_history_repo_dep),
    chat_jobs: ChatJobs = Depends(chat_jobs_dep),
    consents: ConsentsRepository = Depends(consents_repo_dep),
    forms: ConsentFormsRepository = Depends(consent_forms_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> EnvelopeRecorded:
    """채팅의 약 봉투 모달(사용자 결정 2026-12-28)·알약 모달(2026-12-29, card.kind 'pill', source 'pill_modal')에서
    '이 약으로 질문하기'를 누르면 분석 결과의 요점을 대화에 남긴다.

    분석은 모달이 약 봉투 화면과 같은 /ocr/envelope/stream으로 이미 했다. 여기서는 사진(보기용으로 줄인 것)과
    찾은 약 목록만 남긴다 — 사용자 말(사진) + 카드(extra.photo_card, source 'envelope_modal'). 질문은 이어서 WebSocket으로 묻는다.
    사진에서 읽은 약 정보를 남기므로 건강정보 동의가 있어야 한다(403). 답·분석 중인 대화방이면 409.
    """
    if not consent_service.has_consent(forms, consents, str(user.id), consent_service.HEALTH_INFO_KEY):
        raise AppError("CONSENT_REQUIRED", "사진을 분석하려면 민감정보(건강정보) 수집·이용에 동의해야 해요.", 403)
    try:
        parsed = EnvelopeRecordCard.model_validate_json(card)
    except ValidationError as exc:
        raise AppError("VALIDATION_ERROR", "찾은 약 목록이 올바르지 않아요.", 422, {"errors": exc.errors(include_url=False, include_input=False)}) from None
    if parsed.kind == "pill" and len(parsed.drugs) != 1:
        raise AppError("VALIDATION_ERROR", "알약 사진은 후보 중 약 하나만 골라 남길 수 있어요.", 422)
    photo = None
    if image is not None:
        photo = chat_photo.shrink_photo(check_image(image, image.file.read(MAX_IMAGE_BYTES + 1)))
    # 사진(줄인 것)은 chat_photos, 고른 약 이름·카드는 chat_messages.extra.photo_card에 남는다 (save_photo_card)
    source = "pill_modal" if parsed.kind == "pill" else "envelope_modal"
    saved = {**parsed.model_dump(mode="json"), "question": question.strip(), "source": source}
    started = save_photo_card(history, chat_jobs, user.id, conversation_id, question, saved, photo)
    return EnvelopeRecorded(conversation_id=started.conversation.id, message_id=started.answer.id)


@router.patch("/photo-cards/{message_id}", response_model=PhotoCardMarked)
def mark_photo(
    message_id: int,
    body: PhotoCardMark,
    user: UserPublic = Depends(current_user_dep),
    history: ChatHistoryRepository = Depends(chat_history_repo_dep),
) -> PhotoCardMarked:
    """사진 카드에서 질문했는지·내 정보에 추가했는지 남긴다 (다시 열어도 같은 버튼 상태). 남의 카드는 404."""
    return PhotoCardMarked(card=mark_photo_card(history, user.id, message_id, body.used, body.added))


@router.get("/photos/{message_id}", response_class=Response, responses={200: {"content": {"image/jpeg": {}}}})
def get_photo(
    message_id: int,
    user: UserPublic = Depends(current_user_dep),
    history: ChatHistoryRepository = Depends(chat_history_repo_dep),
) -> Response:
    """채팅에 올린 사진 (보기용으로 줄인 것). 내 대화의 사진만, 없거나 남의 사진이면 404."""
    found = history.get_photo(user.id, message_id)
    if found is None:
        raise NotFoundError("사진을 찾을 수 없어요.")
    data, mime = found
    # 민감정보라 브라우저 공용 캐시·프록시에 남기지 않는다
    return Response(content=data, media_type=mime, headers={"Cache-Control": "private, no-store"})


# ---------- 대화 기록 (다른 기기에서 로그인해도 같은 대화) ----------


@router.get("/conversations", response_model=ConversationList)
def list_conversations(
    user: UserPublic = Depends(current_user_dep),
    history: ChatHistoryRepository = Depends(chat_history_repo_dep),
    jobs: ChatJobs = Depends(chat_jobs_dep),
) -> ConversationList:
    """내 대화 목록 (최근 대화가 위). 답을 만드는 중이면 answering, 다른 답이 끝나기를 기다리는 중이면 waiting."""
    items = []
    for c in history.list_conversations(user.id):
        job = jobs.running_in(c.id)
        waiting = job is not None and job.waiting
        # 사진을 분석하는 중인 방도 '답변 중'으로 보인다
        answering = (job is not None and not waiting) or jobs.photo_in(c.id)
        items.append(c.model_copy(update={"answering": answering, "waiting": waiting}))
    return ConversationList(items=items)


@router.get("/conversations/{conversation_id}", response_model=ConversationDetail)
def get_conversation(
    conversation_id: int,
    user: UserPublic = Depends(current_user_dep),
    history: ChatHistoryRepository = Depends(chat_history_repo_dep),
) -> ConversationDetail:
    """대화 내용. 답이 pending이면 아직 만드는 중 — 화면은 WebSocket resume으로 이어받는다."""
    conversation = history.get_conversation(user.id, conversation_id)
    if conversation is None:
        raise NotFoundError("대화를 찾을 수 없어요.")
    return ConversationDetail(conversation=conversation, messages=history.list_messages(conversation.id))


@router.delete("/conversations/{conversation_id}", response_model=ConversationDeleted)
def delete_conversation(
    conversation_id: int,
    user: UserPublic = Depends(current_user_dep),
    history: ChatHistoryRepository = Depends(chat_history_repo_dep),
) -> ConversationDeleted:
    """대화를 지운다 (말도 함께). 답을 만드는 중이었으면 끝난 답은 버려진다."""
    if not history.delete_conversation(user.id, conversation_id):
        raise NotFoundError("대화를 찾을 수 없어요.")
    return ConversationDeleted(id=conversation_id)


@router.patch("/conversations/{conversation_id}", response_model=ConversationRenamed)
def rename_conversation(
    conversation_id: int,
    body: ConversationRename,
    user: UserPublic = Depends(current_user_dep),
    history: ChatHistoryRepository = Depends(chat_history_repo_dep),
) -> ConversationRenamed:
    """대화 제목을 바꾼다 (처음에는 첫 질문이 제목). 목록 순서는 그대로."""
    conversation = history.rename_conversation(user.id, conversation_id, body.title)
    if conversation is None:
        raise NotFoundError("대화를 찾을 수 없어요.")
    return ConversationRenamed(conversation=conversation)


# ---------- WebSocket 채팅 ----------
# 브라우저 WebSocket은 헤더를 붙일 수 없어 연결 뒤 첫 메시지로 토큰을 받는다 (주소에 넣으면 로그에 남을 수 있음).
# 그래서 이 주소는 전 API 공통 로그인 확인(main.py) 밖의 라우터에 둔다.
#
# 화면 → 서버: {"type":"auth","token"} (처음 한 번) / {"type":"ask", ChatAsk} / {"type":"resume", ChatResume} / {"type":"ping"}
# 서버 → 화면: {"type":"ready"} / {"type":"started","conversation_id","message_id"} /
#   진행 상황 ChatEvent + {"message_id","seq"} (seq: 0부터, 이어받기 때 from_seq로 보냄) /
#   {"type":"stored","message"} (작업이 이미 메모리에 없으면 대화 기록의 답) / {"type":"error","error"} / {"type":"ping"}
# 연결이 끊겨도 답은 서버에서 끝까지 만들어져 대화 기록에 저장된다.
ws_router = APIRouter(prefix="/api/v1/chat", tags=["F07 AI 채팅"])

# 연결 뒤 토큰을 기다리는 시간(초)
WS_AUTH_TIMEOUT = 10
# 새 진행 상황이 없을 때 연결 확인 메시지를 보내는 간격(초)
WS_PING_SECONDS = 15
# 로그인 실패로 닫을 때의 코드 (4000번대는 앱이 정하는 코드)
WS_CLOSE_UNAUTHORIZED = 4401


def _ws_error(exc: AppError) -> dict:
    return {
        "type": "error",
        "message": exc.message,
        "error": {"code": exc.code, "message": exc.message, "status": exc.status, "details": exc.details},
    }


def _release(*repos: object) -> None:
    """로그인 확인에 쓴 DB 세션을 돌려준다 (연결 내내 DB 연결 하나를 붙잡지 않도록)."""
    for repo in repos:
        session = getattr(repo, "session", None)
        if session is not None:
            session.close()


async def _send_job(websocket: WebSocket, job: ChatJob, from_seq: int) -> None:
    """작업의 진행 상황을 from_seq번째부터 끝까지 보낸다. 연결이 끊기면 멈추지만 작업은 계속된다."""
    seq = from_seq
    while True:
        new, done = await run_in_threadpool(job.wait_from, seq, WS_PING_SECONDS)
        for event in new:
            await websocket.send_json({**event, "message_id": job.message_id, "seq": seq})
            seq += 1
        if done and not new:
            return
        if not new:
            await websocket.send_json({"type": "ping"})


def _stored_answer(answerer: ChatAnswerer, user_id: int, message_id: int) -> StoredMessage:
    """메모리에 작업이 없을 때(끝난 지 오래됐거나 서버가 다시 켜짐) 대화 기록의 답을 읽는다. 내 것만."""
    with answerer.open_db() as db:
        message = db.history.get_message(message_id)
        if message is None or db.history.get_conversation(user_id, message.conversation_id) is None:
            raise NotFoundError("답변을 찾을 수 없어요.")
        return message


@ws_router.websocket("/ws")
async def chat_ws(
    websocket: WebSocket,
    users: UsersRepository = Depends(users_repo_dep),
    sessions: SessionsRepository = Depends(sessions_repo_dep),
    answerer: ChatAnswerer = Depends(chat_answerer_dep),
    settings: Settings = Depends(get_settings),
) -> None:
    await websocket.accept()
    try:
        first = await asyncio.wait_for(websocket.receive_json(), WS_AUTH_TIMEOUT)
        if not isinstance(first, dict) or first.get("type") != "auth":
            raise AppError("UNAUTHORIZED", "로그인이 필요합니다.", 401)
        auth = await run_in_threadpool(verify_access_token, str(first.get("token") or ""), users, sessions, settings)
    except AppError as exc:
        await websocket.send_json(_ws_error(exc))
        await websocket.close(WS_CLOSE_UNAUTHORIZED)
        return
    except (TimeoutError, ValueError, WebSocketDisconnect):
        await websocket.close(WS_CLOSE_UNAUTHORIZED)
        return
    finally:
        _release(users, sessions)
    user_id = auth.user.id
    await websocket.send_json({"type": "ready"})

    try:
        while True:
            data = await websocket.receive_json()
            kind = data.get("type") if isinstance(data, dict) else None
            try:
                if kind == "ask":
                    ask = ChatAsk.model_validate(data)
                    job = await run_in_threadpool(
                        answerer.start, user_id, ask.conversation_id, ask.content, ask.drug_names, ask.model
                    )
                    await websocket.send_json(
                        {"type": "started", "conversation_id": job.conversation_id, "message_id": job.message_id}
                    )
                    await _send_job(websocket, job, 0)
                elif kind == "resume":
                    resume = ChatResume.model_validate(data)
                    job = answerer.jobs.get(resume.message_id, user_id)
                    if job is not None:
                        await _send_job(websocket, job, resume.from_seq)
                    else:
                        message = await run_in_threadpool(_stored_answer, answerer, user_id, resume.message_id)
                        await websocket.send_json({"type": "stored", "message": message.model_dump(mode="json")})
                elif kind == "ping":
                    await websocket.send_json({"type": "pong"})
                else:
                    raise AppError("INVALID_REQUEST", "알 수 없는 요청이에요.", 422)
            except ValidationError as exc:
                details = exc.errors(include_url=False, include_input=False, include_context=False)
                await websocket.send_json(_ws_error(AppError("VALIDATION_ERROR", "요청 형식이 올바르지 않아요.", 422, details)))
            except AppError as exc:
                await websocket.send_json(_ws_error(exc))
    except (WebSocketDisconnect, RuntimeError, OSError):
        # 화면이 닫혀도 만들던 답은 서버에서 끝까지 만들어 대화 기록에 저장된다
        # (보내는 중에 끊기면 서버 구현에 따라 RuntimeError·OSError로 올 수 있다)
        return

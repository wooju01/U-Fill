"""F05 약 봉투 사진 분석 (OCR → 약 이름·복용방법 추출).

건강정보 동의가 있어야 분석하고, 분석이 끝나면 보기용으로 줄인 사진을 analysis_photos에 남긴다 (2026-12-29 사용자 결정).
"""

import logging
import queue
import threading
from collections.abc import AsyncIterator, Callable

import anyio

from fastapi import APIRouter, Depends, File, Request, UploadFile
from fastapi.responses import StreamingResponse

from app.core.errors import get_request_id
from app.core.exceptions import AppError
from app.dependencies import (
    analysis_photos_repo_dep,
    consent_forms_repo_dep,
    consents_repo_dep,
    current_user_dep,
    drugs_repo_dep,
    envelope_lookup_dep,
    envelope_ocr_dep,
    ocr_jobs_repo_dep,
)
from app.providers.ocr.base import OCRProvider
from app.repositories.analysis_photos import AnalysisPhotosRepository
from app.repositories.consents import ConsentFormsRepository, ConsentsRepository
from app.repositories.drugs import DrugsRepository
from app.repositories.ocr_jobs import OcrJobsRepository
from app.routers._image import MAX_IMAGE_BYTES, check_image
from app.schemas.auth import UserPublic
from app.schemas.common import ErrorResponse
from app.schemas.ocr import (
    EnvelopeNameCheckRequest,
    EnvelopeNameCheckResponse,
    OcrEnvelopeEvent,
    OcrEnvelopeResponse,
)
from app.services import analysis_photos as photo_store
from app.services import ocr as service

router = APIRouter(prefix="/api/v1/ocr", tags=["F05 약 봉투 분석"])
logger = logging.getLogger(__name__)


class _Cancelled(Exception):
    """화면이 분석을 취소했다 (AppError가 아니어서 분석 안의 오류 처리에 잡히지 않는다)."""


# async가 아닌 def: Surya 분석이 1분 안팎 걸려서 다른 요청을 막지 않게 스레드에서 돈다
@router.post("/envelope", response_model=OcrEnvelopeResponse)
def analyze_envelope(
    image: UploadFile = File(..., description="약 봉투 사진 (분석이 끝나면 보기용으로 줄인 사진만 저장)"),
    ocr: OCRProvider = Depends(envelope_ocr_dep),
    repo: OcrJobsRepository = Depends(ocr_jobs_repo_dep),
    # 읽은 이름 확인·비슷한 이름 제안용 약 데이터 (MOCK_DRUG_DB=false면 DB)
    catalog: DrugsRepository = Depends(drugs_repo_dep),
    # 약 데이터에 없는 이름을 공공 API에서 찾아 넣는 함수 (mock이거나 API 설정이 없으면 None)
    lookup: Callable[[list[str]], None] | None = Depends(envelope_lookup_dep),
    photos: AnalysisPhotosRepository = Depends(analysis_photos_repo_dep),
    consents: ConsentsRepository = Depends(consents_repo_dep),
    forms: ConsentFormsRepository = Depends(consent_forms_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> OcrEnvelopeResponse:
    # 사진에 이름·병원·약국이 있어 건강정보 동의 없이는 읽지 않는다 (화면이 먼저 동의서를 띄움)
    photo_store.require_photo_consent(forms, consents, user.id)
    data = check_image(image, image.file.read(MAX_IMAGE_BYTES + 1))
    result = service.analyze_envelope(ocr, repo, catalog, data, lookup)
    photo_store.save_photo(photos, user.id, "envelope", data)
    return result


@router.post(
    "/envelope/stream",
    response_class=StreamingResponse,
    responses={200: {"description": "OcrEnvelopeEvent를 한 줄에 하나씩 (NDJSON)", "content": {"application/x-ndjson": {}}}},
)
def analyze_envelope_stream(
    request: Request,
    image: UploadFile = File(..., description="약 봉투 사진 (분석이 끝나면 보기용으로 줄인 사진만 저장)"),
    ocr: OCRProvider = Depends(envelope_ocr_dep),
    repo: OcrJobsRepository = Depends(ocr_jobs_repo_dep),
    catalog: DrugsRepository = Depends(drugs_repo_dep),
    lookup: Callable[[list[str]], None] | None = Depends(envelope_lookup_dep),
    photos: AnalysisPhotosRepository = Depends(analysis_photos_repo_dep),
    consents: ConsentsRepository = Depends(consents_repo_dep),
    forms: ConsentFormsRepository = Depends(consent_forms_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> StreamingResponse:
    """위와 같은 분석을 하면서 단계·읽은 줄 수·찾는 약 이름을 한 줄씩 보낸다 (사용자 결정: 진행 상황 표시). 마지막 줄은 done 또는 error.

    사진 검사·동의 오류는 보내기 전이라 일반 오류 응답으로 돌려준다. 읽은 글자 전체는 결과(done)에만 들어 있다.
    사진은 분석이 끝까지 됐을 때만 저장한다 (취소한 사진은 남기지 않음).
    """
    photo_store.require_photo_consent(forms, consents, user.id)
    data = check_image(image, image.file.read(MAX_IMAGE_BYTES + 1))
    request_id = get_request_id(request)
    events: queue.Queue[OcrEnvelopeEvent | None] = queue.Queue()
    # 화면이 '분석 취소'로 연결을 끊으면 켜진다. 분석은 다음 단계로 넘어가기 전에 멈춘다 (사용자 요청: 취소한 사진은 분석하지 않음)
    cancelled = threading.Event()

    def check() -> None:
        if cancelled.is_set():
            raise _Cancelled

    def progress(kind: str, count: int | None) -> None:
        # 글자를 읽는 중('lines')에 멈추면 OCR 서버와의 연결도 끊겨 서버도 읽기를 그만둔다
        check()
        if kind == "lines":
            events.put(OcrEnvelopeEvent(type="lines", count=count))
        else:
            events.put(OcrEnvelopeEvent(type="step", step=kind))

    def on_search(names: list[str], total: int) -> None:
        check()
        events.put(OcrEnvelopeEvent(type="search", names=names, count=total))

    checked_lookup = None
    if lookup:

        def checked_lookup(terms: list[str], *args) -> None:
            # 공공 API 조회(최대 60초) 앞뒤에서도 취소를 본다
            check()
            lookup(terms, *args)
            check()

        checked_lookup.report = getattr(lookup, "report", None)  # type: ignore[attr-defined]

    def work() -> None:
        # 분석은 진행 상황을 함수로 알리므로 따로 돌리고, 알린 것을 차례로 보낸다
        try:
            result = service.analyze_envelope(ocr, repo, catalog, data, checked_lookup, progress, on_search=on_search)
            check()
            photo_store.save_photo(photos, user.id, "envelope", data)
            events.put(OcrEnvelopeEvent(type="done", result=result))
        except _Cancelled:
            logger.info("약 봉투 분석을 취소함 (request_id=%s)", request_id)
        except AppError as exc:
            error = ErrorResponse(code=exc.code, message=exc.message, status=exc.status, request_id=request_id, details=exc.details)
            events.put(OcrEnvelopeEvent(type="error", error=error))
        except Exception:
            logger.exception("약 봉투 분석 중 오류 (request_id=%s)", request_id)
            error = ErrorResponse(code="INTERNAL_ERROR", message="서버 내부 오류가 발생했습니다.", status=500, request_id=request_id)
            events.put(OcrEnvelopeEvent(type="error", error=error))
        finally:
            events.put(None)

    async def lines() -> AsyncIterator[str]:
        worker = threading.Thread(target=work, daemon=True)
        worker.start()
        try:
            # 기다리는 동안 연결이 끊기면 바로 여기서 멈추도록 (abandon_on_cancel). 남은 대기 스레드는 다음 알림을 받고 끝난다
            while (event := await anyio.to_thread.run_sync(events.get, abandon_on_cancel=True)) is not None:
                yield event.model_dump_json(exclude_none=True) + "\n"
        finally:
            # 연결이 끊겼으면(취소) 분석을 멈추게 알리고, 분석 스레드가 끝날 때까지 기다린다 —
            # 그래야 DB 세션(의존성)이 쓰는 도중에 닫히지 않는다
            cancelled.set()
            with anyio.CancelScope(shield=True):
                await anyio.to_thread.run_sync(worker.join)

    # 프록시가 모아서 한꺼번에 보내지 않게
    headers = {"Cache-Control": "no-cache", "X-Accel-Buffering": "no"}
    return StreamingResponse(lines(), media_type="application/x-ndjson", headers=headers)


# async가 아닌 def: 공공 API 조회가 최대 60초 걸려서 다른 요청을 막지 않게 스레드에서 돈다
@router.post("/envelope/check-name", response_model=EnvelopeNameCheckResponse)
def check_edited_name(
    body: EnvelopeNameCheckRequest,
    catalog: DrugsRepository = Depends(drugs_repo_dep),
    lookup: Callable[[list[str]], None] | None = Depends(envelope_lookup_dep),
) -> EnvelopeNameCheckResponse:
    """분석 결과에서 직접 고친 약 이름을 사진 분석과 같은 기준으로 다시 찾는다 (사용자 결정)."""
    return service.check_edited_name(catalog, body.name, lookup)

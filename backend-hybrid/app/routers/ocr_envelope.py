"""F05 약 봉투 사진 분석 (OCR → 약 이름·복용방법 추출)."""

import logging
import queue
import threading
from collections.abc import Callable, Iterator

from fastapi import APIRouter, Depends, File, Request, UploadFile
from fastapi.responses import StreamingResponse

from app.core.errors import get_request_id
from app.core.exceptions import AppError
from app.dependencies import drugs_repo_dep, envelope_lookup_dep, envelope_ocr_dep, ocr_jobs_repo_dep
from app.providers.ocr.base import OCRProvider
from app.repositories.drugs import DrugsRepository
from app.repositories.ocr_jobs import OcrJobsRepository
from app.routers._image import MAX_IMAGE_BYTES, check_image
from app.schemas.common import ErrorResponse
from app.schemas.ocr import (
    EnvelopeNameCheckRequest,
    EnvelopeNameCheckResponse,
    OcrEnvelopeEvent,
    OcrEnvelopeResponse,
)
from app.services import ocr as service

router = APIRouter(prefix="/api/v1/ocr", tags=["F05 약 봉투 분석"])
logger = logging.getLogger(__name__)


# async가 아닌 def: Surya 분석이 1분 안팎 걸려서 다른 요청을 막지 않게 스레드에서 돈다
@router.post("/envelope", response_model=OcrEnvelopeResponse)
def analyze_envelope(
    image: UploadFile = File(..., description="약 봉투 사진 (저장하지 않음)"),
    ocr: OCRProvider = Depends(envelope_ocr_dep),
    repo: OcrJobsRepository = Depends(ocr_jobs_repo_dep),
    # 읽은 이름 확인·비슷한 이름 제안용 약 데이터 (MOCK_DRUG_DB=false면 DB)
    catalog: DrugsRepository = Depends(drugs_repo_dep),
    # 약 데이터에 없는 이름을 공공 API에서 찾아 넣는 함수 (mock이거나 API 설정이 없으면 None)
    lookup: Callable[[list[str]], None] | None = Depends(envelope_lookup_dep),
) -> OcrEnvelopeResponse:
    data = check_image(image, image.file.read(MAX_IMAGE_BYTES + 1))
    return service.analyze_envelope(ocr, repo, catalog, data, lookup)


@router.post(
    "/envelope/stream",
    response_class=StreamingResponse,
    responses={200: {"description": "OcrEnvelopeEvent를 한 줄에 하나씩 (NDJSON)", "content": {"application/x-ndjson": {}}}},
)
def analyze_envelope_stream(
    request: Request,
    image: UploadFile = File(..., description="약 봉투 사진 (저장하지 않음)"),
    ocr: OCRProvider = Depends(envelope_ocr_dep),
    repo: OcrJobsRepository = Depends(ocr_jobs_repo_dep),
    catalog: DrugsRepository = Depends(drugs_repo_dep),
    lookup: Callable[[list[str]], None] | None = Depends(envelope_lookup_dep),
) -> StreamingResponse:
    """위와 같은 분석을 하면서 단계와 읽은 줄 수를 한 줄씩 보낸다 (사용자 결정: 진행 상황 표시). 마지막 줄은 done 또는 error.

    사진 검사 오류는 보내기 전이라 일반 오류 응답으로 돌려준다. 읽은 글자 내용은 결과(done)에만 들어 있다.
    """
    data = check_image(image, image.file.read(MAX_IMAGE_BYTES + 1))
    request_id = get_request_id(request)
    events: queue.Queue[OcrEnvelopeEvent | None] = queue.Queue()

    def progress(kind: str, count: int | None) -> None:
        if kind == "lines":
            events.put(OcrEnvelopeEvent(type="lines", count=count))
        else:
            events.put(OcrEnvelopeEvent(type="step", step=kind))

    def work() -> None:
        # 분석은 진행 상황을 함수로 알리므로 따로 돌리고, 알린 것을 차례로 보낸다
        try:
            result = service.analyze_envelope(ocr, repo, catalog, data, lookup, progress)
            events.put(OcrEnvelopeEvent(type="done", result=result))
        except AppError as exc:
            error = ErrorResponse(code=exc.code, message=exc.message, status=exc.status, request_id=request_id, details=exc.details)
            events.put(OcrEnvelopeEvent(type="error", error=error))
        except Exception:
            logger.exception("약 봉투 분석 중 오류 (request_id=%s)", request_id)
            error = ErrorResponse(code="INTERNAL_ERROR", message="서버 내부 오류가 발생했습니다.", status=500, request_id=request_id)
            events.put(OcrEnvelopeEvent(type="error", error=error))
        finally:
            events.put(None)

    def lines() -> Iterator[str]:
        worker = threading.Thread(target=work, daemon=True)
        worker.start()
        try:
            while (event := events.get()) is not None:
                yield event.model_dump_json(exclude_none=True) + "\n"
        finally:
            # 화면이 연결을 끊어도 분석이 끝날 때까지 기다린다 — 그래야 DB 세션(의존성)이 쓰는 도중에 닫히지 않는다
            worker.join()

    # 프록시가 모아서 한꺼번에 보내지 않게
    headers = {"Cache-Control": "no-cache", "X-Accel-Buffering": "no"}
    return StreamingResponse(lines(), media_type="application/x-ndjson", headers=headers)


# async가 아닌 def: 공공 API 조회가 최대 10초 걸려서 다른 요청을 막지 않게 스레드에서 돈다
@router.post("/envelope/check-name", response_model=EnvelopeNameCheckResponse)
def check_edited_name(
    body: EnvelopeNameCheckRequest,
    catalog: DrugsRepository = Depends(drugs_repo_dep),
    lookup: Callable[[list[str]], None] | None = Depends(envelope_lookup_dep),
) -> EnvelopeNameCheckResponse:
    """분석 결과에서 직접 고친 약 이름을 사진 분석과 같은 기준으로 다시 찾는다 (사용자 결정)."""
    return service.check_edited_name(catalog, body.name, lookup)

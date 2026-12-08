"""F05 약 봉투 사진 분석 (OCR → 약 이름 추출)."""

from fastapi import APIRouter, Depends, File, UploadFile

from app.dependencies import ocr_dep, ocr_jobs_repo_dep, public_data_dep
from app.core.exceptions import AppError
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.base import PublicDataClient
from app.repositories.ocr_jobs import OcrJobsRepository
from app.schemas.ocr import OcrEnvelopeResponse
from app.services import ocr as service

router = APIRouter(prefix="/api/v1/ocr", tags=["F05 약 봉투 분석"])

MAX_IMAGE_BYTES = 10 * 1024 * 1024  # 10MB


@router.post("/envelope", response_model=OcrEnvelopeResponse)
async def analyze_envelope(
    image: UploadFile = File(..., description="약 봉투 사진 (저장하지 않음)"),
    ocr: OCRProvider = Depends(ocr_dep),
    client: PublicDataClient = Depends(public_data_dep),
    repo: OcrJobsRepository = Depends(ocr_jobs_repo_dep),
) -> OcrEnvelopeResponse:
    if not (image.content_type or "").startswith("image/"):
        raise AppError("INVALID_FILE", "이미지 파일만 올릴 수 있습니다.", 400, {"content_type": image.content_type})
    data = await image.read(MAX_IMAGE_BYTES + 1)
    if len(data) > MAX_IMAGE_BYTES:
        raise AppError("PAYLOAD_TOO_LARGE", "이미지는 10MB 이하만 올릴 수 있습니다.", 413)
    return service.analyze_envelope(ocr, client, repo, data)

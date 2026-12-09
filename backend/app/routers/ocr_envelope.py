"""F05 약 봉투 사진 분석 (OCR → 약 이름 추출)."""

from fastapi import APIRouter, Depends, File, UploadFile

from app.dependencies import ocr_dep, ocr_jobs_repo_dep, public_data_dep
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.base import PublicDataClient
from app.repositories.ocr_jobs import OcrJobsRepository
from app.routers._image import MAX_IMAGE_BYTES, check_image
from app.schemas.ocr import OcrEnvelopeResponse
from app.services import ocr as service

router = APIRouter(prefix="/api/v1/ocr", tags=["F05 약 봉투 분석"])


@router.post("/envelope", response_model=OcrEnvelopeResponse)
async def analyze_envelope(
    image: UploadFile = File(..., description="약 봉투 사진 (저장하지 않음)"),
    ocr: OCRProvider = Depends(ocr_dep),
    client: PublicDataClient = Depends(public_data_dep),
    repo: OcrJobsRepository = Depends(ocr_jobs_repo_dep),
) -> OcrEnvelopeResponse:
    data = check_image(image, await image.read(MAX_IMAGE_BYTES + 1))
    return service.analyze_envelope(ocr, client, repo, data)

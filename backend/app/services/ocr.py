"""F05 약 봉투 사진 분석: OCR로 글자를 읽고 알려진 약 이름과 맞춰 본다."""

import uuid

from app.providers.ocr.base import OCRProvider
from app.providers.public_data.base import PublicDataClient
from app.repositories.ocr_jobs import OcrJobRecord, OcrJobsRepository
from app.schemas.ocr import OcrEnvelopeResponse


def extract_drug_names(lines: list[str], known_names: list[str]) -> list[str]:
    """OCR 줄 중에 알려진 약 이름이 들어 있는 것만 고른다 (중복 제거, 순서 유지)."""
    found: list[str] = []
    for line in lines:
        for name in known_names:
            if name in line and name not in found:
                found.append(name)
    return found


def analyze_envelope(
    ocr: OCRProvider, client: PublicDataClient, repo: OcrJobsRepository, image: bytes
) -> OcrEnvelopeResponse:
    # 원본 이미지는 저장하지 않고, 분석 결과(약 이름)만 기록한다
    lines = ocr.extract_lines(image)
    known = [d.product_name for d in client.search_drugs("human", "")]
    names = extract_drug_names(lines, known)
    job = OcrJobRecord(job_id=uuid.uuid4().hex, status="done", extracted_names=tuple(names))
    repo.save(job)
    return OcrEnvelopeResponse(job_id=job.job_id, status=job.status, extracted_names=names)

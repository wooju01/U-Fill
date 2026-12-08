"""F05 약 봉투 사진 분석 모델."""

from typing import Literal

from app.schemas.common import ApiResponse


class OcrEnvelopeResponse(ApiResponse):
    job_id: str
    status: Literal["done", "failed"]
    # 원본 사진은 저장하지 않고, 추출한 약 이름만 돌려준다
    extracted_names: list[str]

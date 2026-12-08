"""F12 복용 상태 요약 모델."""

from pydantic import BaseModel, Field

from app.schemas.common import ApiResponse


class SummaryResponse(ApiResponse):
    profile_id: str
    med_count: int
    lines: list[str] = Field(min_length=1, max_length=3)

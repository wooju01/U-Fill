"""일자별 메모 API 형태. 날짜 카드 맨 위에 붙는 메모 1건이 한 행이다."""

from datetime import datetime

from pydantic import BaseModel, Field

from app.schemas.common import ApiResponse


class DateMemo(BaseModel):
    id: int = 0
    profile_id: str = ""
    memo_date: str = Field(default="", max_length=8)
    text: str = Field(default="", max_length=500)
    created_at: datetime | None = None


class DateMemoListResponse(ApiResponse):
    profile_id: str
    items: list[DateMemo]


class DateMemoUpsertRequest(BaseModel):
    text: str = Field(default="", max_length=500)


class DateMemoResponse(ApiResponse):
    # 빈 글로 지우면 None이다
    item: DateMemo | None = None

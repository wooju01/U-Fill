"""F01 개인 복약 목록 모델."""

from datetime import datetime
from typing import Literal

from pydantic import BaseModel, Field

from app.schemas.common import ApiResponse

TimeSlot = Literal["아침", "점심", "저녁", "자기전"]


class MyMedCreate(BaseModel):
    drug_id: int
    time_slots: list[TimeSlot] = Field(min_length=1)
    memo: str | None = Field(default=None, max_length=200)


class MyMed(BaseModel):
    id: int
    profile_id: str
    drug_id: int
    drug_name: str
    time_slots: list[TimeSlot]
    memo: str | None = None
    created_at: datetime


class MyMedListResponse(ApiResponse):
    profile_id: str
    items: list[MyMed]


class MyMedResponse(ApiResponse):
    item: MyMed

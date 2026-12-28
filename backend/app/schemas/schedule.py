"""F11 하루 복용 일정 모델. 사용자가 입력한 처방을 시간대별로 정리만 한다."""

from pydantic import BaseModel, Field

from app.schemas.common import ApiResponse
from app.schemas.medications import TimeSlot


class ScheduleItemInput(BaseModel):
    drug_name: str = Field(min_length=1, max_length=200)
    time_slots: list[TimeSlot] = Field(min_length=1)
    dose: str | None = Field(default=None, max_length=50)


class ScheduleRequest(BaseModel):
    items: list[ScheduleItemInput] = Field(min_length=1, max_length=30)


class ScheduleEntry(BaseModel):
    drug_name: str
    dose: str | None = None


class ScheduleSlot(BaseModel):
    time_slot: TimeSlot
    entries: list[ScheduleEntry]


class ScheduleResponse(ApiResponse):
    slots: list[ScheduleSlot]

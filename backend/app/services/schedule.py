"""F11 하루 복용 일정. 사용자가 입력한 처방을 시간대별로 정리만 한다 (판단·추천 없음)."""

from typing import get_args

from app.schemas.medications import TimeSlot
from app.schemas.schedule import ScheduleEntry, ScheduleItemInput, ScheduleResponse, ScheduleSlot

SLOT_ORDER: tuple[TimeSlot, ...] = get_args(TimeSlot)


def build_schedule(items: list[ScheduleItemInput]) -> ScheduleResponse:
    slots = [
        ScheduleSlot(
            time_slot=slot,
            entries=[ScheduleEntry(drug_name=i.drug_name, dose=i.dose) for i in items if slot in i.time_slots],
        )
        for slot in SLOT_ORDER
    ]
    return ScheduleResponse(slots=slots)

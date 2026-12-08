"""F11 하루 복용 일정 정리."""

from fastapi import APIRouter

from app.schemas.schedule import ScheduleRequest, ScheduleResponse
from app.services import schedule as service

router = APIRouter(prefix="/api/v1/schedule", tags=["F11 하루 일정"])


@router.post("", response_model=ScheduleResponse)
def schedule(body: ScheduleRequest) -> ScheduleResponse:
    return service.build_schedule(body.items)

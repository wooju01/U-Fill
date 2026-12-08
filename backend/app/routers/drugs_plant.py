"""(확장) 식물용 약 정보. 자리만 만들고 비활성화한다 (ENABLE_PLANT)."""

from fastapi import APIRouter, Depends

from app.core.config import Settings, get_settings
from app.core.exceptions import AppError, NotImplementedYetError

router = APIRouter(prefix="/api/v1/drugs/plant", tags=["(확장) 식물용 약"])


@router.get("")
def search(settings: Settings = Depends(get_settings)) -> None:
    if not settings.enable_plant:
        raise AppError("FEATURE_DISABLED", "식물용 약 정보는 아직 제공하지 않습니다.", 501)
    raise NotImplementedYetError("식물용 약 정보는 아직 구현되지 않았습니다.")

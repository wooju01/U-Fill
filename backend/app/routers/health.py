from fastapi import APIRouter, Depends

from app.dependencies import db_status_dep
from app.core.config import Settings, get_settings
from app.schemas.health import HealthResponse

router = APIRouter(tags=["health"])


@router.get("/health", response_model=HealthResponse)
def health(db_ok: bool = Depends(db_status_dep), settings: Settings = Depends(get_settings)) -> HealthResponse:
    """API 상태와 DB 연결 상태. DB가 꺼져 있으면 db="down"."""
    return HealthResponse(db="up" if db_ok else "down", mock_parts=settings.mock_parts())

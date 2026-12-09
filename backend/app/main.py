"""U-Fill API 진입점."""

import uuid

from fastapi import Depends, FastAPI, Request

from app.dependencies import current_user_dep
from app.routers import (
    auth,
    chat,
    drugs_animal,
    drugs_human,
    drugs_plant,
    foods,
    health,
    interactions,
    medications,
    ocr_envelope,
    schedule,
    search,
    summary,
    supplements,
)
from app.core.config import get_settings
from app.core.errors import register_error_handlers
from app.core.logging import setup_logging
from app.schemas.common import DISCLAIMER

ROUTERS = [
    health.router,
    auth.router,  # 로그인
    medications.router,  # F01
    drugs_human.router,  # F02
    drugs_animal.router,  # F03
    supplements.router,  # F04
    ocr_envelope.router,  # F05
    search.router,  # F06
    chat.router,  # F07
    interactions.router,  # F08, F09
    foods.router,  # F10
    schedule.router,  # F11
    summary.router,  # F12
    drugs_plant.router,  # 확장 (비활성)
]


def create_app() -> FastAPI:
    settings = get_settings()
    setup_logging(settings.log_level)

    app = FastAPI(title="U-Fill API", version="0.1.0", description=DISCLAIMER)

    @app.middleware("http")
    async def add_request_id(request: Request, call_next):
        """요청마다 request_id를 붙이고 응답 헤더로 돌려준다 (오류 응답에도 포함)."""
        request_id = request.headers.get("X-Request-ID") or uuid.uuid4().hex
        request.state.request_id = request_id
        response = await call_next(request)
        response.headers["X-Request-ID"] = request_id
        return response

    register_error_handlers(app)
    for router in ROUTERS:
        # health·로그인은 공개, 나머지 전 API는 로그인 필수
        if router in (health.router, auth.router):
            app.include_router(router)
        else:
            app.include_router(router, dependencies=[Depends(current_user_dep)])
    return app


app = create_app()

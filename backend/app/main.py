"""U-Fill API 진입점."""

import asyncio
import logging
import uuid
from contextlib import asynccontextmanager

from fastapi import Depends, FastAPI, Request

from app.dependencies import current_user_dep, fail_interrupted_answers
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
from app.core import llm_server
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

    @asynccontextmanager
    async def lifespan(_: FastAPI):
        # AI를 실제로 쓰면(MOCK_LLM=false) 꺼져 있는 llama 서버를 띄운다 (백엔드가 꺼져도 llama 서버는 그대로 둠)
        await asyncio.to_thread(llm_server.autostart, settings)
        # 서버가 다시 켜지면 만들던 채팅 답은 이어 갈 수 없다 → error로 바꿔 '만드는 중'으로 남지 않게
        failed = fail_interrupted_answers(settings)
        if failed:
            logging.getLogger(__name__).info("중단된 채팅 답변 %d개를 오류로 표시", failed)
        yield

    app = FastAPI(title="U-Fill API", version="0.1.0", description=DISCLAIMER, lifespan=lifespan)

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
    # WebSocket 채팅은 헤더를 붙일 수 없어 첫 메시지의 토큰으로 직접 로그인을 확인한다 (routers/chat.py)
    app.include_router(chat.ws_router)
    return app


app = create_app()

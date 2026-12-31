"""U-Fill API 진입점."""

import asyncio
import logging
import uuid
from contextlib import asynccontextmanager

from fastapi import Depends, FastAPI, Request
from pillow_heif import register_heif_opener

# 아이폰 기본 사진(HEIC)도 Pillow로 열리게 한다 — 알약 사진·약 봉투·채팅 사진이 모두 Pillow로 연다.
# 화면은 HEIC를 고르면 브라우저에서 JPG로 바꿔 보내므로(utils/image.toJpegIfHeic), 이것은 API로 바로 올린 HEIC용
register_heif_opener()

from app.dependencies import current_user_dep, fail_interrupted_answers
from app.routers import (
    auth,
    chat,
    consents,
    drugs_animal,
    drugs_human,
    drugs_plant,
    foods,
    health,
    hospitals,
    interactions,
    medications,
    ocr_envelope,
    pill_photo,
    pharmacies,
    schedule,
    search,
    summary,
    supplements,
)
from app.core import llm_server
from app.core.config import Settings, get_settings
from app.core.errors import register_error_handlers
from app.core.logging import setup_logging
from app.middleware.photo_gate import PhotoGateMiddleware
from app.schemas.common import DISCLAIMER

ROUTERS = [
    health.router,
    auth.router,  # 로그인
    medications.router,  # F01
    consents.router,  # 민감정보 동의 (F01 가져오기·F05 약 봉투)
    drugs_human.router,  # F02
    drugs_animal.router,  # F03
    supplements.router,  # F04
    ocr_envelope.router,  # F05
    pill_photo.router,  # 알약 사진으로 약 찾기
    search.router,  # F06
    chat.router,  # F07
    interactions.router,  # F08, F09
    foods.router,  # F10
    schedule.router,  # F11
    summary.router,  # F12
    pharmacies.router,  # F13
    hospitals.router,  # F13
    drugs_plant.router,  # 확장 (비활성)
]


def startup_warnings(settings: Settings) -> list[str]:
    """시작 때 알려 줄 것 (없으면 빈 목록). 없으면 기능이 조용히 줄어드는 외부 키만 경고한다."""
    warnings = []
    if not settings.is_mock("web"):
        if not settings.data_go_kr_api_key:
            warnings.append(
                "DATA_GO_KR_API_KEY이 비어 있어 약 설명서 실시간 조회(e약은요·허가정보)를 건너뛰고 로컬 DB로만 답합니다"
            )
        if settings.web_search_provider == "naver":
            if not settings.naver_api_key_id or not settings.naver_api_key:
                warnings.append("NAVER_API_KEY_ID/NAVER_API_KEY가 비어 있어 네이버 백과사전 검색이 동작하지 않습니다")
        elif settings.web_search_provider == "searxng":
            if not settings.searxng_url:
                warnings.append("SEARXNG_URL이 비어 있어 웹 검색(SearXNG)이 동작하지 않습니다")
        elif not settings.wiki_user_agent:
            warnings.append("WIKI_USER_AGENT이 비어 있어 위키백과 검색을 하지 않습니다")
    if not settings.is_mock("drug_db"):
        if not settings.dur_api_url or not settings.dur_api_key:
            warnings.append("DUR_API_URL/DUR_API_KEY가 비어 있어 DUR(병용금기·효능군) 실시간 조회를 건너뜁니다")
        if not settings.animal_api_url or not settings.animal_api_path or not settings.animal_api_key:
            warnings.append("ANIMAL_API_URL/ANIMAL_API_PATH/ANIMAL_API_KEY가 비어 있어 동물의약품 실시간 조회를 건너뜁니다")
    return warnings


def create_app() -> FastAPI:
    settings = get_settings()
    setup_logging(settings.log_level)

    for warning in startup_warnings(settings):
        logging.getLogger(__name__).warning(warning)

    @asynccontextmanager
    async def lifespan(_: FastAPI):
        # AI를 실제로 쓰면(MOCK_LLM=false) 꺼져 있는 llama 서버를 띄우고 모델까지 다 올린 뒤 뜬다
        # (백엔드가 꺼져도 llama 서버는 그대로 둠)
        await asyncio.to_thread(llm_server.autostart, settings, True)
        # 서버가 다시 켜지면 만들던 채팅 답은 이어 갈 수 없다 → error로 바꿔 '만드는 중'으로 남지 않게
        failed = fail_interrupted_answers(settings)
        if failed:
            logging.getLogger(__name__).info("중단된 채팅 답변 %d개를 오류로 표시", failed)
        # 켜져 있는 동안 llama 서버가 꺼지면 다시 켠다
        stop_watching = llm_server.watch(settings)
        yield
        stop_watching.set()

    app = FastAPI(title="U-Fill API", version="0.1.0", description=DISCLAIMER, lifespan=lifespan)

    # 사진 동시 상한. request_id보다 먼저 넣어 안에서 돌게 한다 (거절 응답에도 ID가 붙게).
    app.add_middleware(PhotoGateMiddleware)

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

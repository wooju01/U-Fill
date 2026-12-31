"""사진 입구 5곳을 동시 상한 문으로 보내는 순수 ASGI 미들웨어.

라우터 안이 아니라 여기서 잡아야 한다: 의존성(DB 세션)이 돌기 전에 줄을 세워야
풀이 안 막힌다 (세션은 요청 끝까지 커넥션을 쥐고 있어서, 안에서 줄 세우면
기다리는 요청이 풀을 다 먹고 500이 난다. 실측).
"""

import uuid

from fastapi.encoders import jsonable_encoder
from starlette.responses import JSONResponse
from starlette.types import ASGIApp, Message, Receive, Scope, Send

from app.core.exceptions import AppError
from app.core.photo_gate import get_photo_gate
from app.schemas.common import ErrorResponse

# (메서드, 경로). 사진 파이프라인 입구 5곳.
PHOTO_PATHS = frozenset(
    {
        ("POST", "/api/v1/chat/photo"),
        ("POST", "/api/v1/ocr/envelope"),
        ("POST", "/api/v1/ocr/envelope/stream"),
        ("POST", "/api/v1/pills/look"),
        ("POST", "/api/v1/pills/imprint"),
    }
)


class PhotoGateMiddleware:
    """사진 요청을 문에 통과시킨다. 응답이 끝나면 상태로 표본을 남긴다."""

    def __init__(self, app: ASGIApp) -> None:
        self.app = app

    async def __call__(self, scope: Scope, receive: Receive, send: Send) -> None:
        if scope["type"] != "http" or (scope["method"], scope["path"]) not in PHOTO_PATHS:
            await self.app(scope, receive, send)
            return
        try:
            permit = await get_photo_gate().enter()
        except AppError as exc:
            await self._reject(scope, receive, send, exc)
            return
        status = 500

        async def send_wrapper(message: Message) -> None:
            nonlocal status
            if message["type"] == "http.response.start":
                status = message["status"]
            await send(message)
            # 몸통 끝(스트림은 마지막 조각)에 표본을 남긴다.
            if message["type"] == "http.response.body" and not message.get("more_body", False):
                await permit.complete(status)

        try:
            await self.app(scope, receive, send_wrapper)
        finally:
            # 응답을 못 끝냈으면(예외·연결 끊김) 오류로 친다. 끝냈으면 아무 일도 안 한다.
            await permit.abort()

    async def _reject(self, scope: Scope, receive: Receive, send: Send, exc: AppError) -> None:
        """429를 표준 오류 모양으로 돌려보낸다 (`errors.py`와 같은 본문)."""
        state = scope.get("state")
        request_id = getattr(state, "request_id", None) or uuid.uuid4().hex
        body = ErrorResponse(
            code=exc.code, message=exc.message, status=exc.status,
            request_id=request_id, details=exc.details,
        )
        response = JSONResponse(status_code=exc.status, content=jsonable_encoder(body))
        await response(scope, receive, send)

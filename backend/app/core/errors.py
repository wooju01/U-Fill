"""표준 오류 응답 형식 {code, message, status, request_id, details}과 예외 핸들러."""

import logging
import uuid
from typing import Any

from fastapi import FastAPI, Request
from fastapi.encoders import jsonable_encoder
from fastapi.exceptions import RequestValidationError
from fastapi.responses import JSONResponse
from starlette.exceptions import HTTPException as StarletteHTTPException

from app.core.exceptions import AppError
from app.schemas.common import ErrorResponse

logger = logging.getLogger(__name__)

# HTTP 상태 코드 → 표준 오류 코드
_HTTP_CODE_MAP = {
    400: "BAD_REQUEST",
    401: "UNAUTHORIZED",
    403: "FORBIDDEN",
    404: "NOT_FOUND",
    405: "METHOD_NOT_ALLOWED",
    413: "PAYLOAD_TOO_LARGE",
}


def get_request_id(request: Request) -> str:
    """미들웨어가 넣어둔 요청 ID. 없으면 새로 만든다."""
    return getattr(request.state, "request_id", None) or uuid.uuid4().hex


def _error_response(request: Request, code: str, message: str, status: int, details: Any = None) -> JSONResponse:
    body = ErrorResponse(
        code=code,
        message=message,
        status=status,
        request_id=get_request_id(request),
        details=details,
    )
    return JSONResponse(status_code=status, content=jsonable_encoder(body))


def register_error_handlers(app: FastAPI) -> None:
    """모든 오류를 표준 형식으로 바꾸는 핸들러를 등록한다."""

    @app.exception_handler(AppError)
    async def _app_error(request: Request, exc: AppError) -> JSONResponse:
        return _error_response(request, exc.code, exc.message, exc.status, exc.details)

    @app.exception_handler(StarletteHTTPException)
    async def _http_error(request: Request, exc: StarletteHTTPException) -> JSONResponse:
        code = _HTTP_CODE_MAP.get(exc.status_code, "HTTP_ERROR")
        return _error_response(request, code, str(exc.detail), exc.status_code)

    @app.exception_handler(RequestValidationError)
    async def _validation_error(request: Request, exc: RequestValidationError) -> JSONResponse:
        # field_validator가 던진 ValueError 같은 예외 객체가 details에 섞이면 JSON으로 못 바꾸므로 문자열로 바꾼다
        details = jsonable_encoder(exc.errors(), custom_encoder={Exception: str})
        return _error_response(request, "VALIDATION_ERROR", "요청 값이 올바르지 않습니다.", 422, details)

    @app.exception_handler(Exception)
    async def _unexpected_error(request: Request, exc: Exception) -> JSONResponse:
        logger.exception("처리되지 않은 오류 (request_id=%s)", get_request_id(request))
        return _error_response(request, "INTERNAL_ERROR", "서버 내부 오류가 발생했습니다.", 500)

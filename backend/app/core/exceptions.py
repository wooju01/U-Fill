"""서비스·규칙·프로바이더에서 쓰는 표준 예외. FastAPI에 의존하지 않는다."""

from typing import Any


class AppError(Exception):
    """표준 오류. core/errors.py의 핸들러가 {code, message, status, request_id, details}로 변환한다."""

    def __init__(self, code: str, message: str, status: int = 400, details: Any = None) -> None:
        super().__init__(message)
        self.code = code
        self.message = message
        self.status = status
        self.details = details


class NotFoundError(AppError):
    def __init__(self, message: str, details: Any = None) -> None:
        super().__init__("NOT_FOUND", message, 404, details)


class NotImplementedYetError(AppError):
    """아직 실제 연동이 없는 기능 (USE_MOCK=false 등)."""

    def __init__(self, message: str) -> None:
        super().__init__("NOT_IMPLEMENTED", message, 501)

"""서비스·규칙·프로바이더에서 쓰는 표준 예외. FastAPI에 의존하지 않는다."""

import logging
from collections.abc import Iterator
from contextlib import contextmanager
from typing import Any

logger = logging.getLogger(__name__)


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
    """아직 실제 연동이 없는 기능 (설정이 빠짐 등)."""

    def __init__(self, message: str) -> None:
        super().__init__("NOT_IMPLEMENTED", message, 501)


# 메시지 끝 괄호에 붙이는 순서: 어느 단계 · 어느 모델 · 무슨 상황
_CONTEXT_KEYS = ("stage", "model", "note")


def add_context(exc: AppError, **context: str) -> AppError:
    """오류가 난 곳(stage 단계·model 모델·note 상황)을 details와 메시지 끝 괄호에 붙인다.

    예: 'AI가 질문과 찾은 자료를 읽는 데 30초가 넘게 걸려 멈췄어요. (2단계 계획 · medgemma · 30초 동안 첫 글자 없음)'
    이미 있는 값은 바꾸지 않는다(안쪽에서 붙인 단계가 더 정확하다). 빈 값은 넣지 않는다.
    """
    if not isinstance(exc.details, dict):
        exc.details = {} if exc.details is None else {"detail": exc.details}
    for key, value in context.items():
        if value and key not in exc.details:
            exc.details[key] = value
    base = getattr(exc, "base_message", exc.message)
    exc.base_message = base
    parts = [str(exc.details[k]) for k in _CONTEXT_KEYS if exc.details.get(k)]
    exc.message = f"{base} ({' · '.join(parts)})" if parts else base
    exc.args = (exc.message,)
    return exc


@contextmanager
def error_stage(stage: str) -> Iterator[None]:
    """이 안에서 난 표준 오류에 단계 이름을 붙이고 로그에 남긴다 (AI·임베딩 호출을 감싼다).

    스레드마다 따로 동작한다(contextvars를 쓰지 않음 — 채팅은 스레드 여러 개에서 돈다).
    """
    try:
        yield
    except AppError as exc:
        if not (isinstance(exc.details, dict) and "stage" in exc.details):
            add_context(exc, stage=stage)
            logger.warning("%s 실패 %s: %s details=%s", stage, exc.code, exc.message, _loggable(exc.details))
        raise


def _loggable(details: Any) -> Any:
    """로그에는 AI 서버 응답 본문(body)을 빼고 남긴다 (질문 글이 섞일 수 있음)."""
    if isinstance(details, dict):
        return {k: v for k, v in details.items() if k != "body"}
    return details

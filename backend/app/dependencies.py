"""FastAPI 의존성: 설정(USE_MOCK)에 맞는 프로바이더와 저장소를 골라 라우터에 넘긴다."""

from collections.abc import Iterator
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone

from fastapi import Depends
from sqlalchemy.orm import Session

from app.core.config import Settings, get_settings
from app.core.exceptions import AppError
from app.core.security import create_access_token, decode_access_token
from app.db.database import check_db_connection, get_sessionmaker
from fastapi import Depends, Response
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer

from app.providers import factory
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import LLMProvider
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.base import PublicDataClient
from app.providers.public_data.mock import MOCK_DRUGS
from app.rag.retriever import MockRetriever, PgVectorRetriever, Retriever
from app.repositories.medications import InMemoryMedicationsRepository, MedicationsRepository, SqlMedicationsRepository
from app.repositories.ocr_jobs import InMemoryOcrJobsRepository, OcrJobsRepository, SqlOcrJobsRepository
from app.repositories.sessions import InMemorySessionsRepository, SessionsRepository, SqlSessionsRepository
from app.repositories.users import InMemoryUsersRepository, SqlUsersRepository, UsersRepository
from app.schemas.auth import UserPublic

# mock 저장소 (서버 재시작 시 초기화)
_medications_memory = InMemoryMedicationsRepository()
_ocr_jobs_memory = InMemoryOcrJobsRepository()
_users_memory = InMemoryUsersRepository()
_sessions_memory = InMemorySessionsRepository()

# Authorization: Bearer <토큰> 헤더를 읽는다 (없어도 오류를 내지 않고 None 반환)
_bearer_scheme = HTTPBearer(auto_error=False)


# ---------- 외부 연동 ----------

def llm_dep(settings: Settings = Depends(get_settings)) -> LLMProvider:
    return factory.make_llm(settings)


def embedding_dep(settings: Settings = Depends(get_settings)) -> EmbeddingProvider:
    return factory.make_embedding(settings)


def ocr_dep(settings: Settings = Depends(get_settings)) -> OCRProvider:
    return factory.make_ocr(settings)


def public_data_dep(settings: Settings = Depends(get_settings)) -> PublicDataClient:
    return factory.make_public_data(settings)


def retriever_dep(settings: Settings = Depends(get_settings)) -> Retriever:
    return MockRetriever(MOCK_DRUGS) if settings.use_mock else PgVectorRetriever()


# ---------- DB · 저장소 ----------

def db_session_dep() -> Iterator[Session]:
    """요청마다 DB 세션 하나. mock 모드에서는 쓰지 않는다."""
    session = get_sessionmaker()()
    try:
        yield session
    finally:
        session.close()


def medications_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[MedicationsRepository]:
    if settings.use_mock_db:
        yield _medications_memory
    else:
        yield from (SqlMedicationsRepository(s) for s in db_session_dep())


def ocr_jobs_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[OcrJobsRepository]:
    if settings.use_mock_db:
        yield _ocr_jobs_memory
    else:
        yield from (SqlOcrJobsRepository(s) for s in db_session_dep())


def users_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[UsersRepository]:
    if settings.use_mock_db:
        yield _users_memory
    else:
        yield from (SqlUsersRepository(s) for s in db_session_dep())


def sessions_repo_dep(settings: Settings = Depends(get_settings)) -> Iterator[SessionsRepository]:
    if settings.use_mock_db:
        yield _sessions_memory
    else:
        yield from (SqlSessionsRepository(s) for s in db_session_dep())


# 갱신된 토큰을 담는 응답 헤더. 프론트는 이 헤더가 있으면 저장된 토큰을 바꾼다.
REFRESHED_TOKEN_HEADER = "X-Access-Token"


@dataclass(frozen=True)
class AuthContext:
    """검증된 요청의 사용자 + 세션 id. 로그아웃은 sid를 폐기한다."""

    user: UserPublic
    sid: str


def auth_context_dep(
    response: Response,
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer_scheme),
    repo: UsersRepository = Depends(users_repo_dep),
    sessions: SessionsRepository = Depends(sessions_repo_dep),
    settings: Settings = Depends(get_settings),
) -> AuthContext:
    """Bearer 토큰을 검증하고 현재 로그인 사용자·세션을 돌려준다. 없거나 유효하지 않으면 401 오류."""
    if credentials is None:
        raise AppError("UNAUTHORIZED", "로그인이 필요합니다.", 401)
    claims = decode_access_token(credentials.credentials, settings.jwt_secret_key)
    try:
        user = repo.get_by_id(int(claims.subject)) if claims is not None else None
    except (TypeError, ValueError):
        user = None
    if user is None:
        raise AppError("INVALID_TOKEN", "유효하지 않은 토큰입니다.", 401)
    # 절대 수명: 갱신과 무관하게 최초 로그인부터 일정 시간이 지나면 재로그인 필요
    if datetime.now(timezone.utc) - claims.login_at > timedelta(hours=settings.jwt_absolute_lifetime_hours):
        raise AppError("SESSION_EXPIRED", "로그인 유효기간이 지났습니다. 다시 로그인하세요.", 401)
    if sessions.is_revoked(claims.sid):
        raise AppError("REVOKED_TOKEN", "로그아웃된 토큰입니다. 다시 로그인하세요.", 401)
    # 접속할 때마다 같은 세션(sid·최초 로그인 시각)으로 만료시간만 연장한다 (슬라이딩 세션)
    response.headers[REFRESHED_TOKEN_HEADER] = create_access_token(
        subject=str(user.id),
        sid=claims.sid,
        secret_key=settings.jwt_secret_key,
        expires_minutes=settings.jwt_expire_minutes,
        login_at=claims.login_at,
    )
    return AuthContext(
        user=UserPublic(id=user.id, login_id=user.login_id, nickname=user.nickname, created_at=user.created_at),
        sid=claims.sid,
    )


def current_user_dep(ctx: AuthContext = Depends(auth_context_dep)) -> UserPublic:
    """기존 라우터 호환용. 검증된 현재 로그인 사용자만 돌려준다."""
    return ctx.user


def db_status_dep() -> bool:
    """테스트에서 덮어쓸 수 있도록 의존성으로 분리."""
    return check_db_connection()

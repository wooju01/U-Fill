"""DB 엔진·세션. 엔진은 처음 쓸 때 만든다 (DB 없이도 앱과 테스트가 뜨도록)."""

from collections.abc import Iterator
from functools import lru_cache

from sqlalchemy import Engine, create_engine, text
from sqlalchemy.orm import Session, sessionmaker

from app.core.config import get_settings


@lru_cache
def get_engine() -> Engine:
    settings = get_settings()
    return create_engine(
        settings.database_url,
        pool_pre_ping=True,
        connect_args={"connect_timeout": 3},  # DB가 꺼져 있을 때 /health가 오래 기다리지 않게
    )


@lru_cache
def get_sessionmaker() -> sessionmaker[Session]:
    return sessionmaker(bind=get_engine(), autoflush=False, expire_on_commit=False)


def get_session() -> Iterator[Session]:
    """요청마다 세션 하나 (DB 저장소 구현 시 사용)."""
    session = get_sessionmaker()()
    try:
        yield session
    finally:
        session.close()


def check_db_connection() -> bool:
    """DB에 SELECT 1을 보내 연결 여부를 확인한다."""
    try:
        with get_engine().connect() as conn:
            conn.execute(text("SELECT 1"))
        return True
    except Exception:
        return False

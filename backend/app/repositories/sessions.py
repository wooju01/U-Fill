"""로그아웃된 세션(sid) 보관소: 인터페이스 + 메모리(mock) 구현 + SQL 구현."""

import time
from typing import Protocol

from sqlalchemy.exc import IntegrityError
from sqlalchemy.orm import Session

from app.db.models import RevokedSession as DbRevokedSession

# 폐기 기록 보관 기한(초). 세션 절대 수명(기본 24시간)을 넉넉히 덮는 선에서
# 기록이 무한히 쌓이는 것만 막는다. 만료된 세션의 기록은 어차피 검사에 닿지 않는다.
_RETENTION_SECONDS = 30 * 24 * 3600


class SessionsRepository(Protocol):
    """폐기된 세션 id 보관소 인터페이스."""

    def revoke(self, sid: str) -> None: ...
    def is_revoked(self, sid: str) -> bool: ...


class InMemorySessionsRepository:
    """mock 보관소. 서버를 재시작하면 초기화된다."""

    def __init__(self, revoked: set[str] | None = None) -> None:
        now = time.time()
        self._revoked: dict[str, float] = {sid: now for sid in revoked or ()}

    def _purge_expired(self, now: float) -> None:
        cutoff = now - _RETENTION_SECONDS
        for sid, at in list(self._revoked.items()):
            if at < cutoff:
                del self._revoked[sid]

    def revoke(self, sid: str) -> None:
        now = time.time()
        self._purge_expired(now)
        self._revoked[sid] = now

    def is_revoked(self, sid: str) -> bool:
        self._purge_expired(time.time())
        return sid in self._revoked


class SqlSessionsRepository:
    """revoked_sessions 테이블 저장소. 같은 sid 중복 폐기는 멱등 처리한다."""

    def __init__(self, session: Session) -> None:
        self.session = session

    def revoke(self, sid: str) -> None:
        self.session.add(DbRevokedSession(sid=sid))
        try:
            self.session.commit()
        except IntegrityError:
            # 이미 폐기된 세션: 롤백하고 성공으로 본다 (로그아웃 멱등)
            self.session.rollback()

    def is_revoked(self, sid: str) -> bool:
        return self.session.get(DbRevokedSession, sid) is not None

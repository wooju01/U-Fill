"""민감정보 동의 기록 저장소: 인터페이스 + 메모리(mock) 구현 + SQL 구현."""

from datetime import datetime, timezone
from typing import Protocol

from sqlalchemy import delete as sql_delete
from sqlalchemy import select
from sqlalchemy.orm import Session

from app.db.models import PrivacyConsent as DbPrivacyConsent
from app.schemas.consents import PrivacyConsent


class ConsentsRepository(Protocol):
    """동의 기록 저장소 인터페이스."""

    def get(self, user_id: str, consent_key: str, version: str) -> PrivacyConsent | None: ...
    def add(self, consent: PrivacyConsent) -> PrivacyConsent: ...
    def delete(self, user_id: str, consent_key: str) -> int: ...
    def delete_user(self, user_id: str) -> int: ...
    def next_id(self) -> int: ...


class InMemoryConsentsRepository:
    """mock 저장소. 서버를 재시작하면 초기화된다."""

    def __init__(self) -> None:
        self._items: list[PrivacyConsent] = []

    def get(self, user_id: str, consent_key: str, version: str) -> PrivacyConsent | None:
        return next(
            (
                c
                for c in self._items
                if c.user_id == user_id and c.consent_key == consent_key and c.version == version
            ),
            None,
        )

    def add(self, consent: PrivacyConsent) -> PrivacyConsent:
        self._items.append(consent)
        return consent

    def delete(self, user_id: str, consent_key: str) -> int:
        kept = [c for c in self._items
                if not (c.user_id == user_id and c.consent_key == consent_key)]
        removed = len(self._items) - len(kept)
        self._items[:] = kept
        return removed

    def delete_user(self, user_id: str) -> int:
        kept = [c for c in self._items if c.user_id != user_id]
        removed = len(self._items) - len(kept)
        self._items[:] = kept
        return removed

    def next_id(self) -> int:
        return max((c.id for c in self._items), default=0) + 1


class SqlConsentsRepository:
    """privacy_consents 테이블 저장소. id는 DB 자동 번호를 쓴다.

    user_id는 DB에서 숫자(users.id와 같은 형식), 서비스에서는 다른 저장소처럼 글자라 여기서 바꾼다.
    """

    def __init__(self, session: Session) -> None:
        self.session = session

    def get(self, user_id: str, consent_key: str, version: str) -> PrivacyConsent | None:
        row = self.session.scalars(
            select(DbPrivacyConsent).where(
                DbPrivacyConsent.user_id == int(user_id),
                DbPrivacyConsent.consent_key == consent_key,
                DbPrivacyConsent.version == version,
            )
        ).first()
        if row is None:
            return None
        return PrivacyConsent(
            id=row.id,
            user_id=str(row.user_id),
            consent_key=row.consent_key,
            version=row.version,
            agreed_at=row.agreed_at,
            created_at=row.created_at,
        )

    def add(self, consent: PrivacyConsent) -> PrivacyConsent:
        now = datetime.now(timezone.utc)
        row = DbPrivacyConsent(
            user_id=int(consent.user_id),
            consent_key=consent.consent_key,
            version=consent.version,
            agreed_at=now,
            created_at=now,
        )
        self.session.add(row)
        self.session.commit()
        self.session.refresh(row)
        return PrivacyConsent(
            id=row.id,
            user_id=str(row.user_id),
            consent_key=row.consent_key,
            version=row.version,
            agreed_at=row.agreed_at,
            created_at=row.created_at,
        )

    def delete(self, user_id: str, consent_key: str) -> int:
        res = self.session.execute(
            sql_delete(DbPrivacyConsent).where(
                DbPrivacyConsent.user_id == int(user_id),
                DbPrivacyConsent.consent_key == consent_key,
            )
        )
        self.session.commit()
        return res.rowcount or 0

    def delete_user(self, user_id: str) -> int:
        res = self.session.execute(
            sql_delete(DbPrivacyConsent).where(DbPrivacyConsent.user_id == int(user_id))
        )
        self.session.commit()
        return res.rowcount or 0

    def next_id(self) -> int:
        # SQL 추가는 DB 자동 번호를 쓰므로 이 값은 자리표시자다.
        return 0

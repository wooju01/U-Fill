"""사용자 저장소: 인터페이스 + 메모리(mock) 구현 + SQL 구현."""

from typing import Protocol

from sqlalchemy import func, select
from sqlalchemy.orm import Session

from app.db.models import User as DbUser
from app.schemas.auth import User


class UsersRepository(Protocol):
    """사용자 저장소 인터페이스."""

    def get_by_id(self, user_id: int) -> User | None: ...
    def get_by_login_id(self, login_id: str) -> User | None: ...
    def add(self, user: User) -> User: ...
    def delete(self, user_id: int) -> bool: ...
    def next_id(self) -> int: ...


class InMemoryUsersRepository:
    """mock 저장소. 서버를 재시작하면 초기화된다."""

    def __init__(self, seed: list[User] | None = None) -> None:
        self._items: list[User] = list(seed or [])

    def get_by_id(self, user_id: int) -> User | None:
        return next((u for u in self._items if u.id == user_id), None)

    def get_by_login_id(self, login_id: str) -> User | None:
        return next((u for u in self._items if u.login_id == login_id), None)

    def add(self, user: User) -> User:
        self._items.append(user)
        return user

    def delete(self, user_id: int) -> bool:
        for i, u in enumerate(self._items):
            if u.id == user_id:
                del self._items[i]
                return True
        return False

    def next_id(self) -> int:
        return max((u.id for u in self._items), default=0) + 1


def _to_schema(row: DbUser) -> User:
    """DB 행을 서비스용 모델로 바꾼다."""
    return User(
        id=row.id,
        login_id=row.login_id,
        password_hash=row.password_hash,
        nickname=row.nickname,
        created_at=row.created_at,
    )


class SqlUsersRepository:
    """users 테이블 저장소. id는 DB 자동 번호를 쓰고, 서비스가 준 id는 무시한다."""

    def __init__(self, session: Session) -> None:
        self.session = session

    def get_by_id(self, user_id: int) -> User | None:
        row = self.session.get(DbUser, user_id)
        return _to_schema(row) if row is not None else None

    def get_by_login_id(self, login_id: str) -> User | None:
        row = self.session.scalars(select(DbUser).where(DbUser.login_id == login_id)).first()
        return _to_schema(row) if row is not None else None

    def add(self, user: User) -> User:
        row = DbUser(login_id=user.login_id, password_hash=user.password_hash, nickname=user.nickname)
        self.session.add(row)
        self.session.commit()
        self.session.refresh(row)
        return _to_schema(row)

    def delete(self, user_id: int) -> bool:
        row = self.session.get(DbUser, user_id)
        if row is None:
            return False
        self.session.delete(row)
        self.session.commit()
        return True

    def next_id(self) -> int:
        # SQL 추가는 DB 자동 번호를 쓰므로 이 값은 자리표시자다 (서비스가 id를 미리 붙이게 돼 있음).
        top = self.session.scalars(select(func.max(DbUser.id))).first()
        return (top or 0) + 1

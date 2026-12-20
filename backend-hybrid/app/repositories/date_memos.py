"""일자별 메모 저장소: 인터페이스 + 메모리(mock) 구현 + SQL 구현."""

from datetime import datetime, timezone
from typing import Protocol

from sqlalchemy import delete as sql_delete
from sqlalchemy import select
from sqlalchemy.orm import Session

from app.db.models import DateMemo as DbDateMemo
from app.schemas.date_memos import DateMemo


class DateMemosRepository(Protocol):
    """일자별 메모 저장소 인터페이스."""

    def list(self, user_id: str) -> list[DateMemo]: ...
    def get(self, user_id: str, memo_date: str) -> DateMemo | None: ...
    def upsert(self, memo: DateMemo) -> DateMemo: ...
    def delete(self, user_id: str, memo_date: str) -> bool: ...
    def delete_all(self, user_id: str) -> int: ...


class InMemoryDateMemosRepository:
    """mock 저장소. 서버를 재시작하면 초기화된다."""

    def __init__(self, seed: list[DateMemo] | None = None) -> None:
        self._items: list[DateMemo] = list(seed or [])

    def list(self, user_id: str) -> list[DateMemo]:
        return [m for m in self._items if m.user_id == user_id]

    def get(self, user_id: str, memo_date: str) -> DateMemo | None:
        for m in self._items:
            if m.user_id == user_id and m.memo_date == memo_date:
                return m
        return None

    def upsert(self, memo: DateMemo) -> DateMemo:
        for i, m in enumerate(self._items):
            if m.user_id == memo.user_id and m.memo_date == memo.memo_date:
                self._items[i] = memo
                return memo
        self._items.append(memo)
        return memo

    def delete(self, user_id: str, memo_date: str) -> bool:
        for i, m in enumerate(self._items):
            if m.user_id == user_id and m.memo_date == memo_date:
                del self._items[i]
                return True
        return False

    def delete_all(self, user_id: str) -> int:
        kept = [m for m in self._items if m.user_id != user_id]
        removed = len(self._items) - len(kept)
        self._items[:] = kept
        return removed


def _to_schema(row: DbDateMemo) -> DateMemo:
    """DB 행을 서비스용 모델로 바꾼다."""
    return DateMemo(
        id=row.id,
        user_id=str(row.user_id),
        memo_date=row.memo_date or "",
        text=row.text or "",
        created_at=row.created_at,
    )


class SqlDateMemosRepository:
    """date_memos 테이블 저장소. id는 DB 자동 번호를 쓴다.

    user_id는 DB에서 숫자(users.id와 같은 형식), 서비스에서는 글자라 여기서 바꾼다.
    """

    def __init__(self, session: Session) -> None:
        self.session = session

    def _row(self, user_id: str, memo_date: str) -> DbDateMemo | None:
        return self.session.scalars(
            select(DbDateMemo).where(
                DbDateMemo.user_id == int(user_id), DbDateMemo.memo_date == memo_date
            )
        ).first()

    def list(self, user_id: str) -> list[DateMemo]:
        rows = self.session.scalars(
            select(DbDateMemo).where(DbDateMemo.user_id == int(user_id)).order_by(DbDateMemo.memo_date)
        ).all()
        return [_to_schema(r) for r in rows]

    def get(self, user_id: str, memo_date: str) -> DateMemo | None:
        row = self._row(user_id, memo_date)
        return _to_schema(row) if row is not None else None

    def upsert(self, memo: DateMemo) -> DateMemo:
        row = self._row(memo.user_id, memo.memo_date)
        if row is None:
            row = DbDateMemo(user_id=int(memo.user_id), memo_date=memo.memo_date, text=memo.text)
            self.session.add(row)
        else:
            row.text = memo.text
        self.session.commit()
        self.session.refresh(row)
        return _to_schema(row)

    def delete(self, user_id: str, memo_date: str) -> bool:
        row = self._row(user_id, memo_date)
        if row is None:
            return False
        self.session.delete(row)
        self.session.commit()
        return True

    def delete_all(self, user_id: str) -> int:
        res = self.session.execute(
            sql_delete(DbDateMemo).where(DbDateMemo.user_id == int(user_id))
        )
        self.session.commit()
        return res.rowcount or 0

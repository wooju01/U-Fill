"""알약·약봉투 검색 화면에서 분석한 사진 저장소: 인터페이스 + 메모리(mock) 구현 + SQL 구현.

사진은 서비스(services/analysis_photos)가 보기용으로 줄인 JPEG만 넘긴다. 지금은 저장·지우기만 있고 보는 화면은 없다 (사용자 결정).
"""

from typing import Protocol

from sqlalchemy import delete as sql_delete
from sqlalchemy.orm import Session

from app.db.models import AnalysisPhoto as DbAnalysisPhoto


class AnalysisPhotosRepository(Protocol):
    """분석 사진 저장소 인터페이스. user_id는 users.id (숫자)."""

    def add(self, user_id: int, kind: str, data: bytes, mime: str = "image/jpeg") -> None: ...
    def delete_user(self, user_id: int) -> int: ...
    def count_user(self, user_id: int) -> int: ...


class InMemoryAnalysisPhotosRepository:
    """mock 저장소. 서버를 재시작하면 초기화된다."""

    def __init__(self) -> None:
        self._items: list[tuple[int, str, bytes, str]] = []

    def add(self, user_id: int, kind: str, data: bytes, mime: str = "image/jpeg") -> None:
        self._items.append((user_id, kind, data, mime))

    def delete_user(self, user_id: int) -> int:
        kept = [p for p in self._items if p[0] != user_id]
        removed = len(self._items) - len(kept)
        self._items[:] = kept
        return removed

    def count_user(self, user_id: int) -> int:
        return sum(1 for p in self._items if p[0] == user_id)


class SqlAnalysisPhotosRepository:
    """analysis_photos 테이블 저장소."""

    def __init__(self, session: Session) -> None:
        self.session = session

    def add(self, user_id: int, kind: str, data: bytes, mime: str = "image/jpeg") -> None:
        self.session.add(DbAnalysisPhoto(user_id=user_id, kind=kind, data=data, mime=mime))
        self.session.commit()

    def delete_user(self, user_id: int) -> int:
        res = self.session.execute(sql_delete(DbAnalysisPhoto).where(DbAnalysisPhoto.user_id == user_id))
        self.session.commit()
        return res.rowcount or 0

    def count_user(self, user_id: int) -> int:
        return self.session.query(DbAnalysisPhoto).filter(DbAnalysisPhoto.user_id == user_id).count()

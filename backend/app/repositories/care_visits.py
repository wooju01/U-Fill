"""진료(기본진료정보) 저장소: 인터페이스 + 메모리(mock) 구현 + SQL 구현."""

from datetime import datetime, timezone
from typing import Protocol

from sqlalchemy import delete as sql_delete
from sqlalchemy import func, select
from sqlalchemy.orm import Session

from app.db.models import CareVisit as DbCareVisit
from app.schemas.care_visits import CareVisit


class CareVisitsRepository(Protocol):
    """진료 저장소 인터페이스."""

    def list(self, user_id: str) -> list[CareVisit]: ...
    def add(self, visit: CareVisit) -> CareVisit: ...
    def get(self, user_id: str, visit_id: int) -> CareVisit | None: ...
    def update(self, visit: CareVisit) -> CareVisit: ...
    def delete(self, user_id: str, visit_id: int) -> bool: ...
    def delete_by_date(self, user_id: str, visit_date: str) -> int: ...
    def delete_all(self, user_id: str) -> int: ...
    def next_id(self) -> int: ...


class InMemoryCareVisitsRepository:
    """mock 저장소. 서버를 재시작하면 초기화된다."""

    def __init__(self, seed: list[CareVisit] | None = None) -> None:
        self._items: list[CareVisit] = list(seed or [])

    def list(self, user_id: str) -> list[CareVisit]:
        return [v for v in self._items if v.user_id == user_id]

    def add(self, visit: CareVisit) -> CareVisit:
        self._items.append(visit)
        return visit

    def get(self, user_id: str, visit_id: int) -> CareVisit | None:
        for v in self._items:
            if v.id == visit_id and v.user_id == user_id:
                return v
        return None

    def update(self, visit: CareVisit) -> CareVisit:
        for i, v in enumerate(self._items):
            if v.id == visit.id and v.user_id == visit.user_id:
                self._items[i] = visit
                return visit
        return visit

    def delete(self, user_id: str, visit_id: int) -> bool:
        for i, v in enumerate(self._items):
            if v.id == visit_id and v.user_id == user_id:
                del self._items[i]
                return True
        return False

    def delete_by_date(self, user_id: str, visit_date: str) -> int:
        kept = [v for v in self._items
                if not (v.user_id == user_id and v.visit_date == visit_date)]
        removed = len(self._items) - len(kept)
        self._items[:] = kept
        return removed

    def delete_all(self, user_id: str) -> int:
        kept = [v for v in self._items if v.user_id != user_id]
        removed = len(self._items) - len(kept)
        self._items[:] = kept
        return removed

    def next_id(self) -> int:
        return max((v.id for v in self._items), default=0) + 1


def _to_schema(row: DbCareVisit) -> CareVisit:
    """DB 행을 서비스용 모델로 바꾼다."""
    return CareVisit(
        id=row.id,
        user_id=str(row.user_id),
        visit_date=row.visit_date or "",
        institution=row.institution or "",
        department=row.department or "",
        visit_type=row.visit_type or "",
        disease_code=row.disease_code or "",
        disease_name=row.disease_name or "",
        visit_days=row.visit_days or "",
        total_cost=row.total_cost or "",
        benefit_amount=row.benefit_amount or "",
        self_cost=row.self_cost or "",
        row_hash=row.row_hash,
        created_at=row.created_at,
    )


class SqlCareVisitsRepository:
    """care_visits 테이블 저장소. id는 DB 자동 번호를 쓰고, 서비스가 준 id는 무시한다.

    user_id는 DB에서 숫자(users.id와 같은 형식), 서비스에서는 글자라 여기서 바꾼다.
    """

    def __init__(self, session: Session) -> None:
        self.session = session

    def list(self, user_id: str) -> list[CareVisit]:
        rows = self.session.scalars(
            select(DbCareVisit).where(DbCareVisit.user_id == int(user_id)).order_by(DbCareVisit.id)
        ).all()
        return [_to_schema(r) for r in rows]

    def add(self, visit: CareVisit) -> CareVisit:
        row = DbCareVisit(
            user_id=int(visit.user_id),
            visit_date=visit.visit_date,
            institution=visit.institution,
            department=visit.department,
            visit_type=visit.visit_type,
            disease_code=visit.disease_code,
            disease_name=visit.disease_name,
            visit_days=visit.visit_days,
            total_cost=visit.total_cost,
            benefit_amount=visit.benefit_amount,
            self_cost=visit.self_cost,
            row_hash=visit.row_hash,
        )
        self.session.add(row)
        self.session.commit()
        self.session.refresh(row)
        return _to_schema(row)

    def next_id(self) -> int:
        # SQL 추가는 DB 자동 번호를 쓰므로 이 값은 자리표시자다 (서비스가 id를 미리 붙이게 돼 있음).
        top = self.session.scalars(select(func.max(DbCareVisit.id))).first()
        return (top or 0) + 1

    def _row(self, user_id: str, visit_id: int) -> DbCareVisit | None:
        return self.session.scalars(
            select(DbCareVisit).where(
                DbCareVisit.user_id == int(user_id), DbCareVisit.id == visit_id
            )
        ).first()

    def get(self, user_id: str, visit_id: int) -> CareVisit | None:
        row = self._row(user_id, visit_id)
        return _to_schema(row) if row is not None else None

    def update(self, visit: CareVisit) -> CareVisit:
        row = self._row(visit.user_id, visit.id)
        row.visit_date = visit.visit_date
        row.institution = visit.institution or ""
        row.department = visit.department or ""
        row.visit_type = visit.visit_type or ""
        row.disease_code = visit.disease_code or ""
        row.disease_name = visit.disease_name or ""
        row.visit_days = visit.visit_days or ""
        row.total_cost = visit.total_cost
        row.benefit_amount = visit.benefit_amount
        row.self_cost = visit.self_cost
        row.row_hash = visit.row_hash
        self.session.commit()
        self.session.refresh(row)
        return _to_schema(row)

    def delete(self, user_id: str, visit_id: int) -> bool:
        row = self._row(user_id, visit_id)
        if row is None:
            return False
        self.session.delete(row)
        self.session.commit()
        return True

    def delete_by_date(self, user_id: str, visit_date: str) -> int:
        res = self.session.execute(
            sql_delete(DbCareVisit).where(
                DbCareVisit.user_id == int(user_id),
                DbCareVisit.visit_date == visit_date,
            )
        )
        self.session.commit()
        return res.rowcount or 0

    def delete_all(self, user_id: str) -> int:
        res = self.session.execute(
            sql_delete(DbCareVisit).where(DbCareVisit.user_id == int(user_id))
        )
        self.session.commit()
        return res.rowcount or 0

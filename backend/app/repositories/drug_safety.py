"""복용 주의 자료 저장소 (`drug_safety_lookups`): (종류, 찾은 값) → 식약처 조회 결과와 받은 시각."""

from collections.abc import Callable
from datetime import UTC, datetime
from typing import Any, Protocol

from sqlalchemy import func
from sqlalchemy.dialects.postgresql import insert
from sqlalchemy.orm import Session

from app.db.models import DrugSafetyLookup


class DrugSafetyLookups(Protocol):
    def get(self, kind: str, key: str) -> tuple[Any, datetime] | None: ...

    def save(self, kind: str, key: str, value: Any) -> None: ...


class InMemoryDrugSafetyLookups:
    def __init__(self) -> None:
        self.rows: dict[tuple[str, str], tuple[Any, datetime]] = {}

    def get(self, kind: str, key: str) -> tuple[Any, datetime] | None:
        return self.rows.get((kind, key))

    def save(self, kind: str, key: str, value: Any) -> None:
        self.rows[(kind, key)] = (value, datetime.now(UTC))


class SqlDrugSafetyLookups:
    """뒤에서 받는 스레드도 쓰므로 요청의 세션을 나눠 쓰지 않고 부를 때마다 새 세션을 연다."""

    def __init__(self, make_session: Callable[[], Session]) -> None:
        self._make_session = make_session

    def get(self, kind: str, key: str) -> tuple[Any, datetime] | None:
        with self._make_session() as session:
            row = session.get(DrugSafetyLookup, (kind, key))
            return (row.value, row.fetched_at) if row else None

    def save(self, kind: str, key: str, value: Any) -> None:
        stmt = insert(DrugSafetyLookup).values(kind=kind, lookup_key=key, value=value)
        stmt = stmt.on_conflict_do_update(
            index_elements=["kind", "lookup_key"], set_={"value": stmt.excluded.value, "fetched_at": func.now()}
        )
        with self._make_session() as session:
            session.execute(stmt)
            session.commit()

"""F01 복약 목록 저장소: 인터페이스 + 메모리(mock) 구현 + SQL 구현."""

from datetime import datetime, timezone
from typing import Protocol

from sqlalchemy import delete as sql_delete
from sqlalchemy import func, select
from sqlalchemy.orm import Session

from app.db.models import Medication as DbMedication
from app.schemas.medications import Medication


class MedicationsRepository(Protocol):
    """복약 목록 저장소 인터페이스."""

    def list(self, user_id: str) -> list[Medication]: ...
    def add(self, med: Medication) -> Medication: ...
    def get(self, user_id: str, med_id: int) -> Medication | None: ...
    def update(self, med: Medication) -> Medication: ...
    def delete(self, user_id: str, med_id: int) -> bool: ...
    def delete_by_date(self, user_id: str, dispense_date: str) -> int: ...
    def delete_all(self, user_id: str) -> int: ...
    def next_id(self) -> int: ...


class InMemoryMedicationsRepository:
    """mock 저장소. 서버를 재시작하면 초기화된다."""

    def __init__(self, seed: list[Medication] | None = None) -> None:
        self._items: list[Medication] = list(seed or [])

    def list(self, user_id: str) -> list[Medication]:
        return [m for m in self._items if m.user_id == user_id]

    def add(self, med: Medication) -> Medication:
        self._items.append(med)
        return med

    def get(self, user_id: str, med_id: int) -> Medication | None:
        for m in self._items:
            if m.id == med_id and m.user_id == user_id:
                return m
        return None

    def update(self, med: Medication) -> Medication:
        for i, m in enumerate(self._items):
            if m.id == med.id and m.user_id == med.user_id:
                self._items[i] = med
                return med
        return med

    def delete(self, user_id: str, med_id: int) -> bool:
        for i, m in enumerate(self._items):
            if m.id == med_id and m.user_id == user_id:
                del self._items[i]
                return True
        return False

    def delete_by_date(self, user_id: str, dispense_date: str) -> int:
        kept = [m for m in self._items
                if not (m.user_id == user_id and m.dispense_date == dispense_date)]
        removed = len(self._items) - len(kept)
        self._items[:] = kept
        return removed

    def delete_all(self, user_id: str) -> int:
        kept = [m for m in self._items if m.user_id != user_id]
        removed = len(self._items) - len(kept)
        self._items[:] = kept
        return removed

    def next_id(self) -> int:
        return max((m.id for m in self._items), default=0) + 1


def _to_schema(row: DbMedication) -> Medication:
    """DB 행을 서비스용 모델로 바꾼다."""
    return Medication(
        id=row.id,
        user_id=str(row.user_id),
        drug_id=row.drug_id,
        origin=row.origin or "",
        drug_name=row.drug_name or "",
        time_slots=list(row.time_slots or []),
        memo=row.memo,
        dispense_date=row.dispense_date or "",
        prescriber=row.prescriber or "",
        dispenser=row.dispenser or "",
        product_name=row.product_name or "",
        efficacy_class=row.efficacy_class or "",
        ingredient_text=row.ingredient_text or "",
        item_code=row.item_code or "",
        unit=row.unit or "",
        dose_once=row.dose_once or "",
        doses_daily=row.doses_daily or "",
        days_total=row.days_total or "",
        row_hash=row.row_hash,
        created_at=row.created_at,
    )


class SqlMedicationsRepository:
    """medications 테이블 저장소. id는 DB 자동 번호를 쓰고, 서비스가 준 id는 무시한다.

    user_id는 DB에서 숫자(users.id와 같은 형식), 서비스에서는 글자라 여기서 바꾼다.
    """

    def __init__(self, session: Session) -> None:
        self.session = session

    def list(self, user_id: str) -> list[Medication]:
        rows = self.session.scalars(
            select(DbMedication).where(DbMedication.user_id == int(user_id)).order_by(DbMedication.id)
        ).all()
        return [_to_schema(r) for r in rows]

    def add(self, med: Medication) -> Medication:
        row = DbMedication(
            user_id=int(med.user_id),
            drug_id=med.drug_id,
            origin=med.origin or "",
            drug_name=med.drug_name or "",
            time_slots=list(med.time_slots),
            memo=med.memo,
            dispense_date=med.dispense_date,
            prescriber=med.prescriber,
            dispenser=med.dispenser,
            product_name=med.product_name,
            efficacy_class=med.efficacy_class,
            ingredient_text=med.ingredient_text,
            item_code=med.item_code,
            unit=med.unit,
            dose_once=med.dose_once,
            doses_daily=med.doses_daily,
            days_total=med.days_total,
            row_hash=med.row_hash,
        )
        self.session.add(row)
        self.session.commit()
        self.session.refresh(row)
        return _to_schema(row)

    def next_id(self) -> int:
        # SQL 추가는 DB 자동 번호를 쓰므로 이 값은 자리표시자다 (서비스가 id를 미리 붙이게 돼 있음).
        top = self.session.scalars(select(func.max(DbMedication.id))).first()
        return (top or 0) + 1

    def _row(self, user_id: str, med_id: int) -> DbMedication | None:
        return self.session.scalars(
            select(DbMedication).where(
                DbMedication.user_id == int(user_id), DbMedication.id == med_id
            )
        ).first()

    def get(self, user_id: str, med_id: int) -> Medication | None:
        row = self._row(user_id, med_id)
        return _to_schema(row) if row is not None else None

    def update(self, med: Medication) -> Medication:
        # 편집 가능한 칸만 덮어쓴다 (가져오기 원본·해시는 손대지 않는다)
        row = self._row(med.user_id, med.id)
        row.drug_id = med.drug_id
        row.drug_name = med.drug_name or ""
        row.product_name = med.product_name
        row.time_slots = list(med.time_slots)
        row.memo = med.memo
        row.dispense_date = med.dispense_date
        row.days_total = med.days_total
        self.session.commit()
        self.session.refresh(row)
        return _to_schema(row)

    def delete(self, user_id: str, med_id: int) -> bool:
        row = self._row(user_id, med_id)
        if row is None:
            return False
        self.session.delete(row)
        self.session.commit()
        return True

    def delete_by_date(self, user_id: str, dispense_date: str) -> int:
        res = self.session.execute(
            sql_delete(DbMedication).where(
                DbMedication.user_id == int(user_id),
                DbMedication.dispense_date == dispense_date,
            )
        )
        self.session.commit()
        return res.rowcount or 0

    def delete_all(self, user_id: str) -> int:
        res = self.session.execute(
            sql_delete(DbMedication).where(DbMedication.user_id == int(user_id))
        )
        self.session.commit()
        return res.rowcount or 0

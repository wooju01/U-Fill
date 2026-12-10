"""약 정보 저장소 (drugs · drug_sections · drug_chunks): 인터페이스 + SQL 구현.

mock 모드에서는 MockPublicDataClient가 같은 인터페이스(search_drugs, get_drug)를 맡는다.
"""

from dataclasses import replace
from datetime import date, datetime, timedelta, timezone
from typing import Protocol

from sqlalchemy import and_, delete, func, or_, select
from sqlalchemy.orm import Session

from app.db.models import SECTION_TYPES, Drug, DrugChunk, DrugComboTaboo, DrugComboTabooFetch
from app.db.models import DrugSection as DrugSectionRow
from app.providers.drug_label.mfds import PERMIT_SOURCE
from app.providers.public_data.dur import SOURCE as DUR_SOURCE
from app.providers.public_data.e_drug import SOURCE as PRIMARY_SOURCE
from app.providers.public_data.e_drug import FetchedDrug
from app.rag.indexer import ChunkVector
from app.schemas.drugs import DrugDetail, DrugKind, DrugSection, DrugSummary
from app.schemas.foods import FoodCaution

# 목록 조회 최대 건수 (검색어 없이 전체를 부를 때 너무 많지 않게)
LIST_LIMIT = 300
# 저장한 병용금기를 다시 조회하는 주기 (식약처 자료가 바뀔 수 있어서)
COMBO_TABOO_REFRESH = timedelta(days=30)


class DrugsRepository(Protocol):
    """약 목록·상세 조회 인터페이스."""

    def search_drugs(self, kind: DrugKind, query: str) -> list[DrugSummary]: ...
    def get_drug(self, drug_id: int) -> DrugDetail | None: ...
    def get_food_cautions(self, drug_id: int) -> list[FoodCaution]: ...


def _summary(d: Drug) -> DrugSummary:
    return DrugSummary(
        id=d.id, kind=d.kind, product_name=d.product_name, company_name=d.company_name,
        item_code=d.item_code, image_url=d.image_url, ingredients=list(d.ingredients or []),
        efficacy_group=d.efficacy_group, etc_otc=d.etc_otc, permit_status=d.permit_status,
    )


class SqlDrugsRepository:
    def __init__(self, session: Session) -> None:
        self.session = session

    # ---------- 조회 ----------

    def search_drugs(self, kind: DrugKind, query: str) -> list[DrugSummary]:
        stmt = select(Drug).where(Drug.kind == kind)
        if q := query.strip():
            stmt = stmt.where(Drug.product_name.ilike(f"%{q}%"))
        rows = self.session.scalars(stmt.order_by(Drug.product_name).limit(LIST_LIMIT))
        return [_summary(d) for d in rows]

    def get_drug(self, drug_id: int) -> DrugDetail | None:
        d = self.session.get(Drug, drug_id)
        if d is None:
            return None
        # 항목 순서(효능→사용법→주의사항…)대로, 같은 항목은 저장 순서대로
        sections = sorted(
            self.session.scalars(select(DrugSectionRow).where(DrugSectionRow.drug_id == d.id)),
            key=lambda s: (SECTION_TYPES.index(s.section_type), s.id),
        )
        return DrugDetail(
            **_summary(d).model_dump(),
            sections=[DrugSection(section_type=s.section_type, body=s.body, source=s.source) for s in sections],
            source=d.source,
            updated_at=d.updated_at.date(),
        )

    def get_food_cautions(self, drug_id: int) -> list[FoodCaution]:
        # 음식 주의 정보는 아직 공공데이터에서 적재하지 않는다 (F10은 mock 단계)
        return []

    # ---------- 적재 (scripts/ingest_e_drug.py, scripts/ingest_dur.py) ----------
    # 출처가 여럿이다. e약은요(PRIMARY_SOURCE)가 기본 정보이고, DUR은 e약은요가 있는 약에는 '주의사항'만 보탠다.

    def has_drug(self, item_code: str) -> bool:
        return self.session.scalar(select(Drug.id).where(Drug.item_code == item_code)) is not None

    def commit(self) -> None:
        self.session.commit()

    def drug_id(self, item_code: str) -> int | None:
        """품목 코드로 DB id (없으면 None)."""
        d = self._drug_by_code(item_code)
        return d.id if d else None

    def _drug_by_code(self, item_code: str) -> Drug | None:
        return self.session.scalar(select(Drug).where(Drug.item_code == item_code))

    def has_source(self, item_code: str, source: str) -> bool:
        """이 약에 이 출처의 항목이 이미 저장돼 있는지."""
        d = self._drug_by_code(item_code)
        return d is not None and self._has_source(d.id, source)

    def _has_source(self, drug_id: int, source: str) -> bool:
        return self.session.scalar(
            select(func.count(DrugSectionRow.id)).where(DrugSectionRow.drug_id == drug_id, DrugSectionRow.source == source)
        ) > 0

    def is_up_to_date(self, item_code: str, updated_at: date | None, source: str = PRIMARY_SOURCE) -> bool:
        """이 출처의 항목·청크가 이미 저장돼 있으면 True (다시 임베딩하지 않음).

        updated_at이 있으면(e약은요) 저장된 수정일과 같아야 한다.
        """
        d = self._drug_by_code(item_code)
        if d is None:
            return False
        if updated_at is not None and d.updated_at.date() != updated_at:
            return False
        chunk_count = self.session.scalar(
            select(func.count(DrugChunk.id))
            .join(DrugSectionRow, DrugSectionRow.id == DrugChunk.section_id)
            .where(DrugSectionRow.drug_id == d.id, DrugSectionRow.source == source)
        )
        return bool(chunk_count)

    def sections_to_store(self, fetched: FetchedDrug, source: str) -> FetchedDrug:
        """보조 출처(DUR)는 설명서(e약은요, 채팅이 넣은 허가정보)가 이미 있는 약이면 '주의사항'만 남긴다. 임베딩 전에 부른다."""
        if source in (PRIMARY_SOURCE, PERMIT_SOURCE):
            return fetched
        d = self._drug_by_code(fetched.item_code)
        if d is None or not (self._has_source(d.id, PRIMARY_SOURCE) or self._has_source(d.id, PERMIT_SOURCE)):
            return fetched
        return replace(fetched, sections=[s for s in fetched.sections if s.section_type == "주의사항"])

    def save_drug(self, kind: DrugKind, fetched: FetchedDrug, source: str, chunks: list[ChunkVector]) -> int:
        """약 하나를 저장(있으면 갱신)한다. 같은 출처의 항목·청크는 지우고 새로 넣는다. 커밋은 호출하는 쪽이 한다."""
        d = self._drug_by_code(fetched.item_code)
        is_new = d is None
        if d is None:
            d = Drug(kind=kind, item_code=fetched.item_code)
            self.session.add(d)
        # 이름·업체·수정일은 새 약이거나 기본 출처(e약은요)일 때만 덮어쓴다
        if is_new or source == PRIMARY_SOURCE or d.source == source:
            d.product_name = fetched.product_name[:300]
            d.company_name = (fetched.company_name or "")[:200] or None
            d.source = source
            if fetched.updated_at:
                d.updated_at = fetched.updated_at  # type: ignore[assignment]
        # 출처마다 있는 값만 채운다
        if fetched.image_url:
            d.image_url = fetched.image_url
        if fetched.ingredients:
            d.ingredients = fetched.ingredients
        if fetched.efficacy_group:
            d.efficacy_group = fetched.efficacy_group[:200]
        if fetched.etc_otc:
            d.etc_otc = fetched.etc_otc[:20]
        if fetched.permit_status:
            d.permit_status = fetched.permit_status[:30]
        self.session.flush()

        # 항목을 지우면 청크도 CASCADE로 지워진다
        stale = DrugSectionRow.source == source
        if source == PRIMARY_SOURCE:
            # e약은요가 들어오면 DUR이 대신 채워 둔 효능·보관법과 채팅이 넣은 허가정보는 지우고 DUR '주의사항'만 남긴다
            stale = or_(stale, DrugSectionRow.section_type != "주의사항", DrugSectionRow.source == PERMIT_SOURCE)
        elif source == PERMIT_SOURCE:
            # 허가정보(채팅이 식약처에서 찾은 설명서)가 들어오면 DUR이 대신 채운 효능(약효 분류 한 줄)·보관법만 지운다
            # DUR '주의사항'(임부금기·노인주의 등)은 남긴다
            stale = or_(stale, and_(DrugSectionRow.source == DUR_SOURCE, DrugSectionRow.section_type != "주의사항"))
        self.session.execute(delete(DrugSectionRow).where(DrugSectionRow.drug_id == d.id, stale))
        rows = [
            DrugSectionRow(drug_id=d.id, section_type=s.section_type, body=s.body, source=s.source)
            for s in fetched.sections
        ]
        self.session.add_all(rows)
        self.session.flush()
        self.session.add_all(
            DrugChunk(section_id=rows[c.section_index].id, body=c.body, embedding=c.embedding) for c in chunks
        )
        return d.id


    # ---------- 병용금기 (상세 화면에서 조회한 약만 저장) ----------
    def get_combo_taboos(self, drug_id: int) -> tuple[list[dict], int, bool] | None:
        """저장된 병용금기 (상대 성분별 묶음, 전체 건수, 일부만 받았는지). 없거나 30일이 지났으면 None."""
        fetch = self.session.get(DrugComboTabooFetch, drug_id)
        if fetch is None or datetime.now(timezone.utc) - fetch.fetched_at > COMBO_TABOO_REFRESH:
            return None
        rows = self.session.scalars(
            select(DrugComboTaboo).where(DrugComboTaboo.drug_id == drug_id).order_by(DrugComboTaboo.ingredient, DrugComboTaboo.id)
        )
        items = [
            {"ingredient": r.ingredient, "ingredient_en": r.ingredient_en, "reason": r.reason, "products": list(r.products or [])}
            for r in rows
        ]
        return items, fetch.total_rows, fetch.truncated

    def save_combo_taboos(self, drug_id: int, items: list[dict], total_rows: int, truncated: bool) -> None:
        """조회한 병용금기를 저장한다 (예전 것은 지우고 새로). 0건이어도 조회 기록은 남긴다."""
        self.session.execute(delete(DrugComboTaboo).where(DrugComboTaboo.drug_id == drug_id))
        self.session.add_all(
            DrugComboTaboo(
                drug_id=drug_id, ingredient=g["ingredient"][:300], ingredient_en=(g.get("ingredient_en") or None),
                reason=g.get("reason") or "", products=list(g.get("products") or []),
            )
            for g in items
        )
        fetch = self.session.get(DrugComboTabooFetch, drug_id)
        if fetch is None:
            self.session.add(DrugComboTabooFetch(drug_id=drug_id, total_rows=total_rows, truncated=truncated))
        else:
            fetch.total_rows, fetch.truncated, fetch.fetched_at = total_rows, truncated, datetime.now(timezone.utc)
        self.session.commit()

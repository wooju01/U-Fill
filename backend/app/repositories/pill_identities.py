"""낱알식별 정보 저장소: 인터페이스 + 메모리(mock) 구현 + SQL 구현.

각인으로 찾을 때 SQL은 pg_trgm 유사도(비슷한 글자도)와 포함 관계로 후보를 고르고, 점수는 rules/pill_match가 매긴다.
"""

from datetime import datetime, timezone
from typing import Protocol

from sqlalchemy import and_, func, literal, or_, select
from sqlalchemy.dialects.postgresql import insert
from sqlalchemy.orm import Session

from app.db.models import PillIdentityRefresh, PillIdentityRow
from app.rules.pill_match import color_set, imprint_key, similarity
from app.schemas.pill import PillIdentity

# 각인으로 찾을 때 이만큼 닮았으면 후보 (pg_trgm similarity)
TRGM_MIN = 0.3
# 한 번에 가져올 후보 수 기본값 (점수는 코드가 다시 매긴다, 서비스는 각인 1,000개·모양·색 6,000개로 부름)
CANDIDATE_LIMIT = 100

_FIELDS = tuple(PillIdentity.model_fields)


class PillIdentitiesRepository(Protocol):
    def upsert_many(self, pills: list[PillIdentity]) -> int: ...
    def find_by_imprint(self, keys: list[str], limit: int = CANDIDATE_LIMIT) -> list[PillIdentity]: ...
    def find_by_look(self, shapes: set[str], colors: set[str], limit: int = CANDIDATE_LIMIT) -> list[PillIdentity]: ...
    def count(self) -> int: ...
    def count_containing(self, key: str) -> int: ...
    def last_refresh(self) -> datetime | None: ...
    def record_refresh(self, total: int) -> None: ...


class InMemoryPillIdentitiesRepository:
    """mock 저장소. 서버를 다시 켜면 비워진다."""

    def __init__(self, seed: list[PillIdentity] | None = None) -> None:
        self._items: dict[str, PillIdentity] = {p.item_seq: p for p in seed or []}
        self._refreshed: datetime | None = None

    def upsert_many(self, pills: list[PillIdentity]) -> int:
        for p in pills:
            self._items[p.item_seq] = p
        return len(pills)

    def find_by_imprint(self, keys: list[str], limit: int = CANDIDATE_LIMIT) -> list[PillIdentity]:
        def best(p: PillIdentity) -> float:
            sides = [imprint_key(p.print_front), imprint_key(p.print_back)]
            return max((_near(k, s) for k in keys for s in sides if s), default=0.0)

        scored = [(best(p), p) for p in self._items.values()]
        return [p for s, p in sorted(scored, key=lambda x: -x[0]) if s >= TRGM_MIN][:limit]

    def find_by_look(self, shapes: set[str], colors: set[str], limit: int = CANDIDATE_LIMIT) -> list[PillIdentity]:
        return [
            p for p in self._items.values()
            if (not shapes or p.drug_shape in shapes) and (not colors or colors & color_set(p.color_front))
        ][:limit]

    def count(self) -> int:
        return len(self._items)

    def count_containing(self, key: str) -> int:
        """다듬은 각인(앞면·뒷면)에 key가 그대로 들어 있는 약 수."""
        return sum(1 for p in self._items.values() if key and (key in imprint_key(p.print_front) or key in imprint_key(p.print_back)))

    def last_refresh(self) -> datetime | None:
        return self._refreshed

    def record_refresh(self, total: int) -> None:
        self._refreshed = datetime.now(timezone.utc)


def _near(key: str, side: str) -> float:
    """메모리 구현의 닮은 정도: 포함되면 1, 아니면 글자 비교."""
    return 1.0 if key in side or side in key else similarity(key, side)


def _to_schema(row: PillIdentityRow) -> PillIdentity:
    return PillIdentity(**{f: getattr(row, f) or "" for f in _FIELDS})


class SqlPillIdentitiesRepository:
    """pill_identities 테이블 저장소."""

    def __init__(self, session: Session) -> None:
        self.session = session

    def upsert_many(self, pills: list[PillIdentity]) -> int:
        """품목일련번호가 같으면 덮어쓴다 (식약처가 바꾼 값을 따라감)."""
        if not pills:
            return 0
        rows = {
            p.item_seq: {
                **p.model_dump(),
                "print_front_key": imprint_key(p.print_front),
                "print_back_key": imprint_key(p.print_back),
            }
            for p in pills
        }
        stmt = insert(PillIdentityRow).values(list(rows.values()))
        update = {c: stmt.excluded[c] for c in rows[next(iter(rows))] if c != "item_seq"}
        update["fetched_at"] = func.now()
        self.session.execute(stmt.on_conflict_do_update(index_elements=["item_seq"], set_=update))
        self.session.commit()
        return len(rows)

    def find_by_imprint(self, keys: list[str], limit: int = CANDIDATE_LIMIT) -> list[PillIdentity]:
        keys = [k for k in keys if k]
        if not keys:
            return []
        conds = []
        sims = []
        for k in keys:
            for col in (PillIdentityRow.print_front_key, PillIdentityRow.print_back_key):
                sim = func.similarity(col, k)
                sims.append(sim)
                # 비슷한 글자(pg_trgm) 또는 한쪽이 다른 쪽을 품음 ('YH' ↔ 'YHL')
                conds += [sim >= TRGM_MIN, col.contains(k), and_(col != "", literal(k).like("%" + col + "%"))]
        rows = self.session.scalars(
            select(PillIdentityRow).where(or_(*conds)).order_by(func.greatest(*sims).desc()).limit(limit)
        ).all()
        return [_to_schema(r) for r in rows]

    def find_by_look(self, shapes: set[str], colors: set[str], limit: int = CANDIDATE_LIMIT) -> list[PillIdentity]:
        q = select(PillIdentityRow)
        if shapes:
            # 캡슐이면 타원형·장방형을 함께 (rules/pill_match.shape_group)
            q = q.where(PillIdentityRow.drug_shape.in_(sorted(shapes)))
        if colors:
            # 색 칸은 '초록, 투명'처럼 꾸밈 말이 붙어 와서 앞부분으로 견준다
            q = q.where(or_(*(PillIdentityRow.color_front.startswith(c) for c in colors)))
        rows = self.session.scalars(q.order_by(PillIdentityRow.item_name).limit(limit)).all()
        return [_to_schema(r) for r in rows]

    def count(self) -> int:
        return self.session.scalar(select(func.count()).select_from(PillIdentityRow)) or 0

    def count_containing(self, key: str) -> int:
        """다듬은 각인(앞면·뒷면)에 key가 그대로 들어 있는 약 수."""
        if not key:
            return 0
        cond = or_(PillIdentityRow.print_front_key.contains(key), PillIdentityRow.print_back_key.contains(key))
        return self.session.scalar(select(func.count()).select_from(PillIdentityRow).where(cond)) or 0

    def last_refresh(self) -> datetime | None:
        return self.session.scalar(select(func.max(PillIdentityRefresh.finished_at)))

    def record_refresh(self, total: int) -> None:
        self.session.add(PillIdentityRefresh(total=total))
        self.session.commit()

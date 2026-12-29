"""약 정보 저장소 (drugs · drug_sections · drug_chunks): 인터페이스 + SQL 구현.

mock 모드에서는 MockPublicDataClient가 같은 인터페이스(search_drugs, get_drug)를 맡는다.
"""

import re
import unicodedata
from collections.abc import Iterable
from dataclasses import replace
from datetime import date, datetime, timedelta, timezone
from difflib import SequenceMatcher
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
# 비슷한 이름 찾기 기준 (pg_trgm, 0~1). 약 봉투에서 틀리게 읽은 이름에 '혹시 이 약?'을 제안할 때
NAME_SIMILARITY = 0.3
NAME_WORD_SIMILARITY = 0.6


class DrugsRepository(Protocol):
    """약 목록·상세 조회 인터페이스."""

    def search_drugs(self, kind: DrugKind, query: str) -> list[DrugSummary]: ...
    def get_drug(self, drug_id: int) -> DrugDetail | None: ...
    def get_food_cautions(self, drug_id: int) -> list[FoodCaution]: ...
    def similar_names(self, kind: DrugKind, name: str, limit: int) -> list[str]: ...
    def names_containing(self, kind: DrugKind, part: str, limit: int) -> list[str]: ...
    def names_starting(self, kind: DrugKind, prefix: str, limit: int) -> list[str]: ...
    def names_by_letters(self, kind: DrugKind, name: str, limit: int) -> list[str]: ...
    def ids_by_names(self, kind: DrugKind, names: list[str]) -> dict[str, int]: ...


def compact_name(name: str) -> str:
    """이름 비교용: 괄호 속 글자와 띄어쓰기를 뺀다 (약 봉투 '확인됨'과 같은 기준)."""
    return re.sub(r"\s+", "", re.sub(r"\([^)]*\)", "", name))


# 같은 말인데 다르게 적히는 글자 (약 봉투 이름 비교용, 사용자 결정). 파이썬·PostgreSQL 정규식이 같은 뜻이어야 한다
# - 캡슐: OCR이 '캡술·캡슬·캡셀'로 읽고, 제품명에도 '캅셀'로 적힌 약이 있음
# - 함량: 제품명마다 '밀리그람'·'밀리그램'이 섞여 있음. 숫자 뒤의 단위일 때만 바꾼다
_CAPSULE_SPELLING = r"캡\s*[술슬셀]|캅\s*셀"
_GRAM_SPELLING = r"([0-9][가-힣\s]{0,5})그람"
# - 'mg·㎎'과 '밀리그램' (실측: 봉투 '레보론정25mg', 약 데이터 '레보론정25밀리그램'). 숫자는 그대로라 함량이 다르면 다른 약
# 짧은 mg로 맞춘다: 긴 '밀리그램'으로 맞추면 함량만 같은 관계없는 약이 비슷하다고 나온다 (실측: '레보론정50mg'에 유니록신정50mg)
_MG_SPELLING = r"([0-9])\s*(?:㎎|[mM][gG]|밀리그램)"


def match_name(name: str) -> str:
    """비슷한 이름을 견줄 때 쓰는 글자: 괄호 속을 빼고 '캡셀·캅셀' → '캡슐', '그람' → '그램', '밀리그램' → 'mg'. 화면에 보여 주는 이름이 아니다."""
    bare = re.sub(_CAPSULE_SPELLING, "캡슐", re.sub(r"\([^)]*\)", "", name))
    bare = re.sub(_GRAM_SPELLING, r"\1그램", bare)
    return re.sub(_MG_SPELLING, r"\1mg", bare).strip()


# 자음·모음으로 쪼개 견줄 때 이만큼 같으면 닮은 이름 (실측: '역사던'과 '액사딘' 0.75, 관계없는 약은 0.67 이하)
LETTER_SIMILARITY = 0.7
# 이보다 짧은 이름은 우연히 닮은 약이 많아 쪼개서 견주지 않는다
_LETTER_MIN = 3
_FORM = re.compile(r"(정|캡슐|시럽|과립|세립|산|액|크림|겔|연고|패치)$")


def _letter_parts(name: str) -> tuple[str, str, str | None]:
    """이름을 (자음·모음으로 쪼갠 이름, 제형, 함량 숫자)로 나눈다 ('액사딘캡슐150㎎(니자티딘)' → 'ㅇㅐㄱㅅㅏ…', '캡슐', '150')."""
    plain = re.sub(r"\s+", "", match_name(unicodedata.normalize("NFKC", name))).lower()
    plain = re.sub(r"칼셀|갑낼|랩슐|캠솔|캠슐", "캡슐", plain)
    number = re.search(r"\d+(?:\.\d+)?", plain)
    stem = re.split(r"\d", plain)[0]
    form = _FORM.search(stem)
    stem = stem[: form.start()] if form else stem
    if len(stem) < _LETTER_MIN:
        return "", "", None
    return unicodedata.normalize("NFD", stem), form.group() if form else "", number.group() if number else None


def letter_similarity(a: str, b: str) -> float:
    """두 약 이름을 자음·모음으로 쪼개 견준 비슷함(0~1). 제형이나 함량 숫자가 서로 다르면 0 (다른 약)."""
    (x, form_x, num_x), (y, form_y, num_y) = _letter_parts(a), _letter_parts(b)
    if not x or not y or form_x != form_y or (num_x and num_y and num_x != num_y):
        return 0.0
    return SequenceMatcher(None, x, y, autojunk=False).ratio()


def has_inserted_letters(read: str, product: str) -> bool:
    """제품명이 읽은 이름에 없던 글자가 (첫 글자 뒤에) 끼어든 다른 약인지 ('알비스정' → '알비스톨정', 사용자 결정).

    실측: 궤양 약 '알비스정'에 혈압약 '알비스톨정'을 제안함. 함량·제형·괄호는 보지 않는다.
    글자가 바뀐 것('역사던' → '액사딘')이나 앞에 회사 이름이 붙은 것('디아제팜정' → '삼진디아제팜정')은 아니다.
    """
    a, b = _bare_stem(read), _bare_stem(product)
    if not a or len(b) <= len(a) or a[0] != b[0]:
        return False
    rest = iter(b)
    return all(ch in rest for ch in a)


def _bare_stem(name: str) -> str:
    plain = re.sub(r"\s+", "", match_name(unicodedata.normalize("NFKC", name))).lower()
    return _FORM.sub("", re.split(r"\d", plain)[0])


def closest_by_letters(name: str, products: Iterable[str], limit: int) -> list[str]:
    """글자를 자음·모음으로 쪼개 견줘 닮은 제품명, 가장 닮은 것부터.

    글자 단위로는 '역사던'과 '액사딘'이 한 글자만 같아 pg_trgm이 못 찾는다 (실측, 사용자 요청).
    """
    scored = [(letter_similarity(name, p), p) for p in products]
    return [p for s, p in sorted(scored, key=lambda v: (-v[0], len(v[1]), v[1])) if s >= LETTER_SIMILARITY][:limit]


def pick_ids(names: list[str], rows: list[tuple[int, str]]) -> dict[str, int]:
    """이름마다 약 번호 하나: 제품명이 똑같은 약 먼저, 없으면 괄호·띄어쓰기를 뺀 이름이 같은 약 중 이름이 짧은 것."""
    exact = {}
    loose: dict[str, tuple[int, str]] = {}
    for drug_id, product in sorted(rows, key=lambda r: (len(r[1]), r[0])):
        exact.setdefault(product, drug_id)
        loose.setdefault(compact_name(product), (drug_id, product))
    found = {}
    for n in names:
        if n in exact:
            found[n] = exact[n]
        elif compact_name(n) and (hit := loose.get(compact_name(n))) is not None:
            found[n] = hit[0]
    return found


def _summary(d: Drug) -> DrugSummary:
    return DrugSummary(
        id=d.id, kind=d.kind, product_name=d.product_name, company_name=d.company_name,
        item_code=d.item_code, image_url=d.image_url, ingredients=list(d.ingredients or []),
        efficacy_group=d.efficacy_group, etc_otc=d.etc_otc, permit_status=d.permit_status,
        narcotic_kind=d.narcotic_kind,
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

    def names_containing(self, kind: DrugKind, part: str, limit: int) -> list[str]:
        """제품명에 글자가 그대로 들어 있는 약 이름 (짧은 이름부터)."""
        q = part.strip()
        if not q:
            return []
        stmt = (
            select(Drug.product_name)
            .where(Drug.kind == kind, Drug.product_name.contains(q, autoescape=True))
            .group_by(Drug.product_name)
            .order_by(func.length(Drug.product_name), Drug.product_name)
            .limit(limit)
        )
        return list(self.session.scalars(stmt))

    def names_starting(self, kind: DrugKind, prefix: str, limit: int) -> list[str]:
        """제품명이 이 글자로 시작하는 약 이름. 덧붙은 글자가 적은 것(괄호 속을 뺀 이름이 짧은 것)부터 = 가장 비슷한 것부터.

        봉투에 '...'으로 잘려 인쇄된 이름('울트라셋이알세미...')을 찾는 데 쓴다.
        """
        q = prefix.strip()
        if not q:
            return []
        bare = func.regexp_replace(Drug.product_name, r"\([^)]*\)", "", "g")
        stmt = (
            select(Drug.product_name)
            .where(Drug.kind == kind, Drug.product_name.startswith(q, autoescape=True))
            .group_by(Drug.product_name)
            .order_by(func.min(func.length(bare)), func.length(Drug.product_name), Drug.product_name)
            .limit(limit)
        )
        return list(self.session.scalars(stmt))

    def names_by_letters(self, kind: DrugKind, name: str, limit: int) -> list[str]:
        """자음·모음으로 쪼개 견줘 닮은 제품명 (제형이 같고 함량 숫자가 다르지 않은 약만)."""
        return closest_by_letters(name, self.session.scalars(select(Drug.product_name).where(Drug.kind == kind).distinct()), limit)

    def ids_by_names(self, kind: DrugKind, names: list[str]) -> dict[str, int]:
        """약 이름 → 약 번호. 제품명이 똑같거나 괄호·띄어쓰기를 뺀 이름이 같은 약만 (비슷한 이름은 찾지 않음)."""
        keys = {k for n in names if (k := compact_name(n))}
        if not keys:
            return {}
        bare = func.regexp_replace(func.regexp_replace(Drug.product_name, r"\([^)]*\)", "", "g"), r"\s+", "", "g")
        stmt = select(Drug.id, Drug.product_name).where(Drug.kind == kind, bare.in_(keys))
        return pick_ids(names, [(r.id, r.product_name) for r in self.session.execute(stmt)])

    def similar_names(self, kind: DrugKind, name: str, limit: int) -> list[str]:
        """제품명이 비슷한 약 이름 (오타 허용, pg_trgm). 가장 비슷한 것부터.

        글자 전체 비슷함(similarity)이 기준 이상이거나, 읽은 이름이 제품명 앞부분과 거의 같으면(word_similarity) 찾는다.
        실측: 한 글자 틀린 이름의 similarity는 0.37~0.57.
        '캡셀/캡슐', '그람/그램', 'mg/밀리그램'은 같은 글자로 보고 견준다 (match_name, 실측: '유테란캡셀200밀리그람'과
        '뮤테란캡슐200밀리그램'이 0.24라 빠지고 '…200밀리그람'으로 끝나는 다른 약만 나옴 → 0.63).
        """
        q = match_name(name)
        if not q:
            return []
        # 괄호 속 성분·수출명은 빼고 견준다 (실측: '세브론캡슐(아세틸시스테인)'은 괄호 때문에 '세브론랩솔'과 0.18)
        bare = func.regexp_replace(Drug.product_name, r"\([^)]*\)", "", "g")
        bare = func.regexp_replace(bare, _CAPSULE_SPELLING, "캡슐", "g")
        bare = func.regexp_replace(bare, _GRAM_SPELLING, r"\1그램", "g")
        bare = func.regexp_replace(bare, _MG_SPELLING, r"\1mg", "g")
        sim = func.similarity(q, bare)
        word_sim = func.word_similarity(q, bare)
        # 글자 전체가 비슷한 것부터 (실측: 앞부분만 보면 '삼진디아제팜주'와 '…팜정2밀리그람'이 같은 점수).
        # 점수가 같은 후보가 잘리지 않게 넉넉히 받아 아래에서 다시 줄 세운다
        stmt = (
            select(Drug.product_name, func.max(sim).label("sim"), func.max(word_sim).label("word_sim"))
            .where(Drug.kind == kind, or_(sim >= NAME_SIMILARITY, word_sim >= NAME_WORD_SIMILARITY))
            .group_by(Drug.product_name)
            .order_by(func.max(sim).desc(), func.max(word_sim).desc(), func.length(Drug.product_name))
            .limit(limit * 3)
        )
        rows = list(self.session.execute(stmt))
        # 점수가 같으면 글자를 하나하나 견줘 더 닮은 이름부터 (실측: '…판정2일리그람'에 '…팜정5밀리그람'과 '…팜정2밀리그람'이 같은 점수)
        def closeness(row) -> tuple:
            plain = match_name(row.product_name)
            return (-round(row.sim, 3), -round(row.word_sim, 3), -SequenceMatcher(None, q, plain).ratio(), len(plain))
        return [row.product_name for row in sorted(rows, key=closeness)[:limit]]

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

    def set_ingredients(self, drug_id: int, names: list[str]) -> None:
        """비어 있던 성분을 채우고 바로 저장한다 (채팅 증상 카드가 식약처에서 받아 온 성분, 이미 있으면 그대로 둠)."""
        self._fill_ingredients(self.session.get(Drug, drug_id), names)

    def set_ingredients_by_code(self, item_code: str, names: list[str]) -> bool:
        """품목기준코드로 찾은 약의 빈 성분을 채운다. 그 약이 아직 없으면 False."""
        d = self._drug_by_code(item_code)
        self._fill_ingredients(d, names)
        return d is not None

    def _fill_ingredients(self, d: Drug | None, names: list[str]) -> None:
        if d is not None and not d.ingredients and names:
            d.ingredients = [name[:200] for name in names]
            try:
                self.session.commit()
            except Exception:
                self.session.rollback()
                raise

    def codes_missing_etc_otc(self, limit: int, skip: Iterable[str] = ()) -> list[str]:
        """전문/일반 구분이 빈 사람 약의 품목기준코드 (먼저 저장된 약부터). skip의 코드는 뺀다."""
        query = (
            select(Drug.item_code)
            .where(
                Drug.kind == "human",
                Drug.item_code.is_not(None),
                Drug.item_code != "",
                or_(Drug.etc_otc.is_(None), Drug.etc_otc == ""),
            )
            .order_by(Drug.id)
            .limit(limit)
        )
        if skip := list(skip):
            query = query.where(Drug.item_code.not_in(skip))
        return list(self.session.scalars(query))

    def missing_etc_otc_among(self, codes: list[str]) -> list[str]:
        """이 품목기준코드들 중 저장돼 있고 전문/일반 구분이 빈 사람 약의 코드."""
        if not codes:
            return []
        rows = self.session.scalars(
            select(Drug.item_code).where(
                Drug.kind == "human",
                Drug.item_code.in_(codes),
                or_(Drug.etc_otc.is_(None), Drug.etc_otc == ""),
            )
        )
        return list(dict.fromkeys(rows))

    def set_etc_otc_by_code(self, item_code: str, value: str) -> bool:
        """품목기준코드로 찾은 약의 빈 전문/일반 구분을 채운다 (이미 있으면 그대로). 그 약이 없으면 False."""
        d = self._drug_by_code(item_code)
        if d is None:
            return False
        if not d.etc_otc and value:
            d.etc_otc = value[:20]
            try:
                self.session.commit()
            except Exception:
                self.session.rollback()
                raise
        return True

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
        if fetched.narcotic_kind is not None:  # 허가정보로 확인한 값만 ('' = 마약류 아님)
            d.narcotic_kind = fetched.narcotic_kind[:20]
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

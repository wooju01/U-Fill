"""F01 개인 복약 정보. 저장소는 인자로 받아 FastAPI·DB와 분리한다."""

import hashlib
import re
import threading
import unicodedata
from datetime import date, datetime, timezone

from app.core.exceptions import AppError, NotFoundError
from app.providers.public_data.base import PublicDataClient
from app.repositories.care_visits import CareVisitsRepository
from app.repositories.date_memos import DateMemosRepository
from app.repositories.medications import MedicationsRepository
from app.schemas.drugs import DrugDetail
from app.schemas.medications import (
    Medication,
    MedicationCreate,
    MedicationDateDeleteResponse,
    MedicationDeleteResponse,
    MedicationImportPdfRow,
    MedicationImportRequest,
    MedicationImportResponse,
    MedicationListResponse,
    MedicationResponse,
)
from app.services.summary import is_current

# id 발급→저장을 한 번에 묶는다 (메모리 저장소용. 실DB는 시퀀스·제약이 담당).
_add_lock = threading.Lock()


def list_medications(repo: MedicationsRepository, user_id: str) -> MedicationListResponse:
    return MedicationListResponse(user_id=user_id, items=repo.list(user_id))


def list_current_medications(
    repo: MedicationsRepository, user_id: str, today: date | None = None
) -> MedicationListResponse:
    """오늘 먹는 약만: 조제일부터 복용일수 동안, 조제일자 없는 직접 등록은 늘 (복용 요약과 같은 `is_current`)."""
    day = today or date.today()
    return MedicationListResponse(user_id=user_id, items=[m for m in repo.list(user_id) if is_current(m, day)])


def add_medication(repo: MedicationsRepository, client: PublicDataClient, user_id: str, data: MedicationCreate) -> MedicationResponse:
    # 이름을 직접 쓰면 카탈로그를 거치지 않고 그대로 저장한다 (상호작용 체크는 drug_id 있는 것만).
    # 표시용 이름의 수식은 무력화한다 (가져오기와 같은 규칙).
    if data.drug_id is None:
        drug_id: int | None = None
        drug_name = _neutralize_formula(data.product_name)
        # 직접 입력에는 원본 보존 의미가 없어 표시되는 쪽도 무력화한다
        data = data.model_copy(update={"product_name": drug_name})
    else:
        drug = client.get_drug(data.drug_id)
        if drug is None:
            raise NotFoundError(f"약을 찾을 수 없습니다: {data.drug_id}")
        drug_id = drug.id
        drug_name = drug.product_name
        # 카탈로그를 고르면 딸려온 임의 문자열은 버린다 (목록에 엉뚱한 이름이 뜨지 않게)
        data = data.model_copy(update={"product_name": ""})
    with _add_lock:
        med = Medication(
            id=repo.next_id(),
            user_id=user_id,
            drug_id=drug_id,
            origin="",
            drug_name=drug_name,
            product_name=data.product_name,
            time_slots=data.time_slots,
            memo=data.memo,
            dispense_date=data.dispense_date,
            days_total=data.days_total,
            created_at=datetime.now(timezone.utc),
        )
        return MedicationResponse(item=repo.add(med))


def _own_or_404(repo: MedicationsRepository, user_id: str, med_id: int) -> Medication:
    """내 약이 아니면 404 (남의 약 id를 찍어도 없는 것으로 나온다)."""
    med = repo.get(user_id, med_id)
    if med is None:
        raise NotFoundError(f"약을 찾을 수 없습니다: {med_id}")
    return med


def update_medication(
    repo: MedicationsRepository, client: PublicDataClient, user_id: str, med_id: int, data: MedicationCreate
) -> MedicationResponse:
    """약 한 건을 고친다. 이름 규칙은 등록과 같다 (직접 입력은 그대로, 카탈로그는 DB 이름)."""
    with _add_lock:
        old = _own_or_404(repo, user_id, med_id)
        if data.drug_id is None:
            drug_id: int | None = None
            drug_name = _neutralize_formula(data.product_name)
            product_name = drug_name
        else:
            drug = client.get_drug(data.drug_id)
            if drug is None:
                raise NotFoundError(f"약을 찾을 수 없습니다: {data.drug_id}")
            drug_id = drug.id
            drug_name = drug.product_name
            product_name = ""
        new = old.model_copy(
            update={
                "drug_id": drug_id,
                "drug_name": drug_name,
                "product_name": product_name,
                "time_slots": data.time_slots,
                "memo": data.memo,
                "dispense_date": data.dispense_date,
                "days_total": data.days_total,
            }
        )
        return MedicationResponse(item=repo.update(new))


def delete_medication(repo: MedicationsRepository, user_id: str, med_id: int) -> MedicationDeleteResponse:
    """약 한 건을 지운다."""
    with _add_lock:
        _own_or_404(repo, user_id, med_id)
        repo.delete(user_id, med_id)
        return MedicationDeleteResponse(deleted_id=med_id)


_DAY_RE = re.compile(r"^\d{8}$")


def _clean_day(day: str) -> str:
    """YYYYMMDD 8자리 실제 날짜만 받는다 (일자 삭제용)."""
    digits = "".join(ch for ch in (day or "") if ch.isdigit())
    if not _DAY_RE.match(digits):
        raise AppError("INVALID_REQUEST", "날짜는 YYYYMMDD 8자리여야 합니다.", 422)
    try:
        datetime(int(digits[:4]), int(digits[4:6]), int(digits[6:8]))
    except ValueError:
        raise AppError("INVALID_REQUEST", "없는 날짜입니다.", 422)
    return digits


def delete_by_date(
    meds_repo: MedicationsRepository,
    visits_repo: CareVisitsRepository,
    memos_repo: DateMemosRepository,
    user_id: str,
    day: str,
) -> MedicationDateDeleteResponse:
    """그날 약·진찰·메모를 지운다. 남의 자료는 건드리지 않음."""
    date_key = _clean_day(day)
    with _add_lock:
        deleted_meds = meds_repo.delete_by_date(user_id, date_key)
        deleted_visits = visits_repo.delete_by_date(user_id, date_key)
        deleted_memo = memos_repo.delete(user_id, date_key)
    return MedicationDateDeleteResponse(
        deleted_meds=deleted_meds,
        deleted_visits=deleted_visits,
        deleted_memo=bool(deleted_memo),
    )


# 해시 입력 순서 (고정). 11컬럼을 공백 정리해 합친다.
_HASH_FIELDS = (
    "dispense_date",
    "prescriber",
    "dispenser",
    "product_name",
    "efficacy_class",
    "ingredient_text",
    "item_code",
    "unit",
    "dose_once",
    "doses_daily",
    "days_total",
)


def _norm_cell(value: object) -> str:
    """칸 하나를 공백 정리 + NFC 정규화한다 (해시·정체성 비교의 공통 기준)."""
    # NFC 정규화: 자모 분리형(NFD)으로 보내도 같은 행으로 본다
    return unicodedata.normalize("NFC", " ".join(str(value or "").split()))


def row_hash(values: dict) -> str:
    """한 행 11컬럼을 하나의 문자열로 합쳐 해시한다 (중복 감지용)."""
    joined = "|".join(_norm_cell(values.get(f, "")) for f in _HASH_FIELDS)
    return hashlib.sha256(joined.encode("utf-8")).hexdigest()


# 기관·출처를 뺀 약 식별값. 처방 행과 조제 행은 기관만 다르고 약이 같으면 같은 복약으로 본다.
_DOSE_IDENTITY_FIELDS = (
    "dispense_date",
    "product_name",
    "ingredient_text",
    "dose_once",
    "doses_daily",
    "days_total",
)


def _dose_identity(values: dict) -> tuple[str, ...]:
    """같은 복약인지 가리는 값 (날짜·약품·성분·용량·일수)."""
    return tuple(_norm_cell(values.get(f, "")) for f in _DOSE_IDENTITY_FIELDS)


def _neutralize_formula(value: str) -> str:
    """엑셀 수식 삽입(CSV 인젝션) 방지. =,+,-,@로 시작하면 '를 붙여 텍스트로 만든다."""
    if value.lstrip()[:1] in ("=", "+", "-", "@"):
        return "'" + value
    return value


def _base_product_name(product_name: str) -> str:
    """PDF 약품명에서 규격 괄호를 뗀 기본 이름 (예: 무코스타정(레바미피드)_(0.1g/1정) → 무코스타정)."""
    base = product_name.split("(", 1)[0].strip()
    return base or product_name


def _resolve_drug(client: PublicDataClient, product_name: str, ingredient_text: str) -> DrugDetail | None:
    """원본 제품명을 약 DB와 맞춘다. 이름 정확히 → 규격 뗀 기본 이름 → 이름 포함 → 성분 단독 순서. 못 찾으면 None."""
    candidates = client.search_drugs("human", product_name)
    for drug in candidates:
        if drug.product_name == product_name:
            return drug
    base = _base_product_name(product_name)
    if base != product_name:
        base_hits = client.search_drugs("human", base)
        for drug in base_hits:
            if drug.product_name == base:
                return drug
        candidates = candidates + [d for d in base_hits if d not in candidates]
    for drug in candidates:
        if product_name in drug.product_name or drug.product_name in product_name:
            return drug
    if ingredient_text:
        by_ingredient = [
            d
            for d in client.search_drugs("human", "")
            if any(ingredient_text in ing or ing in ingredient_text for ing in d.ingredients)
        ]
        if len(by_ingredient) == 1:
            return by_ingredient[0]
    return None


def import_medications(
    repo: MedicationsRepository,
    client: PublicDataClient,
    user_id: str,
    data: MedicationImportRequest,
) -> MedicationImportResponse:
    """편집된 행을 저장한다. 같은 해시는 한 번만, 빈 제품명은 건너뛴다."""
    if not data.rows:
        raise AppError("INVALID_REQUEST", "저장할 행이 없습니다.", 422)
    items, skipped, duplicates = _import_value_rows(
        repo, client, user_id, [row.model_dump() for row in data.rows], [""] * len(data.rows)
    )
    return MedicationImportResponse(items=items, skipped=skipped, duplicates=duplicates)


def _import_value_rows(
    repo: MedicationsRepository,
    client: PublicDataClient,
    user_id: str,
    values_list: list[dict],
    origins: list[str],
) -> tuple[list[Medication], list[int], list[str]]:
    """11컬럼 값 목록을 저장한다. 같은 약(날짜·약품·용량·일수)은 한 번만, 빈 제품명은 건너뛴다."""
    items: list[Medication] = []
    skipped: list[int] = []
    duplicates: list[str] = []
    seen: set[str] = set()
    seen_identities: set[tuple[str, ...]] = set()
    with _add_lock:
        existing_rows = repo.list(user_id)
        existing = {m.row_hash for m in existing_rows if m.row_hash}
        # 기관·출처가 달라도 같은 약이면 중복으로 본다 (엑셀→PDF 다시 올리기, 직접 등록 뒤 가져오기)
        existing_identities = {_dose_identity(m.model_dump()) for m in existing_rows}
        for index, (values, origin) in enumerate(zip(values_list, origins), start=1):
            if not values["product_name"].strip():
                skipped.append(index)
                continue
            digest = row_hash(values)
            identity = _dose_identity(values)
            if digest in existing or digest in seen or identity in existing_identities or identity in seen_identities:
                duplicates.append(_neutralize_formula(values["product_name"].strip())[:200])
                continue
            seen.add(digest)
            seen_identities.add(identity)
            drug = _resolve_drug(client, values["product_name"].strip(), values["ingredient_text"].strip())
            # 원본 컬럼은 그대로 두고, 표시용 이름의 수식만 무력화한다
            stored_name = values["product_name"].strip()[:300]
            display_name = _neutralize_formula(values["product_name"].strip())[:300]
            items.append(
                repo.add(
                    Medication(
                        id=repo.next_id(),
                        user_id=user_id,
                        drug_id=drug.id if drug else None,
                        origin=origin,
                        drug_name=drug.product_name if drug else display_name,
                        time_slots=[],
                        memo=None,
                        dispense_date=values["dispense_date"].strip(),
                        prescriber=values["prescriber"].strip(),
                        dispenser=values["dispenser"].strip(),
                        product_name=stored_name,
                        efficacy_class=values["efficacy_class"].strip(),
                        ingredient_text=values["ingredient_text"].strip(),
                        item_code=values["item_code"].strip(),
                        unit=values["unit"].strip(),
                        dose_once=values["dose_once"].strip(),
                        doses_daily=values["doses_daily"].strip(),
                        days_total=values["days_total"].strip(),
                        row_hash=digest,
                        created_at=datetime.now(timezone.utc),
                    )
                )
            )
    return items, skipped, duplicates


def import_pdf_doses(
    repo: MedicationsRepository,
    client: PublicDataClient,
    user_id: str,
    rows: list[MedicationImportPdfRow],
) -> tuple[list[Medication], list[int], list[str]]:
    """PDF 처방조제정보 행을 11컬럼 값으로 바꿔 저장한다. 약국 행은 조제기관에, 병원 행은 처방기관에 둔다."""
    values_list: list[dict] = []
    origins: list[str] = []
    for row in rows:
        values = {f: "" for f in _HASH_FIELDS}
        values.update(
            dispense_date=row.dispense_date.strip(),
            product_name=row.product_name.strip(),
            ingredient_text=row.ingredient_text.strip(),
            dose_once=row.dose_once.strip(),
            doses_daily=row.doses_daily.strip(),
            days_total=row.days_total.strip(),
        )
        institution = row.institution.strip()
        # 약국에서 지은 약은 조제기관에, 병·의원에서 처방한 약은 처방기관에 둔다
        if "약국" in institution or "조제" in row.origin:
            values["dispenser"] = institution
        else:
            values["prescriber"] = institution
        values_list.append(values)
        origins.append(row.origin.strip())
    if not values_list:
        raise AppError("INVALID_REQUEST", "저장할 행이 없습니다.", 422)
    # 같은 약의 처방 행·조제 행은 하나로 합친다 (기관만 다르고 약·용량·일수가 같으면 같은 복약)
    order: list[tuple[str, ...]] = []
    groups: dict[tuple[str, ...], dict] = {}
    for values, origin in zip(values_list, origins):
        key = _dose_identity(values)
        group = groups.get(key)
        if group is None:
            groups[key] = {"values": values, "origins": [origin] if origin else [], "count": 1}
            order.append(key)
            continue
        target = group["values"]
        if not target["prescriber"] and values["prescriber"]:
            target["prescriber"] = values["prescriber"]
        if not target["dispenser"] and values["dispenser"]:
            target["dispenser"] = values["dispenser"]
        if origin and origin not in group["origins"]:
            group["origins"].append(origin)
        group["count"] += 1
    merged_values = [groups[key]["values"] for key in order]
    # 출처는 합쳐서 남긴다 (예: 외래·처방조제). DB 칸(String(20))을 넘지 않게 자른다
    merged_origins = ["·".join(groups[key]["origins"])[:20] for key in order]
    items, skipped, duplicates = _import_value_rows(repo, client, user_id, merged_values, merged_origins)
    # 합쳐져서 저장된 행은 결과에 밝혀 미리보기 행 수와 맞춘다 (이미 있던 약은 기존 중복 안내만 둔다)
    saved = {m.row_hash for m in items if m.row_hash}
    for key in order:
        if groups[key]["count"] > 1 and row_hash(groups[key]["values"]) in saved:
            name = _neutralize_formula(groups[key]["values"]["product_name"].strip())[:180]
            duplicates.append(f"{name} (처방·조제 합침)")
    return items, skipped, duplicates

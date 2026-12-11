"""F01 개인 복약 정보. 저장소는 인자로 받아 FastAPI·DB와 분리한다."""

import hashlib
import re
import threading
import unicodedata
from datetime import datetime, timezone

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

# id 발급→저장을 한 번에 묶는다 (메모리 저장소용. 실DB는 시퀀스·제약이 담당).
_add_lock = threading.Lock()


def list_medications(repo: MedicationsRepository, profile_id: str) -> MedicationListResponse:
    return MedicationListResponse(profile_id=profile_id, items=repo.list(profile_id))


def add_medication(repo: MedicationsRepository, client: PublicDataClient, profile_id: str, data: MedicationCreate) -> MedicationResponse:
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
            profile_id=profile_id,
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


def _own_or_404(repo: MedicationsRepository, profile_id: str, med_id: int) -> Medication:
    """내 약이 아니면 404 (남의 약 id를 찍어도 없는 것으로 나온다)."""
    med = repo.get(profile_id, med_id)
    if med is None:
        raise NotFoundError(f"약을 찾을 수 없습니다: {med_id}")
    return med


def update_medication(
    repo: MedicationsRepository, client: PublicDataClient, profile_id: str, med_id: int, data: MedicationCreate
) -> MedicationResponse:
    """약 한 건을 고친다. 이름 규칙은 등록과 같다 (직접 입력은 그대로, 카탈로그는 DB 이름)."""
    with _add_lock:
        old = _own_or_404(repo, profile_id, med_id)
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


def delete_medication(repo: MedicationsRepository, profile_id: str, med_id: int) -> MedicationDeleteResponse:
    """약 한 건을 지운다."""
    with _add_lock:
        _own_or_404(repo, profile_id, med_id)
        repo.delete(profile_id, med_id)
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
    profile_id: str,
    day: str,
) -> MedicationDateDeleteResponse:
    """그날 약·진찰·메모를 지운다. 남의 자료는 건드리지 않음."""
    date_key = _clean_day(day)
    with _add_lock:
        deleted_meds = meds_repo.delete_by_date(profile_id, date_key)
        deleted_visits = visits_repo.delete_by_date(profile_id, date_key)
        deleted_memo = memos_repo.delete(profile_id, date_key)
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


def row_hash(values: dict) -> str:
    """한 행 11컬럼을 하나의 문자열로 합쳐 해시한다 (중복 감지용)."""
    # NFC 정규화: 자모 분리형(NFD)으로 보내도 같은 행으로 본다
    joined = "|".join(
        unicodedata.normalize("NFC", " ".join(str(values.get(f, "")).split())) for f in _HASH_FIELDS
    )
    return hashlib.sha256(joined.encode("utf-8")).hexdigest()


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
    profile_id: str,
    data: MedicationImportRequest,
) -> MedicationImportResponse:
    """편집된 행을 저장한다. 같은 해시는 한 번만, 빈 제품명은 건너뛴다."""
    if not data.rows:
        raise AppError("INVALID_REQUEST", "저장할 행이 없습니다.", 422)
    items, skipped, duplicates = _import_value_rows(
        repo, client, profile_id, [row.model_dump() for row in data.rows], [""] * len(data.rows)
    )
    return MedicationImportResponse(items=items, skipped=skipped, duplicates=duplicates)


def _import_value_rows(
    repo: MedicationsRepository,
    client: PublicDataClient,
    profile_id: str,
    values_list: list[dict],
    origins: list[str],
) -> tuple[list[Medication], list[int], list[str]]:
    """11컬럼 값 목록을 저장한다. 같은 해시는 한 번만, 빈 제품명은 건너뛴다."""
    items: list[Medication] = []
    skipped: list[int] = []
    duplicates: list[str] = []
    seen: set[str] = set()
    with _add_lock:
        existing = {m.row_hash for m in repo.list(profile_id) if m.row_hash}
        for index, (values, origin) in enumerate(zip(values_list, origins), start=1):
            if not values["product_name"].strip():
                skipped.append(index)
                continue
            digest = row_hash(values)
            if digest in existing or digest in seen:
                duplicates.append(_neutralize_formula(values["product_name"].strip())[:200])
                continue
            seen.add(digest)
            drug = _resolve_drug(client, values["product_name"].strip(), values["ingredient_text"].strip())
            # 원본 컬럼은 그대로 두고, 표시용 이름의 수식만 무력화한다
            stored_name = values["product_name"].strip()[:300]
            display_name = _neutralize_formula(values["product_name"].strip())[:300]
            items.append(
                repo.add(
                    Medication(
                        id=repo.next_id(),
                        profile_id=profile_id,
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
    profile_id: str,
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
    return _import_value_rows(repo, client, profile_id, values_list, origins)

"""F01 개인 복약 정보. 저장소는 인자로 받아 FastAPI·DB와 분리한다."""

import hashlib
import threading
import unicodedata
from datetime import datetime, timezone

from app.core.exceptions import AppError, NotFoundError
from app.providers.public_data.base import PublicDataClient
from app.repositories.medications import MedicationsRepository
from app.schemas.drugs import DrugDetail
from app.schemas.medications import (
    Medication,
    MedicationCreate,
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
            drug_name=drug_name,
            product_name=data.product_name,
            time_slots=data.time_slots,
            memo=data.memo,
            dispense_date=data.dispense_date,
            days_total=data.days_total,
            created_at=datetime.now(timezone.utc),
        )
        return MedicationResponse(item=repo.add(med))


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


def _resolve_drug(client: PublicDataClient, product_name: str, ingredient_text: str) -> DrugDetail | None:
    """원본 제품명을 약 DB와 맞춘다. 이름 정확히 → 이름 포함 → 성분 단독 순서. 못 찾으면 None."""
    candidates = client.search_drugs("human", product_name)
    for drug in candidates:
        if drug.product_name == product_name:
            return drug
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
    items: list[Medication] = []
    skipped: list[int] = []
    duplicates: list[str] = []
    seen: set[str] = set()
    with _add_lock:
        existing = {m.row_hash for m in repo.list(profile_id) if m.row_hash}
        for index, row in enumerate(data.rows, start=1):
            values = row.model_dump()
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
    return MedicationImportResponse(items=items, skipped=skipped, duplicates=duplicates)

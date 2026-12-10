"""F02 사람 / F03 동물 / F04 건강기능식품 약 정보 조회."""

from app.core.exceptions import NotFoundError
from app.repositories.drugs import DrugsRepository
from collections.abc import Callable

from app.schemas.drugs import ComboTaboo, ComboTabooResponse, DrugDetailResponse, DrugKind, DrugListResponse, DrugSummary

# (약 번호, 품목기준코드) → (상대 성분별로 묶은 병용금기, 전체 건수, 일부만 받았는지)
ComboTabooFetcher = Callable[[int, str], tuple[list[dict], int, bool]]
COMBO_TABOO_SOURCE = "식약처 DUR 병용금기"


def search_drugs(client: DrugsRepository, kind: DrugKind, query: str) -> DrugListResponse:
    items = [DrugSummary.model_validate(d.model_dump()) for d in client.search_drugs(kind, query)]
    return DrugListResponse(kind=kind, query=query, total=len(items), items=items)


def get_drug_detail(client: DrugsRepository, kind: DrugKind, drug_id: int) -> DrugDetailResponse:
    drug = client.get_drug(drug_id)
    if drug is None or drug.kind != kind:
        raise NotFoundError(f"약을 찾을 수 없습니다: {drug_id}")
    return DrugDetailResponse(item=drug)


def get_combo_taboos(client: DrugsRepository, fetch: ComboTabooFetcher, drug_id: int) -> ComboTabooResponse:
    """사람 약 하나의 병용금기(함께 먹으면 안 되는 성분)를 공공 API에서 찾는다."""
    drug = client.get_drug(drug_id)
    if drug is None or drug.kind != "human":
        raise NotFoundError(f"약을 찾을 수 없습니다: {drug_id}")
    if not drug.item_code:
        items, total, truncated = [], 0, False
    else:
        items, total, truncated = fetch(drug_id, drug.item_code)
    return ComboTabooResponse(
        drug_id=drug_id,
        item_code=drug.item_code,
        source=COMBO_TABOO_SOURCE,
        total_rows=total,
        truncated=truncated,
        items=[ComboTaboo(**g) for g in items],
    )

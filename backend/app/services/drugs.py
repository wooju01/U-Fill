"""F02 사람 / F03 동물 / F04 건강기능식품 약 정보 조회."""

from app.core.exceptions import NotFoundError
from app.repositories.drugs import DrugsRepository
from collections.abc import Callable

from app.schemas.drugs import (
    ComboTaboo,
    ComboTabooResponse,
    DrugDetailResponse,
    DrugIdsResponse,
    DrugResolveResponse,
    DrugKind,
    DrugListResponse,
    DrugSummary,
)

# (약 번호, 품목기준코드) → (상대 성분별로 묶은 병용금기, 전체 건수, 일부만 받았는지)
ComboTabooFetcher = Callable[[int, str], tuple[list[dict], int, bool]]
COMBO_TABOO_SOURCE = "식약처 DUR 병용금기"


def search_drugs(client: DrugsRepository, kind: DrugKind, query: str) -> DrugListResponse:
    items = [DrugSummary.model_validate(d.model_dump()) for d in client.search_drugs(kind, query)]
    return DrugListResponse(kind=kind, query=query, total=len(items), items=items)


def find_drug_ids(client: DrugsRepository, kind: DrugKind, names: list[str]) -> DrugIdsResponse:
    """약 이름 → 약 번호 (약 봉투 화면에서 이름을 누르면 상세 화면을 열려고). 못 찾은 이름은 빠진다."""
    names = list(dict.fromkeys(n.strip() for n in names if n and n.strip()))
    return DrugIdsResponse(ids=client.ids_by_names(kind, names) if names else {})


def base_drug_name(name: str) -> str:
    """내 약 이름에서 규격·성분 괄호를 뗀 기본 이름 (예: 무코스타정(레바미피드)_(0.1g/1정) → 무코스타정)."""
    base = name.split("(", 1)[0].strip().rstrip("_").strip()
    return base or name.strip()


def resolve_drug_id(
    client: DrugsRepository, name: str, lookup: Callable[[list[str]], None] | None
) -> DrugResolveResponse:
    """사람 약 이름 하나 → 약 번호. 우리 약 데이터에서 먼저 찾고(제품명 일치·괄호와 띄어쓰기를 뺀 이름 일치),
    없으면 기본 이름으로 공공 API(약 봉투와 같은 순서: 의약품 제품 허가정보 → DUR → e약은요)를 불러 저장한 뒤 다시 찾는다.
    비슷한 이름은 찾지 않는다 (다른 약으로 잘못 이어지지 않게)."""
    name = name.strip()
    base = base_drug_name(name)
    names = list(dict.fromkeys([name, base]))

    def find() -> int | None:
        ids = client.ids_by_names("human", names)
        return next((ids[n] for n in names if n in ids), None)

    if (found := find()) is not None:
        return DrugResolveResponse(id=found)
    if lookup is None or len(base) < 2:
        return DrugResolveResponse(id=None)
    lookup([base])
    return DrugResolveResponse(id=find(), fetched=True)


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

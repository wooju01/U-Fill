"""F02 사람 약 정보 조회."""

from fastapi import APIRouter, Depends, Query

from app.dependencies import combo_taboo_dep, drugs_repo_dep, envelope_lookup_dep
from app.repositories.drugs import DrugsRepository
from app.schemas.drugs import ComboTabooResponse, DrugDetailResponse, DrugIdsRequest, DrugIdsResponse, DrugListResponse, DrugResolveRequest, DrugResolveResponse
from app.services import drugs as service

router = APIRouter(prefix="/api/v1/drugs/human", tags=["F02 사람 약"])


@router.get("", response_model=DrugListResponse)
def search(
    q: str = Query("", max_length=100, description="제품명 검색어 (비우면 전체)"),
    client: DrugsRepository = Depends(drugs_repo_dep),
) -> DrugListResponse:
    return service.search_drugs(client, "human", q)


@router.post("/ids", response_model=DrugIdsResponse)
def ids(body: DrugIdsRequest, client: DrugsRepository = Depends(drugs_repo_dep)) -> DrugIdsResponse:
    """약 이름 → 약 번호. 약 봉투 화면에서 약 이름을 누르면 상세 화면을 새 탭으로 연다."""
    return service.find_drug_ids(client, "human", body.names)


@router.post("/resolve", response_model=DrugResolveResponse)
def resolve(
    body: DrugResolveRequest,
    client: DrugsRepository = Depends(drugs_repo_dep),
    lookup=Depends(envelope_lookup_dep),
) -> DrugResolveResponse:
    """약 이름 하나 → 약 번호. 내 정보 화면에서 이름을 누르면 상세 화면으로 간다.
    우리 약 데이터에 없으면 공공 API에서 찾아 저장한 뒤 번호를 준다 (최대 60초, 못 찾으면 id 없음)."""
    return service.resolve_drug_id(client, body.name, lookup)


@router.get("/{drug_id}", response_model=DrugDetailResponse)
def detail(drug_id: int, client: DrugsRepository = Depends(drugs_repo_dep)) -> DrugDetailResponse:
    return service.get_drug_detail(client, "human", drug_id)


@router.get("/{drug_id}/combo-taboos", response_model=ComboTabooResponse)
def combo_taboos(
    drug_id: int,
    client: DrugsRepository = Depends(drugs_repo_dep),
    fetch=Depends(combo_taboo_dep),
) -> ComboTabooResponse:
    """병용금기: 이 약과 함께 먹으면 안 되는 성분 (식약처 DUR 실시간 조회, 하루 기억)."""
    return service.get_combo_taboos(client, fetch, drug_id)

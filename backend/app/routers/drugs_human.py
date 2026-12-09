"""F02 사람 약 정보 조회."""

from fastapi import APIRouter, Depends, Query

from app.dependencies import drugs_repo_dep
from app.repositories.drugs import DrugsRepository
from app.schemas.drugs import DrugDetailResponse, DrugListResponse
from app.services import drugs as service

router = APIRouter(prefix="/api/v1/drugs/human", tags=["F02 사람 약"])


@router.get("", response_model=DrugListResponse)
def search(
    q: str = Query("", max_length=100, description="제품명 검색어 (비우면 전체)"),
    client: DrugsRepository = Depends(drugs_repo_dep),
) -> DrugListResponse:
    return service.search_drugs(client, "human", q)


@router.get("/{drug_id}", response_model=DrugDetailResponse)
def detail(drug_id: int, client: DrugsRepository = Depends(drugs_repo_dep)) -> DrugDetailResponse:
    return service.get_drug_detail(client, "human", drug_id)

"""F04 건강기능식품 정보 조회."""

from fastapi import APIRouter, Depends, Query

from app.dependencies import public_data_dep
from app.providers.public_data.base import PublicDataClient
from app.schemas.drugs import DrugDetailResponse, DrugListResponse
from app.services import drugs as service

router = APIRouter(prefix="/api/v1/supplements", tags=["F04 건강기능식품"])


@router.get("", response_model=DrugListResponse)
def search(
    q: str = Query("", max_length=100, description="제품명 검색어 (비우면 전체)"),
    client: PublicDataClient = Depends(public_data_dep),
) -> DrugListResponse:
    return service.search_drugs(client, "supplement", q)


@router.get("/{drug_id}", response_model=DrugDetailResponse)
def detail(drug_id: int, client: PublicDataClient = Depends(public_data_dep)) -> DrugDetailResponse:
    return service.get_drug_detail(client, "supplement", drug_id)

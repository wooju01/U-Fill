"""F10 약·음식 관련 주의 정보."""

from fastapi import APIRouter, Depends, Query

from app.dependencies import drugs_repo_dep
from app.repositories.drugs import DrugsRepository
from app.schemas.foods import FoodsResponse
from app.services import foods as service

router = APIRouter(prefix="/api/v1/foods", tags=["F10 약·음식 주의"])


@router.get("", response_model=FoodsResponse)
def foods(drug_id: int = Query(...), client: DrugsRepository = Depends(drugs_repo_dep)) -> FoodsResponse:
    return service.get_food_cautions(client, drug_id)

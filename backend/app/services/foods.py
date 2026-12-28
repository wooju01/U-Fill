"""F10 약·음식 주의 정보."""

from app.core.exceptions import NotFoundError
from app.repositories.drugs import DrugsRepository
from app.schemas.foods import FoodsResponse


def get_food_cautions(client: DrugsRepository, drug_id: int) -> FoodsResponse:
    if client.get_drug(drug_id) is None:
        raise NotFoundError(f"약을 찾을 수 없습니다: {drug_id}")
    return FoodsResponse(drug_id=drug_id, items=client.get_food_cautions(drug_id))

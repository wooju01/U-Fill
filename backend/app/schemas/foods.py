"""F10 약·음식 주의 정보 모델."""

from pydantic import BaseModel

from app.schemas.common import ApiResponse


class FoodCaution(BaseModel):
    food: str
    caution: str
    source: str


class FoodsResponse(ApiResponse):
    drug_id: int
    items: list[FoodCaution]

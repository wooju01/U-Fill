"""F08 병용금기 / F09 효능군 중복 모델 (같은 응답)."""

from pydantic import BaseModel, Field

from app.schemas.common import ApiResponse


class InteractionRequest(BaseModel):
    drug_ids: list[int] = Field(min_length=2, max_length=20)


class ContraindicationWarning(BaseModel):
    drug_a: str
    drug_b: str
    ingredient_a: str
    ingredient_b: str
    description: str
    source: str


class DuplicateWarning(BaseModel):
    efficacy_group: str
    drugs: list[str]
    description: str
    source: str


class InteractionResponse(ApiResponse):
    contraindications: list[ContraindicationWarning]  # F08
    duplicates: list[DuplicateWarning]  # F09
    explanation: str

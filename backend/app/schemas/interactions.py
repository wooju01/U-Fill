"""F08 병용금기 / F09 효능군 중복 / 같은 성분 중복 모델 (같은 응답)."""

from pydantic import BaseModel, Field

from app.schemas.common import ApiResponse


class InteractionRequest(BaseModel):
    drug_ids: list[int] = Field(min_length=2, max_length=20)
    # false면 AI 설명 문장 없이 판정 결과만 바로 준다 (약 검색 화면의 조합확인 목록)
    explain: bool = True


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


class SameIngredientWarning(BaseModel):
    ingredient: str  # 비교용 기본 이름 ('리바록사반(미분화)' → '리바록사반')
    drugs: list[str]
    description: str
    source: str


class InteractionResponse(ApiResponse):
    contraindications: list[ContraindicationWarning]  # F08
    duplicates: list[DuplicateWarning]  # F09
    # 같은 성분이 든 약 (자렐토정10 + 자렐토정15, 게보린 + 타이레놀 등). DUR 결과와 상관없이 성분으로 판정
    same_ingredients: list[SameIngredientWarning] = []
    # 식약처 DUR로 확인하지 못한 약 (품목기준코드 없음·동물용 약·조회 실패 등). 경고가 없어도 이 약들은 확인 전
    unchecked: list[str] = []
    explanation: str

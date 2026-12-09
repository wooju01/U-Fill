"""약 정보 (F02 사람 / F03 동물 / F04 건강기능식품 / 식물 확장) 모델."""

from datetime import date
from typing import Literal

from pydantic import BaseModel

from app.schemas.common import ApiResponse

DrugKind = Literal["human", "animal", "supplement", "plant"]
SectionType = Literal["효능", "사용법", "주의사항", "상호작용", "부작용", "보관법", "허가정보"]


class DrugSection(BaseModel):
    section_type: SectionType
    body: str
    source: str


class DrugSummary(BaseModel):
    id: int
    kind: DrugKind
    product_name: str
    company_name: str | None = None
    item_code: str | None = None
    image_url: str | None = None
    etc_otc: str | None = None  # 전문의약품 / 일반의약품
    permit_status: str | None = None  # 동물용 약: 2023 허가 목록에 있음 / 없음(허가 취소 가능성)
    # 성분·효능군은 DUR 판정에 쓰인다 (공공 API에서 받아오는 값)
    ingredients: list[str] = []
    efficacy_group: str | None = None


class DrugDetail(DrugSummary):
    sections: list[DrugSection] = []
    source: str
    updated_at: date


class DrugListResponse(ApiResponse):
    kind: DrugKind
    query: str
    total: int
    items: list[DrugSummary]


class DrugDetailResponse(ApiResponse):
    item: DrugDetail

"""약 정보 (F02 사람 / F03 동물 / F04 건강기능식품 / 식물 확장) 모델."""

from datetime import date
from typing import Literal

from pydantic import BaseModel, Field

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
    narcotic_kind: str | None = None  # 마약류 구분 ('향정' 등, ''이면 마약류 아님, None이면 모름)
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


class ComboTaboo(BaseModel):
    """함께 먹으면 안 되는 상대 성분 하나 (DUR 병용금기)."""

    ingredient: str
    ingredient_en: str | None = None
    reason: str  # 금기 사유 (예: QT연장)
    products: list[str]  # 이 성분이 든 제품 이름


class ComboTabooResponse(ApiResponse):
    drug_id: int
    item_code: str | None
    source: str
    total_rows: int  # API의 전체 건수 (상대 제품 기준)
    truncated: bool  # 건수가 많아 일부 페이지만 받았는지
    items: list[ComboTaboo]


class DrugIdsRequest(BaseModel):
    """약 이름 → 약 번호 찾기 (약 봉투 화면에서 이름을 누르면 상세 화면을 열려고)."""

    names: list[str] = Field(min_length=1, max_length=100)


class DrugIdsResponse(ApiResponse):
    # 찾은 이름만 들어 있다 (못 찾은 이름은 빠짐)
    ids: dict[str, int]


class DrugResolveRequest(BaseModel):
    """약 이름 하나 → 약 번호 (내 정보 화면에서 이름을 누르면 상세 화면으로 가려고). 없으면 공공 API에서 찾아 저장."""

    name: str = Field(min_length=1, max_length=300)


class DrugResolveResponse(ApiResponse):
    # 못 찾으면 None
    id: int | None = None
    # 우리 약 데이터에 없어서 공공 API를 불렀는지
    fetched: bool = False

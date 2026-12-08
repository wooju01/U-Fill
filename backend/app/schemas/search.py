"""F06 통합 검색 모델."""

from pydantic import BaseModel

from app.schemas.common import ApiResponse
from app.schemas.drugs import DrugKind, SectionType


class SearchHit(BaseModel):
    drug_id: int
    kind: DrugKind
    product_name: str
    section_type: SectionType
    snippet: str
    score: float
    source: str


class SearchResponse(ApiResponse):
    query: str
    # AI가 검색 결과를 바탕으로 만든 설명 문장
    answer: str
    hits: list[SearchHit]

"""F06 통합 검색 모델."""

from typing import Literal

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
    # name: 제품명이 검색어와 일치(오타 허용) / semantic: 임베딩 의미 검색 / word: 효능 글에 그 말이 그대로 적혀 있음
    match: Literal["name", "semantic", "word"] = "semantic"
    permit_status: str | None = None  # 동물용 약: 2023 허가 목록에 있음 / 없음


class SearchResponse(ApiResponse):
    query: str
    # AI가 검색 결과를 바탕으로 만든 설명 문장
    answer: str
    hits: list[SearchHit]

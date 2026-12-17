"""공공데이터 API 인터페이스.

실제 구현 시 아래 API를 감싼다 (공공데이터포털, DATA_GO_KR_API_KEY 사용):
- e약은요 (의약품개요정보)           → 사람 약 (F02)
- 의약품 낱알식별 정보                → 약 모양 확인 (추후)
- 동물용의약품 정보                   → 동물용 약 (F03)
- 건강기능식품 정보                   → 건강기능식품 (F04)
- DUR 품목정보 (병용금기, 효능군중복) → 조합 경고 (F08, F09)
"""

from abc import ABC, abstractmethod

from app.rules.interaction_rules import InteractionRule
from app.schemas.drugs import DrugDetail, DrugKind
from app.schemas.foods import FoodCaution


class PublicDataClient(ABC):
    @abstractmethod
    def search_drugs(self, kind: DrugKind, query: str) -> list[DrugDetail]:
        """종류별 약 검색. query가 비면 전체."""

    @abstractmethod
    def get_drug(self, drug_id: int) -> DrugDetail | None:
        """id로 약 하나 조회. 없으면 None."""

    @abstractmethod
    def get_food_cautions(self, drug_id: int) -> list[FoodCaution]:
        """약·음식 주의 정보 (F10)."""

    @abstractmethod
    def get_dur_rules(self) -> list[InteractionRule]:
        """DUR 병용금기·효능군중복 규칙."""

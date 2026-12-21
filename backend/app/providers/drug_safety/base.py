"""복용 주의 판정에 쓸 자료: 약마다 성분 양·마약류 구분, 성분마다 하루 최대 용량·최대 투여기간."""

from dataclasses import dataclass
from typing import Protocol

from app.rules.intake_limits import Limit, Strength


class LookupPending(Exception):
    """아직 받지 못해 뒤에서 받는 중인 자료."""


@dataclass(frozen=True)
class DrugFact:
    item_code: str  # 품목기준코드
    product_name: str
    strengths: tuple[Strength, ...] = ()
    narcotic: str = ""  # '향정'·'마약'·'한외마약', 아니면 빈값
    # 이름만으로는 함량이 여러 가지라 하나로 정하지 못함 ('졸피드정' → 5mg·10mg). 성분·마약류만 쓴다
    strength_unknown: bool = False


class DrugSafetyProvider(Protocol):
    """조회 실패는 예외, 뒤에서 받는 중이면 LookupPending (services/drug_safety_store.py)."""

    def find(self, insurance_code: str, item_code: str, name: str) -> DrugFact | None:
        """보험코드 → 품목기준코드 → 제품명 순서로 찾는다. 없는 약이면 None, 조회 실패는 예외."""
        ...

    def limits(self) -> list[Limit]:
        """DUR 용량주의·투여기간주의 기준 전체. 조회 실패는 예외."""
        ...

    def combo_taboos(self, item_code: str) -> list[dict]:
        """병용금기 (상대 성분별). 우리 약 데이터에 없는 약에 쓴다. 조회 실패는 예외."""
        ...

    def efficacy_groups(self, item_code: str) -> list[str]:
        """DUR 효능군 이름들. 조회 실패는 예외."""
        ...

    def forget_failures(self) -> None:
        """실패로 기억한 조회를 다시 시도할 수 있게 한다."""
        ...

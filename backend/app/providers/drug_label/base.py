"""식약처 약 설명서 조회 인터페이스 (F07 AI 채팅 보충용). 실제 구현: mfds.py

우리 약 데이터에 근거가 없을 때 백과사전보다 먼저 쓴다. 식약처 공식 자료라 부작용·상호작용까지 항목별로 얻을 수 있다.
- e약은요(의약품개요정보): 일반의약품 위주. 항목이 나뉘어 있어 깔끔하다
- 의약품 제품 허가정보: 전문의약품까지 허가된 약 전부. 약 설명서의 "사용상의 주의사항" 전문
"""

from abc import ABC, abstractmethod
from collections.abc import Sequence
from dataclasses import dataclass, field
from datetime import date

# 항목 종류 (e약은요 기준). 허가정보도 이 이름으로 맞춘다
SECTION_TYPES = ("효능", "사용법", "주의사항", "상호작용", "부작용", "보관법")


@dataclass(frozen=True)
class LabelSection:
    section_type: str  # SECTION_TYPES 중 하나
    body: str


@dataclass(frozen=True)
class DrugLabel:
    product_name: str
    company_name: str
    source: str  # "식약처 e약은요" / "식약처 의약품 제품 허가정보"
    url: str  # 의약품안전나라 상세 화면
    sections: list[LabelSection] = field(default_factory=list)
    # 전문의약품인지 (허가정보의 ETC_OTC_CODE). 전문의약품은 스스로 끊으면 위험할 수 있다
    prescription: bool = False
    # DB 저장용 (채팅에서 찾은 약을 우리 약 데이터에 넣을 때). 품목기준코드가 없으면 저장하지 않는다
    item_code: str = ""
    image_url: str | None = None
    etc_otc: str = ""  # 전문의약품 / 일반의약품 (허가정보)
    # 마약류 구분 (허가정보 NARCOTIC_KIND_CODE, 실측: 스틸녹스정 '향정'). ''이면 마약류 아님, None이면 모름(e약은요·DUR)
    narcotic: str | None = None
    # 주성분 이름 (허가정보 MATERIAL_NAME·DUR 품목정보). e약은요에는 이 칸이 없어 비어 있다 (2026-12-18)
    ingredients: tuple[str, ...] = ()
    updated_at: date | None = None  # e약은요 수정일
    cancelled: str = ""  # 허가가 살아 있지 않으면 그 상태 ('취하'·'취소'·'유효기간만료', 허가정보만)
    cancelled_date: str | None = None  # 그 날짜 'YYYYMMDD'

    def section(self, section_type: str) -> str:
        """같은 종류 항목을 이어 붙인 글. 없으면 빈 글."""
        return "\n".join(s.body for s in self.sections if s.section_type == section_type)


class LabelList(list[DrugLabel]):
    """lookup 결과. failed면 식약처가 제때 답하지 않아 '없는 약'인지 알 수 없다 (채팅이 그 사실을 알린다)."""

    failed: bool = False


@dataclass(frozen=True)
class CancelledPermit:
    """허가가 살아 있지 않은 약 (허가정보의 CANCEL_NAME·CANCEL_DATE)."""

    product_name: str
    state: str  # '취하' / '취소' / '유효기간만료'
    date: str | None = None  # 'YYYYMMDD'


@dataclass
class PermitSearch:
    """허가정보를 제품명으로 찾은 결과: 허가가 살아 있는 약의 설명서 + 허가가 끝난 약의 이름."""

    labels: list[DrugLabel] = field(default_factory=list)
    cancelled: list[CancelledPermit] = field(default_factory=list)


@dataclass
class PermitReport:
    """약 봉투 공공 API 조회(envelope_lookup_dep)가 알게 된 허가 상태. 조회 함수의 report에 붙는다."""

    cancelled: list[CancelledPermit] = field(default_factory=list)
    answered: set[str] = field(default_factory=set)  # 허가정보가 제때 답한 검색어 (여기 없으면 '없는 약'이라고 말할 수 없다)
    timed_out: bool = False  # 시간이 모자라 다 찾아보지 못함 (이때도 '없는 약'이라고 말할 수 없다)


class DrugLabelProvider(ABC):
    @abstractmethod
    def lookup(self, query: str, max_results: int = 3, need: Sequence[str] = ()) -> list[DrugLabel]:
        """질문에서 약 이름을 뽑아 찾는다. 실패하거나 없으면 빈 목록 (채팅이 멈추지 않도록).

        need는 답에 필요한 항목('부작용' 등). 찾은 자료에 그 항목이 없으면 다음 자료에서 같은 약을 더 찾는다."""

    def find_by_efficacy(self, term: str, max_results: int = 100) -> list[DrugLabel]:
        """효능 문장에 term('졸음', '두통' 등)이 들어간 약 — 증상으로 약 찾기. 지원하지 않거나 실패하면 빈 목록."""
        return []

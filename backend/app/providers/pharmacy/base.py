"""약국·병원 정보 인터페이스 (F13 병원/약국 찾기).

병원도 같은 기관(국립중앙의료원)이 거의 같은 모양으로 주므로 약국과 같은 dataclass·인터페이스를 쓴다 (PlaceKind로 구분).

화면 요청은 mcp_client.py(MCP 클라이언트) → 약국 MCP 서버(app/mcp_servers/pharmacy.py) → nmc.py(국립중앙의료원 API) 또는 mock.py 순서로 간다.
시각은 'HHMM' 글자 그대로 둔다 (자정을 넘기면 '2500'처럼 24를 넘을 수 있음). 모르면 빈 글자.
"""

from abc import ABC, abstractmethod
from dataclasses import dataclass, field
from typing import Literal

PlaceKind = Literal["pharmacy", "hospital"]
PLACE_NAMES: dict[PlaceKind, str] = {"pharmacy": "약국", "hospital": "병원"}


@dataclass(frozen=True)
class Pharmacy:
    id: str  # 기관ID (hpid)
    name: str
    address: str
    tel: str
    lat: float
    lng: float
    open_time: str = ""  # 오늘 여는 시각 HHMM
    close_time: str = ""  # 오늘 닫는 시각 HHMM
    kind_name: str = ""  # 병원 종류 (의원·종합병원·치과의원 등), 약국은 빈 글자


@dataclass(frozen=True)
class DayHours:
    day: int  # 1=월 … 7=일, 8=공휴일
    open_time: str
    close_time: str


@dataclass(frozen=True)
class PharmacyDetail:
    id: str
    name: str
    address: str
    tel: str
    hours: list[DayHours] = field(default_factory=list)  # 자료가 있는 요일만
    departments: list[str] = field(default_factory=list)  # 진료과목 (병원만)


@dataclass(frozen=True)
class NearbyResult:
    items: list[Pharmacy]
    is_sample: bool = False  # 예시 데이터인지 (화면이 꼭 알려야 함)


@dataclass(frozen=True)
class DetailResult:
    item: PharmacyDetail | None  # 없는 약국이면 None
    is_sample: bool = False


class PharmacyKeyNotReady(Exception):
    """인증키가 없거나 이 서비스에 활용신청이 안 됨 → 예시 데이터로 대신한다."""


class PharmacySource(ABC):
    """MCP 서버 안에서 쓰는 약국(또는 병원) 자료 (국립중앙의료원 API 또는 예시 데이터)."""

    @abstractmethod
    def nearby(self, lat: float, lng: float, limit: int) -> list[Pharmacy]:
        """좌표에서 가까운 약국."""

    @abstractmethod
    def detail(self, pharmacy_id: str) -> PharmacyDetail | None:
        """약국 한 곳의 요일별 운영 시간. 없으면 None."""


class PharmacyFinder(ABC):
    """백엔드 서비스가 쓰는 약국(또는 병원) 찾기. 실제 구현은 MCP 클라이언트. 실패하면 AppError."""

    @abstractmethod
    def nearby(self, lat: float, lng: float, limit: int) -> NearbyResult:
        """좌표에서 가까운 약국."""

    @abstractmethod
    def detail(self, pharmacy_id: str) -> DetailResult:
        """약국 한 곳의 요일별 운영 시간."""

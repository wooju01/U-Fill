"""약국 정보 인터페이스 (F13 약국검색).

화면 요청은 mcp_client.py(MCP 클라이언트) → 약국 MCP 서버(app/mcp_servers/pharmacy.py) → nmc.py(국립중앙의료원 API) 또는 mock.py 순서로 간다.
시각은 'HHMM' 글자 그대로 둔다 (자정을 넘기면 '2500'처럼 24를 넘을 수 있음). 모르면 빈 글자.
"""

from abc import ABC, abstractmethod
from dataclasses import dataclass, field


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
    """MCP 서버 안에서 쓰는 약국 자료 (국립중앙의료원 API 또는 예시 데이터)."""

    @abstractmethod
    def nearby(self, lat: float, lng: float, limit: int) -> list[Pharmacy]:
        """좌표에서 가까운 약국."""

    @abstractmethod
    def detail(self, pharmacy_id: str) -> PharmacyDetail | None:
        """약국 한 곳의 요일별 운영 시간. 없으면 None."""


class PharmacyFinder(ABC):
    """백엔드 서비스가 쓰는 약국 찾기. 실제 구현은 MCP 클라이언트. 실패하면 AppError."""

    @abstractmethod
    def nearby(self, lat: float, lng: float, limit: int) -> NearbyResult:
        """좌표에서 가까운 약국."""

    @abstractmethod
    def detail(self, pharmacy_id: str) -> DetailResult:
        """약국 한 곳의 요일별 운영 시간."""

"""약국·병원 MCP 서버 — 국립중앙의료원 전국 약국 정보·병의원 찾기 API를 MCP 도구로 감싼다 (F13 약국/병원 찾기).

도구: search_nearby_pharmacies(lat, lng, limit) → {is_sample, items, error}  (조회하는 순간 문을 연 곳만)
      list_pharmacies_in_area(sido, sigungu)     → {is_sample, items, error}  (시·군·구 안 모든 곳 + 요일별 운영 시간)
      get_pharmacy_detail(place_id)             → {is_sample, item, error}
      search_nearby_hospitals·list_hospitals_in_area·get_hospital_detail — 병원, 모양은 위와 같음
- 인증키(약국 PHARMACY_API_KEY, 비우면 DATA_GO_KR_API_KEY / 병원 HOSPITAL_API_KEY, 비우면 약국 키)가 없거나 이 서비스에 활용신청이 안 됐으면 예시 데이터를 is_sample=true로 돌려준다.
  약국과 병원은 활용신청이 따로라 한쪽만 예시일 수 있다. MOCK_PHARMACY=true면 둘 다 늘 예시 데이터.
- 조회 실패(시간 초과 등)는 예시로 대신하지 않고 error({code, message, status})로 알린다.

실행: 백엔드가 필요할 때 stdio로 띄운다 (따로 켤 필요 없음).
직접 확인: cd backend && uv run python -m app.mcp_servers.pharmacy
설정은 backend/.env에서 읽는다.
"""

import logging
from collections.abc import Callable
from dataclasses import asdict
from datetime import datetime
from typing import Any

from mcp.server.mcpserver import MCPServer

from app.core.config import Settings
from app.core.exceptions import AppError
from app.providers.pharmacy.base import PharmacyKeyNotReady, PharmacySource, PlaceKind
from app.providers.pharmacy.mock import ID_PREFIX, MockPharmacySource
from app.providers.pharmacy.nmc import NmcPharmacySource
from app.rules.pharmacy_hours import KST

# 종류마다 (주변 찾기, 지역 목록, 한 곳 조회) 도구 이름
TOOL_NAMES: dict[PlaceKind, tuple[str, str, str]] = {
    "pharmacy": ("search_nearby_pharmacies", "list_pharmacies_in_area", "get_pharmacy_detail"),
    "hospital": ("search_nearby_hospitals", "list_hospitals_in_area", "get_hospital_detail"),
}
MAX_LIMIT = 1000


# 종류마다 (실제 자료 — None이면 늘 예시, 예시 자료)
Sources = dict[PlaceKind, tuple[PharmacySource | None, PharmacySource]]


def _run(
    sources: tuple[PharmacySource | None, PharmacySource], call: Callable[[PharmacySource], Any], only_sample: bool = False
) -> tuple[Any, bool, dict | None]:
    """(결과, 예시 여부, 오류)"""
    source, sample = sources
    if source is not None and not only_sample:
        try:
            return call(source), False, None
        except PharmacyKeyNotReady:
            pass  # 키가 준비되지 않음 → 예시로
        except AppError as e:
            return None, False, {"code": e.code, "message": e.message, "status": e.status}
    return call(sample), True, None


def create_server(sources: Sources) -> MCPServer:
    server = MCPServer(
        name="ufill-pharmacy",
        instructions="좌표 주변의 약국·병원과 요일별 운영 시간을 찾는다. is_sample이 true면 실제가 아닌 예시다.",
    )

    def nearby(kind: PlaceKind, lat: float, lng: float, limit: int) -> dict[str, Any]:
        limit = max(1, min(limit, MAX_LIMIT))
        items, is_sample, error = _run(sources[kind], lambda s: s.nearby(lat, lng, limit))
        return {"is_sample": is_sample, "items": [asdict(p) for p in items or []], "error": error}

    def in_area(kind: PlaceKind, sido: str, sigungu: str) -> dict[str, Any]:
        items, is_sample, error = _run(sources[kind], lambda s: s.in_area((sido.strip(), sigungu.strip())))
        return {"is_sample": is_sample, "items": [asdict(p) for p in items or []], "error": error}

    def detail(kind: PlaceKind, place_id: str) -> dict[str, Any]:
        item, is_sample, error = _run(sources[kind], lambda s: s.detail(place_id), only_sample=place_id.startswith(ID_PREFIX))
        return {"is_sample": is_sample, "item": asdict(item) if item else None, "error": error}

    pharmacy_nearby, pharmacy_area, pharmacy_detail = TOOL_NAMES["pharmacy"]
    hospital_nearby, hospital_area, hospital_detail = TOOL_NAMES["hospital"]

    @server.tool(
        name=pharmacy_nearby,
        description="위도(lat)·경도(lng)에서 가까운, 지금 문을 연 약국을 찾는다. 이름·주소·전화·좌표·오늘 운영 시간(HHMM)을 돌려준다.",
    )
    def search_nearby_pharmacies(lat: float, lng: float, limit: int = 30) -> dict[str, Any]:
        return nearby("pharmacy", lat, lng, limit)

    @server.tool(
        name=pharmacy_area,
        description="시·도(sido, 예: 경기도)와 시·군·구(sigungu, 예: 화성시·강남구, 세종처럼 없으면 빈 글자) 안의 모든 약국을 "
        "문 닫은 곳까지 찾는다. 좌표와 요일별 운영 시간(day 1=월 … 7=일, 8=공휴일)을 돌려준다.",
    )
    def list_pharmacies_in_area(sido: str, sigungu: str = "") -> dict[str, Any]:
        return in_area("pharmacy", sido, sigungu)

    @server.tool(
        name=pharmacy_detail,
        description="약국 번호(place_id)로 요일별 운영 시간을 찾는다. day는 1=월 … 7=일, 8=공휴일.",
    )
    def get_pharmacy_detail(place_id: str) -> dict[str, Any]:
        return detail("pharmacy", place_id)

    @server.tool(
        name=hospital_nearby,
        description="위도(lat)·경도(lng)에서 가까운, 지금 진료 중인 병원·의원을 찾는다. 이름·종류·주소·전화·좌표·오늘 진료 시간(HHMM)을 돌려준다.",
    )
    def search_nearby_hospitals(lat: float, lng: float, limit: int = 30) -> dict[str, Any]:
        return nearby("hospital", lat, lng, limit)

    @server.tool(
        name=hospital_area,
        description="시·도(sido)와 시·군·구(sigungu) 안의 모든 병원·의원을 진료가 끝난 곳까지 찾는다. "
        "종류·좌표·요일별 진료 시간(day 1=월 … 7=일, 8=공휴일)을 돌려준다.",
    )
    def list_hospitals_in_area(sido: str, sigungu: str = "") -> dict[str, Any]:
        return in_area("hospital", sido, sigungu)

    @server.tool(
        name=hospital_detail,
        description="병원 번호(place_id)로 진료과목과 요일별 진료 시간을 찾는다. day는 1=월 … 7=일, 8=공휴일.",
    )
    def get_hospital_detail(place_id: str) -> dict[str, Any]:
        return detail("hospital", place_id)

    return server


def make_server(s: Settings) -> MCPServer:
    today = datetime.now(KST).isoweekday()
    pharmacy_key = s.pharmacy_api_key or s.data_go_kr_api_key
    apis: dict[PlaceKind, tuple[str, str]] = {
        "pharmacy": (s.pharmacy_api_url, pharmacy_key),
        "hospital": (s.hospital_api_url, s.hospital_api_key or pharmacy_key),
    }
    mock = s.is_mock("pharmacy")
    return create_server(
        {
            kind: (
                None if mock else NmcPharmacySource(url, key, s.pharmacy_timeout_seconds, kind=kind),
                MockPharmacySource(today, kind),
            )
            for kind, (url, key) in apis.items()
        }
    )


def main() -> None:
    from app.core.config import get_settings

    # httpx의 요청 로그에는 인증키가 든 주소가 그대로 찍히므로 끈다 (이 서버는 백엔드와 다른 프로세스라 따로 꺼야 함)
    logging.getLogger("httpx").setLevel(logging.WARNING)
    make_server(get_settings()).run("stdio")


if __name__ == "__main__":
    main()

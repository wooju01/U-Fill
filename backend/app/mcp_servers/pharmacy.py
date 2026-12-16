"""약국 MCP 서버 — 국립중앙의료원 전국 약국 정보 API를 MCP 도구로 감싼다 (F13 약국검색).

도구: search_nearby_pharmacies(lat, lng, limit) → {is_sample, items, error}
      get_pharmacy_detail(pharmacy_id)          → {is_sample, item, error}
- 인증키(PHARMACY_API_KEY, 비우면 DATA_GO_KR_API_KEY)가 없거나 이 서비스에 활용신청이 안 됐으면 예시 데이터를 is_sample=true로 돌려준다.
  MOCK_PHARMACY=true면 늘 예시 데이터.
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
from app.providers.pharmacy.base import PharmacyKeyNotReady, PharmacySource
from app.providers.pharmacy.mock import ID_PREFIX, MockPharmacySource
from app.providers.pharmacy.nmc import NmcPharmacySource
from app.rules.pharmacy_hours import KST

NEARBY_TOOL_NAME = "search_nearby_pharmacies"
DETAIL_TOOL_NAME = "get_pharmacy_detail"
MAX_LIMIT = 300


def create_server(source: PharmacySource | None, sample: PharmacySource) -> MCPServer:
    """source: 실제 자료(None이면 늘 예시), sample: 예시 자료."""
    server = MCPServer(
        name="ufill-pharmacy",
        instructions="좌표 주변의 약국과 약국별 운영 시간을 찾는다. is_sample이 true면 실제 약국이 아닌 예시다.",
    )

    def run(call: Callable[[PharmacySource], Any], only_sample: bool = False) -> tuple[Any, bool, dict | None]:
        """(결과, 예시 여부, 오류)"""
        if source is not None and not only_sample:
            try:
                return call(source), False, None
            except PharmacyKeyNotReady:
                pass  # 키가 준비되지 않음 → 예시로
            except AppError as e:
                return None, False, {"code": e.code, "message": e.message, "status": e.status}
        return call(sample), True, None

    @server.tool(
        name=NEARBY_TOOL_NAME,
        description="위도(lat)·경도(lng)에서 가까운 약국을 찾는다. 이름·주소·전화·좌표·오늘 운영 시간(HHMM)을 돌려준다.",
    )
    def search_nearby_pharmacies(lat: float, lng: float, limit: int = 30) -> dict[str, Any]:
        limit = max(1, min(limit, MAX_LIMIT))
        items, is_sample, error = run(lambda s: s.nearby(lat, lng, limit))
        return {"is_sample": is_sample, "items": [asdict(p) for p in items or []], "error": error}

    @server.tool(
        name=DETAIL_TOOL_NAME,
        description="약국 번호(pharmacy_id)로 요일별 운영 시간을 찾는다. day는 1=월 … 7=일, 8=공휴일.",
    )
    def get_pharmacy_detail(pharmacy_id: str) -> dict[str, Any]:
        item, is_sample, error = run(lambda s: s.detail(pharmacy_id), only_sample=pharmacy_id.startswith(ID_PREFIX))
        return {"is_sample": is_sample, "item": asdict(item) if item else None, "error": error}

    return server


def make_server(s: Settings) -> MCPServer:
    source = None
    if not s.is_mock("pharmacy"):
        source = NmcPharmacySource(s.pharmacy_api_url, s.pharmacy_api_key or s.data_go_kr_api_key, s.pharmacy_timeout_seconds)
    return create_server(source, MockPharmacySource(datetime.now(KST).isoweekday()))


def main() -> None:
    from app.core.config import get_settings

    # httpx의 요청 로그에는 인증키가 든 주소가 그대로 찍히므로 끈다 (이 서버는 백엔드와 다른 프로세스라 따로 꺼야 함)
    logging.getLogger("httpx").setLevel(logging.WARNING)
    make_server(get_settings()).run("stdio")


if __name__ == "__main__":
    main()

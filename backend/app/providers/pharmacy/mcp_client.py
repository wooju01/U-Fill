"""약국·병원 MCP 클라이언트 — 약국 MCP 서버(app/mcp_servers/pharmacy.py)의 도구를 부른다.

서버는 요청마다 stdio로 띄운다(백과사전 MCP와 같은 방식). 채팅 보충 검색과 달리 실패를 빈 목록으로 숨기지 않고
AppError로 알린다 — '주변에 약국이 없음'과 '조회 실패'를 화면이 구분해야 하기 때문.
"""

import asyncio
import logging
import os
import sys
import threading
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

from mcp.client.client import Client
from mcp.client.stdio import StdioServerParameters
from mcp.server.mcpserver import MCPServer

from app.core.exceptions import AppError
from app.rules.pharmacy_hours import distance_m
from app.mcp_servers.pharmacy import TOOL_NAMES
from app.providers.pharmacy.base import (
    PLACE_NAMES,
    Area,
    DayHours,
    DetailResult,
    NearbyResult,
    Pharmacy,
    PharmacyDetail,
    PharmacyFinder,
    PlaceKind,
)

logger = logging.getLogger(__name__)

# backend/ 폴더 — MCP 서버가 여기서 실행돼야 backend/.env를 읽는다
_BACKEND_DIR = Path(__file__).resolve().parents[3]


def pharmacy_server_params() -> StdioServerParameters:
    """약국 MCP 서버를 같은 파이썬(가상환경)으로 띄우는 설정."""
    return StdioServerParameters(
        command=sys.executable, args=["-m", "app.mcp_servers.pharmacy"], cwd=str(_BACKEND_DIR), env=dict(os.environ)
    )


class PharmacyCache:
    """같은 조회를 잠깐 기억한다 (공공 API 하루 1,000건 제한·MCP 서버 띄우는 시간 절약)."""

    def __init__(self, ttl: float = 300, max_items: int = 200) -> None:
        self._ttl, self._max = ttl, max_items
        self._items: dict[tuple, tuple[float, Any]] = {}
        self._lock = threading.Lock()

    def get(self, key: tuple) -> Any | None:
        with self._lock:
            saved = self._items.get(key)
            return saved[1] if saved and time.monotonic() - saved[0] < self._ttl else None

    def put(self, key: tuple, value: Any) -> None:
        with self._lock:
            self._items.pop(key, None)
            while len(self._items) >= self._max:
                del self._items[next(iter(self._items))]
            self._items[key] = (time.monotonic(), value)


# 시·군·구 목록은 자주 바뀌지 않고 크므로(강남구 병원 3,097곳) 오래 기억한다
AREA_TTL_SECONDS = 6 * 3600
AREA_CACHE = PharmacyCache(ttl=AREA_TTL_SECONDS, max_items=40)


def _place(p: dict) -> Pharmacy:
    return Pharmacy(**{**p, "hours": [DayHours(**h) for h in p.get("hours") or []]})


def _to_nearby(data: dict) -> NearbyResult:
    # 위치 조회 API는 지금 문을 연 곳만 준다 (예시는 문 닫은 곳도 있음)
    return NearbyResult([_place(p) for p in data["items"]], data["is_sample"], open_only=not data["is_sample"])


def _to_detail(data: dict) -> DetailResult:
    item = data["item"]
    if item:
        item = PharmacyDetail(**{**item, "hours": [DayHours(**h) for h in item["hours"]]})
    return DetailResult(item, data["is_sample"])


class McpPharmacyFinder(PharmacyFinder):
    def __init__(
        self,
        server: StdioServerParameters | MCPServer,
        timeout: float,
        cache: PharmacyCache | None = None,
        kind: PlaceKind = "pharmacy",
        area_cache: PharmacyCache | None = None,
    ) -> None:
        self._nearby_tool, self._area_tool, self._detail_tool = TOOL_NAMES[kind]
        self._name = PLACE_NAMES[kind]
        self._server = server  # 실제: stdio 서버 설정 / 테스트·mock: 메모리 안의 MCP 서버
        self._timeout = timeout
        self._cache = cache or PharmacyCache()
        self._area_cache = area_cache if area_cache is not None else AREA_CACHE

    def nearby(self, lat: float, lng: float, limit: int, areas: list[Area] | None = None) -> NearbyResult:
        if areas:
            found = self._from_areas(lat, lng, limit, areas)
            if found is not None:
                return found
        # 좌표를 소수 셋째 자리(약 100m)로 줄여 보낸다: 가까운 위치끼리 결과를 같이 쓰고, 정확한 위치를 밖에 보내지 않는다
        args = {"lat": round(lat, 3), "lng": round(lng, 3), "limit": limit}
        return self._ask(self._nearby_tool, args, _to_nearby)

    def _from_areas(self, lat: float, lng: float, limit: int, areas: list[Area]) -> NearbyResult | None:
        """시·군·구 목록을 모아 가까운 순서로 limit개. 예시 데이터면 None (위치 둘레 예시로 대신)."""
        lists: dict[Area, list[Pharmacy]] = {}
        missing = []
        for area in dict.fromkeys(areas):
            saved = self._area_cache.get((self._area_tool, *area))
            if saved is None:
                missing.append(area)
            else:
                lists[area] = saved
        if missing:
            calls = [(self._area_tool, {"sido": sido, "sigungu": sigungu}) for sido, sigungu in missing]
            for area, data in zip(missing, self._call_many(calls)):
                if error := data.get("error"):
                    raise AppError(error["code"], error["message"], error["status"])
                if data.get("is_sample"):
                    return None
                try:
                    lists[area] = [_place(p) for p in data["items"]]
                except (KeyError, TypeError):
                    raise AppError("PHARMACY_MCP_ERROR", f"{self._name} 정보 형식이 맞지 않아요.", 502) from None
                self._area_cache.put((self._area_tool, *area), lists[area])
        # 이웃 지역끼리 겹치는 곳은 하나만 (먼저 준 지역 것)
        places: dict[str, Pharmacy] = {}
        for area in dict.fromkeys(areas):
            for p in lists[area]:
                places.setdefault(p.id, p)
        nearest = sorted(places.values(), key=lambda p: distance_m(lat, lng, p.lat, p.lng))[:limit]
        return NearbyResult(nearest)

    def detail(self, pharmacy_id: str) -> DetailResult:
        return self._ask(self._detail_tool, {"place_id": pharmacy_id}, _to_detail)

    def _ask(self, tool: str, args: dict, build: Callable[[dict], Any]) -> Any:
        """기억해 둔 결과가 있으면 그것을, 없으면 도구를 불러 결과로 바꾼다."""
        key = (tool, *args.values())
        saved = self._cache.get(key)
        if saved is not None:
            return saved
        data = self._call_many([(tool, args)])[0]
        if error := data.get("error"):
            raise AppError(error["code"], error["message"], error["status"])
        try:
            result = build(data)
        except (KeyError, TypeError):
            raise AppError("PHARMACY_MCP_ERROR", f"{self._name} 정보 형식이 맞지 않아요.", 502) from None
        # 예시 데이터는 기억하지 않는다 (활용신청이 끝나면 바로 실제 약국이 보이게)
        if not result.is_sample:
            self._cache.put(key, result)
        return result

    def _call_many(self, calls: list[tuple[str, dict]]) -> list[dict]:
        """MCP 서버를 한 번 띄워 도구 여러 개를 동시에 부른다. 하나라도 실패하면 AppError."""

        async def run() -> list[dict | None]:
            async with Client(self._server) as client:
                results = await asyncio.gather(*(client.call_tool(tool, args) for tool, args in calls))
            return [None if res.is_error else res.structured_content for res in results]

        try:
            # 동기 라우터는 스레드에서 돌아 실행 중인 이벤트 루프가 없으므로 asyncio.run을 쓸 수 있다
            found = asyncio.run(asyncio.wait_for(run(), self._timeout))
        except Exception:
            logger.warning("약국 MCP 호출 실패 (도구: %s)", ", ".join(tool for tool, _ in calls), exc_info=True)
            found = [None]
        if not all(isinstance(data, dict) for data in found):
            raise AppError("PHARMACY_MCP_ERROR", f"{self._name} 정보를 가져오지 못했어요. 잠시 뒤 다시 시도해 주세요.", 502)
        return found

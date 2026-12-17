"""MCP 웹 검색 클라이언트 — MCP 서버의 검색 도구를 불러 WebResult로 바꾼다.

- 기본 서버: 우리가 만든 백과사전 MCP 서버(app/mcp_servers/encyclopedia.py)를 요청마다 stdio로 띄운다.
- 도구는 [{title, url, snippet}] 목록을 돌려줘야 한다. 같은 형식이면 다른 MCP 검색 서버로 바꿔 꽂을 수 있다.
- 서버 실행 실패·타임아웃·도구 오류는 빈 목록 — 채팅은 "찾지 못함" 안내로 넘어간다.
"""

import asyncio
import logging
import os
import sys
from pathlib import Path

from mcp.client.client import Client
from mcp.client.stdio import StdioServerParameters
from mcp.server.mcpserver import MCPServer

from app.providers.web_search.base import NameSuggestion, WebResult, WebSearchProvider

logger = logging.getLogger(__name__)

# backend/ 폴더 — MCP 서버가 여기서 실행돼야 backend/.env를 읽는다
_BACKEND_DIR = Path(__file__).resolve().parents[3]


def encyclopedia_server_params() -> StdioServerParameters:
    """백과사전 MCP 서버를 같은 파이썬(가상환경)으로 띄우는 설정."""
    return StdioServerParameters(
        command=sys.executable,
        args=["-m", "app.mcp_servers.encyclopedia"],
        cwd=str(_BACKEND_DIR),
        env=dict(os.environ),
    )


def parse_tool_result(structured: dict | None) -> list[WebResult]:
    """도구 결과({"result": [{title, url, snippet}]})를 WebResult 목록으로 바꾼다. 형식이 틀린 항목은 버린다."""
    items = (structured or {}).get("result") or []
    return [
        WebResult(title=str(i["title"]), url=str(i["url"]), snippet=str(i["snippet"]))
        for i in items
        if isinstance(i, dict) and {"title", "url", "snippet"} <= i.keys() and str(i["url"]).startswith("https://")
    ]


class MCPWebSearch(WebSearchProvider):
    def __init__(
        self, server: StdioServerParameters | MCPServer, tool: str, timeout: float, suggest_tool: str | None = None
    ) -> None:
        self._server = server  # 실제: stdio 서버 설정 / 테스트: 메모리 안의 MCP 서버
        self._tool = tool
        self._suggest_tool = suggest_tool
        self._timeout = timeout

    def suggest(self, query: str, limit: int = 3) -> list[NameSuggestion]:
        if not self._suggest_tool:
            return []
        try:
            data = asyncio.run(asyncio.wait_for(self._call_raw(self._suggest_tool, {"query": query, "limit": limit}), self._timeout))
        except Exception:
            logger.warning("MCP 이름 제안 실패 (도구: %s)", self._suggest_tool, exc_info=True)
            return []
        items = (data or {}).get("result") if isinstance(data, dict) else None
        return [
            NameSuggestion(i["original"], i["name"])
            for i in items or []
            if isinstance(i, dict) and isinstance(i.get("original"), str) and isinstance(i.get("name"), str)
        ][:limit]

    async def _call_raw(self, tool: str, args: dict) -> dict | None:
        async with Client(self._server) as client:
            res = await client.call_tool(tool, args)
        return None if res.is_error else res.structured_content

    def search(self, query: str, max_results: int) -> list[WebResult]:
        try:
            # 동기 라우터는 스레드에서 돌아 실행 중인 이벤트 루프가 없으므로 asyncio.run을 쓸 수 있다
            return asyncio.run(asyncio.wait_for(self._call(query, max_results), self._timeout))
        except Exception:  # MCP 서버 실행 실패·타임아웃 등 — 채팅은 계속 진행한다
            logger.warning("MCP 검색 실패 (도구: %s)", self._tool, exc_info=True)
            return []

    async def _call(self, query: str, max_results: int) -> list[WebResult]:
        async with Client(self._server) as client:
            res = await client.call_tool(self._tool, {"query": query, "max_results": max_results})
        if res.is_error:
            logger.warning("MCP 도구 오류 (도구: %s)", self._tool)
            return []
        return parse_tool_result(res.structured_content)[:max_results]

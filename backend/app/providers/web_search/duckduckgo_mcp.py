"""DuckDuckGo 웹 검색 — MCP 클라이언트로 duckduckgo-mcp-server를 호출한다.

- MCP 서버는 요청마다 하위 프로세스(stdio)로 띄운다 (기본: `uvx duckduckgo-mcp-server`).
- DuckDuckGo가 봇 차단을 하면 결과가 0건이다. 이때도 오류를 내지 않고 빈 목록을 돌려준다.
- 차단을 우회하는 기능(브라우저 흉내)은 쓰지 않는다.
"""

import asyncio
import logging
import os
import re
import shlex

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

from app.providers.web_search.base import WebResult, WebSearchProvider

logger = logging.getLogger(__name__)

# MCP 서버 응답 한 건: "1. 제목\n   URL: ...\n   Summary: ..."
_ITEM = re.compile(r"^\s*\d+\.\s+(?P<title>.+?)\n\s*URL:\s*(?P<url>\S+)\n\s*Summary:\s*(?P<snippet>.*)$", re.M)


def parse_results(text: str) -> list[WebResult]:
    """MCP 서버의 검색 결과 글을 WebResult 목록으로 바꾼다. 결과가 없다는 안내 글이면 빈 목록."""
    return [
        WebResult(m["title"].strip(), m["url"].strip(), m["snippet"].strip())
        for m in _ITEM.finditer(text)
        if m["url"].startswith(("http://", "https://"))
    ]


class DuckDuckGoMCPSearch(WebSearchProvider):
    def __init__(self, command: str, timeout: float, region: str = "kr-kr") -> None:
        parts = shlex.split(command)
        self._params = StdioServerParameters(command=parts[0], args=parts[1:])
        self._timeout = timeout
        self._region = region

    def search(self, query: str, max_results: int) -> list[WebResult]:
        try:
            # 동기 라우터는 스레드에서 돌아 실행 중인 이벤트 루프가 없으므로 asyncio.run을 쓸 수 있다
            text = asyncio.run(asyncio.wait_for(self._call(query, max_results), self._timeout))
        except Exception:  # MCP 서버 실행 실패·타임아웃 등 — 채팅은 계속 진행한다
            logger.warning("DuckDuckGo MCP 검색 실패", exc_info=True)
            return []
        results = parse_results(text)
        if not results:
            logger.info("DuckDuckGo MCP 검색 결과 없음 (봇 차단 가능): %s", text[:120])
        return results[:max_results]

    async def _call(self, query: str, max_results: int) -> str:
        # MCP 서버의 경고 출력은 버린다 (실패는 이 클래스가 로그로 남김)
        with open(os.devnull, "w") as devnull:
            async with stdio_client(self._params, errlog=devnull) as (read, write):
                return await self._search(read, write, query, max_results)

    async def _search(self, read, write, query: str, max_results: int) -> str:
        async with ClientSession(read, write) as session:
            await session.initialize()
            res = await session.call_tool(
                "search", {"query": query, "max_results": max_results, "region": self._region}
            )
            if res.is_error:
                return ""
            return "\n".join(c.text for c in res.content if c.type == "text")

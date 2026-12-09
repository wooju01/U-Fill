"""위키백과 MCP 서버 — 한국어 위키백과 공식 API(providers/web_search/wikipedia.py)를 MCP 도구로 감싼다.

도구: search_wikipedia(query, max_results) → [{title, url, snippet}]

실행: 백엔드가 필요할 때 stdio로 띄운다 (따로 켤 필요 없음).
직접 확인: cd backend && uv run python -m app.mcp_servers.wikipedia
설정(WIKI_API_URL, WIKI_USER_AGENT, REQUEST_TIMEOUT_SECONDS)은 backend/.env에서 읽는다.
"""

from dataclasses import asdict

from mcp.server.mcpserver import MCPServer

from app.providers.web_search.base import WebSearchProvider

TOOL_NAME = "search_wikipedia"


def create_server(search: WebSearchProvider) -> MCPServer:
    """검색 구현을 받아 MCP 서버를 만든다 (테스트에서는 가짜 검색을 넣는다)."""
    server = MCPServer(
        name="ufill-wikipedia",
        instructions="한국어 위키백과에서 약·성분 이름으로 문서 요약을 찾는다. 복약 기준으로 확인된 정보가 아니다.",
    )

    @server.tool(
        name=TOOL_NAME,
        description="약 이름·성분 이름이 들어간 질문으로 한국어 위키백과 문서 요약을 찾는다. 약 관련 문서만 돌려준다.",
    )
    def search_wikipedia(query: str, max_results: int = 3) -> list[dict]:
        return [asdict(r) for r in search.search(query, max_results)]

    return server


def main() -> None:
    from app.core.config import get_settings
    from app.providers.web_search.wikipedia import WikipediaSearch

    s = get_settings()
    create_server(WikipediaSearch(s.wiki_api_url, s.wiki_user_agent, s.request_timeout_seconds)).run("stdio")


if __name__ == "__main__":
    main()

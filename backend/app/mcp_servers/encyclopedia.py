"""백과사전 MCP 서버 — 약·성분 이름으로 백과사전 요약을 찾는 도구를 MCP로 제공한다.

도구: search_encyclopedia(query, max_results) → [{title, url, snippet}]
      suggest_drug_names(query, limit) → [{original, name}]  (오타로 보이는 약 이름의 비슷한 실제 이름)
검색 구현은 WEB_SEARCH_PROVIDER로 고른다:
- naver     : 네이버 지식백과 (NAVER API HUB, NAVER_API_KEY_ID·NAVER_API_KEY 필요) — 국내 약 이름에 강함
- wikipedia : 한국어 위키백과 (WIKI_USER_AGENT 필요)
- searxng   : 자체 SearXNG (SEARXNG_URL, 키 없음) — 네이버 API가 막혀 그 자리를 대신한다

실행: 백엔드가 필요할 때 stdio로 띄운다 (따로 켤 필요 없음).
직접 확인: cd backend && uv run python -m app.mcp_servers.encyclopedia
설정은 backend/.env에서 읽는다.
"""

from dataclasses import asdict

from mcp.server.mcpserver import MCPServer

from app.core.config import Settings
from app.providers.web_search.base import WebSearchProvider

TOOL_NAME = "search_encyclopedia"
SUGGEST_TOOL_NAME = "suggest_drug_names"


def create_server(search: WebSearchProvider) -> MCPServer:
    """검색 구현을 받아 MCP 서버를 만든다 (테스트에서는 가짜 검색을 넣는다)."""
    server = MCPServer(
        name="ufill-encyclopedia",
        instructions="약·성분 이름으로 백과사전 요약을 찾는다. 복약 기준으로 확인된 정보가 아니다.",
    )

    @server.tool(
        name=TOOL_NAME,
        description="약 이름·성분 이름이 들어간 질문으로 백과사전 요약을 찾는다. 약 관련 항목만 돌려준다.",
    )
    def search_encyclopedia(query: str, max_results: int = 3) -> list[dict]:
        return [asdict(r) for r in search.search(query, max_results)]

    @server.tool(
        name=SUGGEST_TOOL_NAME,
        description="질문의 약 이름이 오타로 보일 때 글자가 비슷한 실제 약 이름을 찾는다. 답이 아니라 '혹시 이 약?' 제안용이다.",
    )
    def suggest_drug_names(query: str, limit: int = 3) -> list[dict]:
        return [asdict(r) for r in search.suggest(query, limit)]

    return server


def make_search(s: Settings) -> WebSearchProvider:
    """WEB_SEARCH_PROVIDER에 맞는 검색 구현."""
    if s.web_search_provider == "naver":
        from app.providers.web_search.naver import NaverEncycSearch

        return NaverEncycSearch(s.naver_api_url, s.naver_api_key_id, s.naver_api_key, s.request_timeout_seconds)
    if s.web_search_provider == "searxng":
        from app.providers.web_search.searxng import SearxngSearch

        return SearxngSearch(s.searxng_url, s.searxng_timeout_seconds)
    from app.providers.web_search.wikipedia import WikipediaSearch

    return WikipediaSearch(s.wiki_api_url, s.wiki_user_agent, s.request_timeout_seconds)


def main() -> None:
    from app.core.config import get_settings

    create_server(make_search(get_settings())).run("stdio")


if __name__ == "__main__":
    main()

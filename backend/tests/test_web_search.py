"""DuckDuckGo MCP 검색 결과 파싱 (MCP 서버 없이)."""

from app.providers.web_search.duckduckgo_mcp import DuckDuckGoMCPSearch, parse_results

SAMPLE = """Found 2 search results:

1. 타이레놀 - 위키백과
   URL: https://ko.wikipedia.org/wiki/타이레놀
   Summary: 타이레놀은 아세트아미노펜 성분의 해열진통제 상표다.

2. 잘못된 링크
   URL: javascript:alert(1)
   Summary: 무시해야 하는 결과
"""


def test_parse_results():
    results = parse_results(SAMPLE)
    assert len(results) == 1
    assert results[0].title == "타이레놀 - 위키백과"
    assert results[0].url.startswith("https://ko.wikipedia.org")
    assert "아세트아미노펜" in results[0].snippet


def test_parse_no_results_message():
    assert parse_results("No results were found for your search query.") == []


def test_search_failure_returns_empty():
    # MCP 서버를 실행하지 못해도 오류 대신 빈 목록 (채팅은 계속 진행)
    web = DuckDuckGoMCPSearch("/nonexistent/mcp-server", timeout=5)
    assert web.search("타이레놀", 3) == []


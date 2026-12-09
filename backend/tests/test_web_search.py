"""위키백과 검색 (실제 네트워크 없이 가짜 응답으로)."""

import json

import httpx

from app.providers.web_search.wikipedia import WikipediaSearch, candidate_titles, parse_pages

SAMPLE = {
    "query": {
        "redirects": [{"from": "날씨", "to": "기상"}],
        "pages": [
            {"title": "먹어도", "missing": True},
            {
                "title": "타이레놀",
                "fullurl": "https://ko.wikipedia.org/wiki/타이레놀",
                "extract": "타이레놀은 아세트아미노펜을 단일 성분으로 하는 해열진통제 브랜드이다.",
            },
            {"title": "기상", "fullurl": "https://ko.wikipedia.org/wiki/기상", "extract": "기상은 대기 중의 물리 현상이다."},
        ],
    }
}


def test_candidate_titles_strip_particles_and_stopwords():
    titles = candidate_titles("타이레놀이 뭐야? 먹어도 돼?")
    assert "타이레놀" in titles and "먹어도" not in titles and "뭐야" not in titles


def test_parse_pages_keeps_only_drug_pages():
    results = parse_pages(SAMPLE)
    assert [r.title for r in results] == ["타이레놀 - 위키백과"]
    assert "아세트아미노펜" in results[0].snippet


def test_search_sends_titles_and_user_agent():
    seen = {}

    def handler(request):
        seen["titles"] = request.url.params["titles"]
        seen["ua"] = request.headers["user-agent"]
        return httpx.Response(200, content=json.dumps(SAMPLE))

    web = WikipediaSearch("https://ko.wikipedia.org/w/api.php", "TestApp/0.1 (test@example.com)", 5, transport=httpx.MockTransport(handler))
    results = web.search("타이레놀 먹어도 돼?", 3)
    assert "타이레놀" in seen["titles"].split("|") and seen["ua"] == "TestApp/0.1 (test@example.com)"
    assert len(results) == 1


def test_search_failure_returns_empty():
    # 위키백과 서버 오류여도 오류 대신 빈 목록 (채팅은 계속 진행)
    web = WikipediaSearch("https://x/api.php", "TestApp/0.1 (test@example.com)", 5, transport=httpx.MockTransport(lambda r: httpx.Response(503)))
    assert web.search("타이레놀", 3) == []


def test_search_without_candidates_skips_request():
    web = WikipediaSearch("https://x/api.php", "TestApp/0.1 (test@example.com)", 5, transport=httpx.MockTransport(lambda r: 1 / 0))
    assert web.search("뭐야?", 3) == []


def test_search_without_user_agent_skips_request():
    # 연락처 없는 User-Agent로는 위키백과에 요청하지 않는다 (정책 위반 → 403)
    web = WikipediaSearch("https://x/api.php", "", 5, transport=httpx.MockTransport(lambda r: 1 / 0))
    assert web.search("타이레놀", 3) == []


# ---------- 위키백과 MCP 서버 + MCP 클라이언트 (메모리 안에서 연결) ----------

from app.mcp_servers.wikipedia import TOOL_NAME, create_server  # noqa: E402
from app.providers.web_search.base import WebResult, WebSearchProvider  # noqa: E402
from app.providers.web_search.mcp_client import MCPWebSearch, parse_tool_result  # noqa: E402


class _FakeWiki(WebSearchProvider):
    def search(self, query, max_results):
        return [WebResult("타이레놀 - 위키백과", "https://ko.wikipedia.org/wiki/타이레놀", f"{query} 요약")][:max_results]


def test_mcp_server_and_client_round_trip():
    # MCP 클라이언트 → 위키백과 MCP 서버의 search_wikipedia 도구 → 결과
    web = MCPWebSearch(create_server(_FakeWiki()), TOOL_NAME, timeout=10)
    results = web.search("타이레놀", 3)
    assert results == [WebResult("타이레놀 - 위키백과", "https://ko.wikipedia.org/wiki/타이레놀", "타이레놀 요약")]


def test_mcp_unknown_tool_returns_empty():
    web = MCPWebSearch(create_server(_FakeWiki()), "없는_도구", timeout=10)
    assert web.search("타이레놀", 3) == []


def test_parse_tool_result_drops_bad_items():
    structured = {"result": [{"title": "a", "url": "javascript:alert(1)", "snippet": "x"}, {"title": "b"}]}
    assert parse_tool_result(structured) == []


def test_candidate_titles_split_words_written_without_spaces():
    # 띄어쓰기 없이 "타이레놀은뭐야"라고 써도 "타이레놀"이 후보에 들어간다
    assert "타이레놀" in candidate_titles("타이레놀은뭐야")


def test_parse_pages_keeps_longest_candidate_only():
    # "타이"(→ 태국 리다이렉트)는 약 문서가 아니라 빠지고, 앞부분이 겹치면 긴 후보로 찾은 문서만 남는다
    data = {
        "query": {
            "redirects": [{"from": "타이", "to": "태국"}],
            "pages": [
                {"title": "태국", "fullurl": "https://ko.wikipedia.org/wiki/태국", "extract": "타이 왕국은 동남아시아의 나라다."},
                {"title": "타이레놀", "fullurl": "https://ko.wikipedia.org/wiki/타이레놀", "extract": "해열진통제 브랜드이다."},
                {"title": "아세트", "fullurl": "https://ko.wikipedia.org/wiki/아세트", "extract": "아세트 성분 이야기."},
                {"title": "아세트아미노펜", "fullurl": "https://ko.wikipedia.org/wiki/아세트아미노펜", "extract": "해열 진통 성분이다."},
            ],
        }
    }
    candidates = ["타이레놀", "타이", "아세트아미노펜", "아세트"]
    assert [r.title for r in parse_pages(data, candidates)] == ["타이레놀 - 위키백과", "아세트아미노펜 - 위키백과"]


def test_candidate_titles_split_joined_drug_names():
    titles = candidate_titles("이부프로펜이랑타이레놀같이먹어도돼")
    assert "이부프로펜" in titles and "타이레놀" in titles

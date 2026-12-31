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


# ---------- 백과사전 MCP 서버 + MCP 클라이언트 (메모리 안에서 연결) ----------

from app.mcp_servers.encyclopedia import TOOL_NAME, create_server  # noqa: E402
from app.providers.web_search.base import WebResult, WebSearchProvider  # noqa: E402
from app.providers.web_search.mcp_client import MCPWebSearch, parse_tool_result  # noqa: E402


class _FakeWiki(WebSearchProvider):
    def search(self, query, max_results):
        return [WebResult("타이레놀 - 위키백과", "https://ko.wikipedia.org/wiki/타이레놀", f"{query} 요약")][:max_results]


def test_mcp_server_and_client_round_trip():
    # MCP 클라이언트 → 백과사전 MCP 서버의 search_encyclopedia 도구 → 결과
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


# ---------- 네이버 백과사전 (NAVER API HUB, 가짜 응답) ----------

from app.providers.web_search.naver import NaverEncycSearch, parse_items  # noqa: E402
from app.providers.web_search.text import keywords, strip_html  # noqa: E402

NAVER_SAMPLE = {
    "total": 3,
    "items": [
        {
            "title": "<b>타이레놀</b>정",
            "link": "https://terms.naver.com/entry.naver?docId=1",
            "description": "아세트아미노펜 성분의 해열 진통제 &amp; 감기 증상 완화",
            "thumbnail": "",
        },
        {"title": "타이 요리", "link": "https://terms.naver.com/entry.naver?docId=2", "description": "태국 음식 이야기"},
        {"title": "잘못된 링크", "link": "javascript:alert(1)", "description": "해열 진통제"},
    ],
}


def test_keywords_from_questions():
    assert keywords("타이레놀은뭐야") == ["타이레놀"]
    assert keywords("이부프로펜이랑타이레놀같이먹어도돼") == ["타이레놀", "이부프로펜"]
    assert keywords("타이레놀 먹어도 돼?") == ["타이레놀"]
    assert keywords("오메가3 하루에 얼마나 먹어?") == ["오메가3"]


def test_strip_html():
    assert strip_html("<b>타이레놀</b> &amp; 해열") == "타이레놀 & 해열"


def test_naver_parse_items_keeps_drug_entries_only():
    results = parse_items(NAVER_SAMPLE)
    assert [r.title for r in results] == ["타이레놀정 - 네이버 지식백과"]
    assert results[0].snippet == "아세트아미노펜 성분의 해열 진통제 & 감기 증상 완화"


def test_naver_search_sends_api_hub_headers_and_query():
    seen = {}

    def handler(request):
        seen["path"] = request.url.path
        seen["query"] = request.url.params["query"]
        seen["id"] = request.headers["X-NCP-APIGW-API-KEY-ID"]
        seen["key"] = request.headers["X-NCP-APIGW-API-KEY"]
        return httpx.Response(200, json=NAVER_SAMPLE)

    web = NaverEncycSearch("https://naverapihub.apigw.ntruss.com", "id1", "secret1", 5, transport=httpx.MockTransport(handler))
    results = web.search("타이레놀은뭐야", 3)
    assert seen == {"path": "/search/v1/encyc", "query": "타이레놀", "id": "id1", "key": "secret1"}
    assert len(results) == 1


def test_naver_without_keys_skips_request():
    web = NaverEncycSearch("https://x", "", "", 5, transport=httpx.MockTransport(lambda r: 1 / 0))
    assert web.search("타이레놀", 3) == []


def test_naver_error_returns_empty():
    web = NaverEncycSearch("https://x", "id", "key", 5, transport=httpx.MockTransport(lambda r: httpx.Response(401)))
    assert web.search("타이레놀", 3) == []


def test_make_search_picks_provider():
    from app.core.config import get_settings
    from app.mcp_servers.encyclopedia import make_search
    from app.providers.web_search.wikipedia import WikipediaSearch

    s = get_settings()
    assert isinstance(make_search(s.model_copy(update={"web_search_provider": "naver"})), NaverEncycSearch)
    assert isinstance(make_search(s.model_copy(update={"web_search_provider": "wikipedia"})), WikipediaSearch)


def test_naver_puts_pharmacy_category_first():
    data = {
        "items": [
            {"title": "타이레놀 독극물 사건", "link": "https://terms.naver.com/%EB%AF%B8%EB%94%94%EC%96%B4/1", "description": "복용한 8명이 사망한 사건"},
            {"title": "타이레놀정", "link": "https://terms.naver.com/%EC%95%BD%ED%95%99/2", "description": "아세트아미노펜 해열 진통제"},
        ]
    }
    assert [r.title for r in parse_items(data)] == ["타이레놀정 - 네이버 지식백과", "타이레놀 독극물 사건 - 네이버 지식백과"]


def test_keywords_strip_joined_request_words():
    assert keywords("타이레놀은 하루에 몇개씩먹어야해?") == ["타이레놀"]
    assert keywords("소염진통제효과좀") == ["소염진통제"]
    # '판콜에이'는 끝의 '이'를 조사로 떼어 '판콜에'가 된다 — e약은요·네이버는 앞부분이 같으면 찾으므로 그대로 둔다
    assert keywords("판콜에이부작용있어?") == ["판콜에"]


def test_naver_drops_results_without_drug_name():
    data = {
        "items": [
            {"title": "여러 가지 혈압약 중에서", "description": "항고혈압약제 의약품 처방", "link": "https://terms.naver.com/a"},
            {"title": "<b>판콜</b>에이내복액", "description": "해열 진통 성분 의약품", "link": "https://terms.naver.com/b"},
        ]
    }
    web = NaverEncycSearch("https://x", "id", "k", 5, transport=httpx.MockTransport(lambda r: httpx.Response(200, json=data)))
    assert [r.url for r in web.search("판콜 알려줘", 3)] == ["https://terms.naver.com/b"]


def test_clean_query_keeps_drug_names():
    from app.providers.web_search.text import clean_query

    assert clean_query("콜라 타이레놀 상호작용") == "콜라 타이레놀"
    assert clean_query("판콜에이 부작용") == "판콜에이"
    assert clean_query("상호작용 확인") == ""


def test_similar_names_needs_same_first_letter():
    from app.providers.web_search.text import similar_names

    assert similar_names("판콜애이", ["판콜에이내복액", "판피린"]) == ["판콜에이내복액"]
    assert similar_names("프리네어캡슐", ["올프리캡슐"]) == []
    assert similar_names("타이레놀", ["타이레놀정"]) == []  # 그대로 들어 있으면 오타가 아니다


def test_mcp_suggest_round_trip():
    from app.mcp_servers.encyclopedia import SUGGEST_TOOL_NAME
    from app.providers.web_search.base import NameSuggestion

    class TypoSearch(WebSearchProvider):
        def search(self, query, max_results):
            return []

        def suggest(self, query, limit=3):
            return [NameSuggestion("판콜애이", "판콜에이내복액")]

    web = MCPWebSearch(create_server(TypoSearch()), TOOL_NAME, 5, suggest_tool=SUGGEST_TOOL_NAME)
    assert web.suggest("판콜애이 부작용") == [NameSuggestion("판콜애이", "판콜에이내복액")]


# ---------- 자체 SearXNG (가짜 응답) ----------

from app.providers.web_search.searxng import SearxngSearch, parse_results  # noqa: E402

SEARXNG_SAMPLE = {
    "results": [
        {
            "title": "<b>타이레놀</b>정",
            "url": "https://terms.naver.com/entry.naver?docId=1",
            "content": "아세트아미노펜 성분의 해열 진통제",
            "engine": "naver",
        },
        {
            "title": "타이레놀 - 위키백과",
            "url": "https://ko.wikipedia.org/wiki/타이레놀",
            "content": "해열진통제 브랜드이다.",
            "engine": "wikipedia",
        },
        {
            "title": "타이레놀 효능",
            "url": "https://www.health.kr/drug_info/basedrug/show_detail_open.asp?idx=1",
            "content": "아세트아미노펜 단일 성분 의약품",
            "engine": "bing",
        },
        {"title": "타이레놀 후기", "url": "https://blog.naver.com/x/1", "content": "해열 진통제 먹어 봄"},
        {"title": "타이레놀 최저가", "url": "https://shopping.naver.com/x", "content": "해열 진통제 팝니다"},
        {"title": "타이레놀", "url": "https://namu.wiki/w/타이레놀", "content": "해열 진통제 문서"},
        {"title": "타이레놀", "url": "http://terms.naver.com/entry.naver?docId=9", "content": "해열 진통제"},
        {"title": "타이레놀 사칭", "url": "https://evilhealth.kr/x", "content": "해열 진통제 사칭 사이트"},
        {"title": "날씨", "url": "https://ko.wikipedia.org/wiki/기상", "content": "대기 중의 물리 현상이다"},
        {"title": "타이레놀정", "url": "https://terms.naver.com/entry.naver?docId=1", "content": "중복 주소"},
    ]
}


def _searxng(handler):
    return SearxngSearch("http://127.0.0.1:8888", 10, transport=httpx.MockTransport(handler))


def test_searxng_parse_keeps_allowed_domains_only():
    results = parse_results(SEARXNG_SAMPLE)
    assert [r.url for r in results] == [
        "https://terms.naver.com/entry.naver?docId=1",
        "https://ko.wikipedia.org/wiki/타이레놀",
        "https://www.health.kr/drug_info/basedrug/show_detail_open.asp?idx=1",
    ]
    assert results[0].title == "타이레놀정"  # HTML 태그 벗김


def test_searxng_search_drops_results_without_keyword_or_drug_word():
    data = {
        "results": [
            {"title": "혈압약 중 어떤 약이 좋은가", "url": "https://www.health.kr/a", "content": "항고혈압약제 의약품 처방"},
            {"title": "판콜에이내복액", "url": "https://www.health.kr/b", "content": "감기약 이야기"},
            {"title": "판콜에이내복액", "url": "https://www.health.kr/c", "content": "해열 진통 성분 의약품"},
        ]
    }
    web = _searxng(lambda r: httpx.Response(200, json=data))
    assert [r.url for r in web.search("판콜 알려줘", 3)] == ["https://www.health.kr/c"]


def test_searxng_failure_returns_empty():
    assert _searxng(lambda r: httpx.Response(500)).search("타이레놀", 3) == []
    assert _searxng(lambda r: httpx.Response(200, content="깨진{json}".encode())).search("타이레놀", 3) == []
    assert _searxng(lambda r: httpx.Response(200, json={"results": []})).search("타이레놀", 3) == []

    def timeout(request):
        raise httpx.TimeoutException("too slow")

    assert _searxng(timeout).search("타이레놀", 3) == []


def test_searxng_sends_encoded_query_with_format_json():
    seen = {}

    def handler(request):
        seen["path"] = request.url.path
        seen["params"] = dict(request.url.params)
        seen["raw"] = str(request.url)
        return httpx.Response(200, json={"results": []})

    _searxng(handler).search("타이레놀은뭐야", 3)
    assert seen["path"] == "/search"
    assert seen["params"] == {"q": "타이레놀", "format": "json", "language": "ko"}
    assert "q=%ED%83%80%EC%9D%B4%EB%A0%88%EB%86%80" in seen["raw"]  # 타이레놀 URL 인코딩


def test_searxng_suggest_from_typo():
    data = {
        "results": [
            {
                "title": "판콜에이내복액 - 약학정보원",
                "url": "https://www.health.kr/x",
                "content": "판콜에이는 해열 진통 성분 의약품",
            }
        ]
    }
    web = _searxng(lambda r: httpx.Response(200, json=data))
    assert web.suggest("판콜애이 부작용있어?", 3)[0].name == "판콜에이내복액"


def test_searxng_mcp_round_trip():
    from app.mcp_servers.encyclopedia import SUGGEST_TOOL_NAME

    web = MCPWebSearch(
        create_server(_searxng(lambda r: httpx.Response(200, json=SEARXNG_SAMPLE))),
        TOOL_NAME,
        10,
        suggest_tool=SUGGEST_TOOL_NAME,
    )
    assert [r.url for r in web.search("타이레놀은뭐야", 3)] == [
        "https://terms.naver.com/entry.naver?docId=1",
        "https://ko.wikipedia.org/wiki/타이레놀",
        "https://www.health.kr/drug_info/basedrug/show_detail_open.asp?idx=1",
    ]


def test_make_search_picks_searxng():
    from app.core.config import get_settings
    from app.mcp_servers.encyclopedia import make_search

    s = get_settings()
    assert isinstance(make_search(s.model_copy(update={"web_search_provider": "searxng"})), SearxngSearch)

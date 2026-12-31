"""자체 SearXNG 검색 — mymac 127.0.0.1:8888 네이티브 설치 (AI 채팅 웹 보충용).

- GET {SEARXNG_URL}/search?q=...&format=json&language=ko (키 없음, limiter 꺼짐)
- 네이버 지식백과 API가 막혀 그 자리를 대신한다. 엔진(naver·bing·duckduckgo·
  brave·wikipedia) 중 하나가 막혀도 나머지가 받친다.
- 의료 정보라 허용 도메인만 쓴다. 블로그·카페·지식iN·쇼핑·뉴스·나무위키는 버리고,
  허용 도메인 결과가 0건이면 빈 목록으로 끝낸다 (블로그로 폴백 금지).
- 질문 문장 대신 약 이름 후보(text.keywords)로 검색하고, 약 관련 문서만 남긴다.
- 실패하면 오류 대신 빈 목록 — 채팅은 "찾지 못함" 안내로 넘어간다.
"""

import json
import logging
import re
from urllib.parse import urlparse

import httpx

from app.providers.web_search.base import NameSuggestion, WebResult, WebSearchProvider
from app.providers.web_search.text import DRUG_WORDS, WORD, keywords, raw_word, similar_names, strip_html

logger = logging.getLogger(__name__)

# 허용 도메인. 호스트가 이와 정확히 같거나 그 서브도메인일 때만 통과한다.
ALLOWED_DOMAINS = (
    "terms.naver.com",
    "ko.wikipedia.org",
    "health.kr",
    "mfds.go.kr",
    "nedrug.mfds.go.kr",
    "kdca.go.kr",
)

# 응답 크기 상한 (1MiB). 넘으면 잘라 파싱하지 않고 빈 목록이다.
MAX_RESPONSE_BYTES = 1024 * 1024

# 요약 길이 상한.
MAX_SNIPPET_CHARS = 500

# 제목에서 약 이름 뒤에 붙는 부분 ('판콜에이내복액 - 약학정보원', '타이레놀(성분)')
_NAME_PART = re.compile(r"\(| - ")


def allowed_host(url: str) -> bool:
    """https URL이고 호스트가 허용 도메인(또는 그 서브도메인)인지.

    접미사 흉내(`evilhealth.kr`)를 막으려고 점(`.`) 경계로 본다.
    """
    try:
        parsed = urlparse(url)
    except ValueError:
        return False
    if parsed.scheme != "https" or not parsed.hostname:
        return False
    host = parsed.hostname.lower()
    return any(host == domain or host.endswith(f".{domain}") for domain in ALLOWED_DOMAINS)


def parse_results(data: dict) -> list[WebResult]:
    """SearXNG JSON 응답(results)에서 허용·약 관련 항목만 WebResult로 바꾼다."""
    results = []
    seen: set[str] = set()
    for item in data.get("results") or []:
        if not isinstance(item, dict):
            continue
        url = item.get("url", "")
        if not isinstance(url, str) or url in seen or not allowed_host(url):
            continue
        title = strip_html(item.get("title", ""))
        snippet = strip_html(item.get("content", ""))[:MAX_SNIPPET_CHARS]
        if not title or not snippet:
            continue
        if not DRUG_WORDS.search(f"{title} {snippet}"):
            continue
        seen.add(url)
        results.append(WebResult(title=title, url=url, snippet=snippet))
    return results


class SearxngSearch(WebSearchProvider):
    def __init__(
        self,
        base_url: str,
        timeout: float,
        transport: httpx.BaseTransport | None = None,
    ) -> None:
        self.base_url = base_url.rstrip("/")  # SEARXNG_URL (예: http://127.0.0.1:8888)
        self.timeout = timeout  # SEARXNG_TIMEOUT_SECONDS
        self.transport = transport  # 테스트용 가짜 응답

    def _fetch(self, words: list[str]) -> list[WebResult]:
        """SearXNG을 부르고 허용·약 관련 항목만 돌려준다. 실패하면 빈 목록."""
        params = {"q": " ".join(words), "format": "json", "language": "ko"}
        try:
            with httpx.Client(timeout=self.timeout, transport=self.transport) as client:
                with client.stream("GET", f"{self.base_url}/search", params=params) as res:
                    res.raise_for_status()
                    chunks = []
                    size = 0
                    for chunk in res.iter_bytes():
                        size += len(chunk)
                        if size > MAX_RESPONSE_BYTES:
                            logger.warning("SearXNG 응답이 상한(%dB)을 넘어 버린다", MAX_RESPONSE_BYTES)
                            return []
                        chunks.append(chunk)
            data = json.loads(b"".join(chunks))
        except (httpx.HTTPError, ValueError):
            logger.warning("SearXNG 검색 실패", exc_info=True)
            return []
        if not isinstance(data, dict):
            return []
        return parse_results(data)

    def search(self, query: str, max_results: int) -> list[WebResult]:
        words = keywords(query)
        if not words:
            return []
        items = self._fetch(words)
        # 질문의 약 이름이 제목·요약에 없는 문서는 버린다 (네이버 방식과 같음)
        related = [r for r in items if any(w in r.title or w in r.snippet for w in words)]
        return related[:max_results]

    def suggest(self, query: str, limit: int = 3) -> list[NameSuggestion]:
        """제목·요약에서 질문한 이름과 비슷한 약 이름을 골라 '혹시 이 약?'으로 제안한다 (답하지는 않는다)."""
        words = keywords(query)
        if not words:
            return []
        suggestions: list[NameSuggestion] = []
        for word in words:
            items = self._fetch([word])
            # 제목의 약 이름('판콜에이내복액 - 약학정보원' → '판콜에이내복액')과 요약 속 낱말이 후보
            names = [_NAME_PART.split(r.title)[0].strip() for r in items]
            names += [w for r in items for w in WORD.findall(r.snippet)]
            original = raw_word(query, word)  # 화면이 질문 속 이 글자를 제안 이름으로 바꿔 다시 묻는다
            suggestions += [NameSuggestion(original, n) for n in similar_names(word, names, limit)]
        return list(dict.fromkeys(suggestions))[:limit]

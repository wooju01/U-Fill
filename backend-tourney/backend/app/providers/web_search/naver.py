"""네이버 백과사전(지식백과) 검색 — NAVER API HUB 공식 API (AI 채팅 웹 보충용).

- GET {NAVER_API_URL}/search/v1/encyc?query=...&display=...
  헤더: X-NCP-APIGW-API-KEY-ID(Client ID), X-NCP-APIGW-API-KEY(Client Secret) — NCP 콘솔에서 발급
  문서: https://api.ncloud-docs.com/docs/naver-api-hub-search-encyc
- 블로그·카페·지식iN·웹문서는 쓰지 않는다 (광고·개인 의견이 많음). 백과사전만 쓴다.
- 질문 문장 대신 약 이름 후보(text.keywords)로 검색하고, 약 관련 문서만 남긴다.
- 키가 없거나 실패하면 오류 대신 빈 목록 — 채팅은 "찾지 못함" 안내로 넘어간다.
- 하루 25,000회 한도 (검색 API 공통).
"""

import logging
import re
from urllib.parse import unquote

import httpx

from app.providers.web_search.base import NameSuggestion, WebResult, WebSearchProvider
from app.providers.web_search.text import DRUG_WORDS, WORD, keywords, raw_word, similar_names, strip_html

logger = logging.getLogger(__name__)

_PATH = "/search/v1/encyc"

# 지식백과 링크 주소 속 분류 (예: https://terms.naver.com/약학/...). 약학 → 의학·건강 → 나머지 순으로 앞에 둔다
_CATEGORY_RANK = (("/약학/", 0), ("/의학", 1), ("/건강", 1), ("/생명", 1), ("/출산", 1))


def _rank(url: str) -> int:
    path = unquote(url)
    return next((rank for key, rank in _CATEGORY_RANK if key in path), 2)


# 제목에서 약 이름 뒤에 붙는 부분 ('(성분)', ' - 네이버 지식백과')
_NAME_PART = re.compile(r"\(| - ")


def parse_items(data: dict) -> list[WebResult]:
    """백과사전 응답 items에서 약 관련 항목만 WebResult로 바꾼다."""
    results = []
    for item in data.get("items") or []:
        title = strip_html(item.get("title", ""))
        snippet = strip_html(item.get("description", ""))
        url = item.get("link", "")
        if not title or not snippet or not url.startswith("https://"):
            continue
        if not DRUG_WORDS.search(f"{title} {snippet}"):
            continue
        results.append(WebResult(title=f"{title} - 네이버 지식백과", url=url, snippet=snippet))
    # 약학 분류(약학정보원 등)를 먼저, 기사·사건 같은 다른 분류는 뒤로 (같은 분류 안에서는 네이버 순서 유지)
    return sorted(results, key=lambda r: _rank(r.url))


class NaverEncycSearch(WebSearchProvider):
    def __init__(
        self,
        api_url: str,
        key_id: str,
        key: str,
        timeout: float,
        transport: httpx.BaseTransport | None = None,
    ) -> None:
        self.api_url = api_url.rstrip("/")  # NAVER_API_URL (예: https://naverapihub.apigw.ntruss.com)
        self.key_id = key_id  # NAVER_API_KEY_ID (Client ID)
        self.key = key  # NAVER_API_KEY (Client Secret)
        self.timeout = timeout
        self.transport = transport  # 테스트용 가짜 응답

    def _fetch(self, words: list[str], display: int) -> list[WebResult]:
        """백과사전 API를 부르고 약 관련 항목만 돌려준다. 실패하면 빈 목록."""
        headers = {"X-NCP-APIGW-API-KEY-ID": self.key_id, "X-NCP-APIGW-API-KEY": self.key}
        params = {"query": " ".join(words), "display": display, "start": 1, "format": "json"}
        try:
            with httpx.Client(timeout=self.timeout, transport=self.transport) as client:
                res = client.get(f"{self.api_url}{_PATH}", params=params, headers=headers)
                res.raise_for_status()
                data = res.json()
        except (httpx.HTTPError, ValueError):
            # 키 값이 로그에 남지 않도록 상태만 남긴다
            logger.warning("네이버 백과사전 검색 실패", exc_info=True)
            return []
        return parse_items(data)

    def _ready(self) -> bool:
        if not (self.key_id and self.key):
            logger.warning("NAVER_API_KEY_ID·NAVER_API_KEY가 비어 있어 네이버 백과사전 검색을 건너뜁니다")
            return False
        return True

    def search(self, query: str, max_results: int) -> list[WebResult]:
        words = keywords(query)
        if not words or not self._ready():
            return []
        # 약 관련이 아닌 항목을 걸러 내므로 조금 넉넉히 받는다
        items = self._fetch(words, min(max_results * 3, 30))
        # 질문의 약 이름이 제목·요약에 없는 문서는 버린다 (실측: '판콜' → '혈압약 중 어떤 약이 좋은가' 글을 근거로 씀)
        related = [r for r in items if any(w in r.title or w in r.snippet for w in words)]
        return related[:max_results]

    def suggest(self, query: str, limit: int = 3) -> list[NameSuggestion]:
        """네이버는 오타를 어느 정도 알아채고 비슷한 약 문서를 준다 ('판콜애이' → 판콜에이내복액).
        그 제목·요약에서 질문한 이름과 비슷한 약 이름을 골라 '혹시 이 약?'으로 제안한다 (답하지는 않는다)."""
        words = keywords(query)
        if not words or not self._ready():
            return []
        suggestions: list[NameSuggestion] = []
        for word in words:
            items = self._fetch([word], 10)
            # 제목의 약 이름('판콜에이내복액(…) - 네이버 지식백과' → '판콜에이내복액')과 요약 속 낱말이 후보
            names = [_NAME_PART.split(r.title)[0].strip() for r in items]
            names += [w for r in items for w in WORD.findall(r.snippet)]
            original = raw_word(query, word)  # 화면이 질문 속 이 글자를 제안 이름으로 바꿔 다시 묻는다
            suggestions += [NameSuggestion(original, n) for n in similar_names(word, names, limit)]
        return list(dict.fromkeys(suggestions))[:limit]

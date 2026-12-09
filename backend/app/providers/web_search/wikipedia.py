"""한국어 위키백과 공식 API로 약 정보를 찾는다 (AI 채팅 웹 보충용).

- 질문 문장을 그대로 검색하면 엉뚱한 문서가 나오므로, 질문에서 단어를 뽑아 **문서 제목으로 정확히** 찾는다
  (리다이렉트 따라감: "오메가3" → "오메가-3 지방산").
- 찾은 문서 중 요약에 약 관련 단어가 있는 것만 남긴다 ("날씨" → "기상" 같은 문서 제외).
- 실패하면 오류 대신 빈 목록 — 채팅은 "찾지 못함" 안내로 넘어간다.
- 위키미디어 정책상 User-Agent에 앱 이름과 연락처(URL 또는 이메일)가 있어야 한다 (없으면 403).
  WIKI_USER_AGENT가 비어 있으면 요청하지 않는다. 요청은 한 번에 하나씩만 보낸다 (정책: 동시 요청 1개).
- 내용은 CC BY-SA라 화면에 출처 링크를 보여 준다.
"""

import logging
import re

import httpx

from app.providers.web_search.base import WebResult, WebSearchProvider

logger = logging.getLogger(__name__)

# 단어 끝에 붙는 조사 (한 번만 뗀다)
_PARTICLE = re.compile(r"(이랑|랑|하고|이나|이는|이가|이야|이에요|예요|은요|는요|에서|은|는|을|를|과|와|의|도|에|가|이|야)$")

# 약 이름이 아닌 흔한 말
_STOPWORDS = {
    "먹어도", "먹으면", "먹을", "먹고", "같이", "함께", "부작용", "효능", "주의", "주의사항", "복용", "복용법",
    "하루", "얼마나", "어떻게", "언제", "뭐야", "뭐예요", "무엇", "알려줘", "알려", "주세요", "괜찮아",
    "되나요", "돼요", "있어", "있나요", "없어", "그럼", "그리고", "오늘", "내가", "사용법", "정보", "약은",
}

# 약 관련 문서인지 판단하는 단어 (요약에 하나라도 있어야 근거로 쓴다)
_DRUG_WORDS = re.compile(
    r"의약품|약물|성분|치료제|진통|해열|소염|항염|항생|제제|처방|효능|복용|영양제|비타민|건강기능식품|지방산|보충제|백신|호르몬"
)

_WORD = re.compile(r"[가-힣A-Za-z][가-힣A-Za-z0-9\-]+")

# 붙여 쓴 말 가운데서 약 이름을 나누는 연결어 ("이부프로펜이랑타이레놀" → 이부프로펜 / 타이레놀)
_JOINER = re.compile(r"이랑|랑|하고|및")


# 위키백과 API가 한 번에 받는 제목 수 상한
_MAX_TITLES = 50
# 붙여 쓴 말에서 앞부분을 후보로 만들 때 볼 최대 글자 수
_MAX_WORD_LEN = 15


def candidate_titles(text: str, limit: int = _MAX_TITLES) -> list[str]:
    """질문에서 문서 제목 후보(약 이름일 수 있는 말)를 뽑는다. 최근 말이 뒤에 있으므로 뒤에서부터.

    띄어쓰기 없이 붙여 쓴 말("타이레놀은뭐야")도 찾도록 앞부분(타이레놀은뭐, 타이레놀은, 타이레놀, …)을 모두 후보로 넣는다.
    후보가 많아도 요청은 한 번이고, 약 문서가 아닌 것은 parse_pages가 걸러 낸다.
    """
    seen: dict[str, None] = {}
    words = [part for w in _WORD.findall(text) for part in _JOINER.split(w) if part]
    for word in reversed(words):
        word = word[:_MAX_WORD_LEN]
        forms = [word, _PARTICLE.sub("", word)] + [word[:n] for n in range(len(word) - 1, 1, -1)]
        for w in forms:
            if len(w) >= 2 and w not in _STOPWORDS:
                seen.setdefault(w, None)
    return list(seen)[:limit]


def _source_map(query: dict, candidates: list[str]) -> dict[str, str]:
    """찾은 문서 제목 → 그 문서를 찾게 한 후보 (대소문자 정리·리다이렉트를 따라간다)."""
    normalized = {n["from"]: n["to"] for n in query.get("normalized") or []}
    redirects = {r["from"]: r["to"] for r in query.get("redirects") or []}
    sources: dict[str, str] = {}
    for c in candidates:
        title = normalized.get(c, c)
        title = redirects.get(title, title)
        # 같은 문서를 여러 후보가 찾으면 가장 긴 후보를 남긴다
        if len(c) > len(sources.get(title, "")):
            sources[title] = c
    return sources


def parse_pages(data: dict, candidates: list[str] | None = None) -> list[WebResult]:
    """위키백과 query 응답에서 약 관련 문서만 WebResult로 바꾼다.

    붙여 쓴 말의 앞부분 후보끼리 겹치면(예: "아세트"와 "아세트아미노펜") 더 긴 후보로 찾은 문서만 남긴다.
    """
    query = data.get("query") or {}
    sources = _source_map(query, candidates or [])
    found: list[tuple[str, WebResult]] = []
    for p in query.get("pages") or []:
        extract = (p.get("extract") or "").strip()
        if p.get("missing") or not extract or not _DRUG_WORDS.search(extract):
            continue
        source = sources.get(p["title"], p["title"])
        found.append((source, WebResult(title=f"{p['title']} - 위키백과", url=p.get("fullurl", ""), snippet=extract)))

    sources_found = [s for s, _ in found]
    kept = [(s, r) for s, r in found if not any(o != s and o.startswith(s) for o in sources_found)]
    # 후보 순서(최근 말 먼저)대로 정렬
    order = {c: i for i, c in enumerate(candidates or [])}
    kept.sort(key=lambda sr: order.get(sr[0], len(order)))
    return [r for _, r in kept]


class WikipediaSearch(WebSearchProvider):
    def __init__(
        self, api_url: str, user_agent: str, timeout: float, transport: httpx.BaseTransport | None = None
    ) -> None:
        self.api_url = api_url  # WIKI_API_URL (예: https://ko.wikipedia.org/w/api.php)
        self.user_agent = user_agent  # WIKI_USER_AGENT (예: 앱이름/0.1 (연락처 URL 또는 이메일))
        self.timeout = timeout
        self.transport = transport  # 테스트용 가짜 응답

    def search(self, query: str, max_results: int) -> list[WebResult]:
        if not self.user_agent:
            logger.warning("WIKI_USER_AGENT가 비어 있어 위키백과 검색을 건너뜁니다 (위키미디어 정책상 연락처 필요)")
            return []
        titles = candidate_titles(query)
        if not titles:
            return []
        params = {
            "action": "query",
            "titles": "|".join(titles),
            "redirects": 1,
            "prop": "extracts|info",
            "exintro": 1,  # 문서 첫 부분(요약)만
            "explaintext": 1,
            "exsentences": 3,
            "inprop": "url",
            "format": "json",
            "formatversion": 2,
        }
        try:
            with httpx.Client(timeout=self.timeout, transport=self.transport, headers={"User-Agent": self.user_agent}) as c:
                res = c.get(self.api_url, params=params)
                res.raise_for_status()
                data = res.json()
        except (httpx.HTTPError, ValueError):
            logger.warning("위키백과 검색 실패", exc_info=True)
            return []
        return parse_pages(data, titles)[:max_results]

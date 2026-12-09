"""웹 보충 검색 인터페이스 (F07 AI 채팅 보충용). 실제 구현: mcp_client.py → 백과사전 MCP 서버(app/mcp_servers/encyclopedia.py) → naver.py 또는 wikipedia.py(공식 API).

우리 약 데이터에서 근거를 못 찾았을 때만 쓴다. 웹 결과는 "확인되지 않은 정보"로 취급한다.
"""

from abc import ABC, abstractmethod
from dataclasses import dataclass


@dataclass(frozen=True)
class WebResult:
    title: str
    url: str
    snippet: str


@dataclass(frozen=True)
class NameSuggestion:
    """오타로 보이는 이름과 비슷한 실제 약 이름 ('판콜애이' → '판콜에이내복액')."""

    original: str
    name: str


class WebSearchProvider(ABC):
    @abstractmethod
    def search(self, query: str, max_results: int) -> list[WebResult]:
        """웹 검색. 실패하거나 결과가 없으면 빈 목록을 돌려준다 (채팅이 멈추지 않도록)."""

    def suggest(self, query: str, limit: int = 3) -> list[NameSuggestion]:
        """질문의 약 이름이 오타일 때 비슷한 실제 약 이름. 지원하지 않거나 없으면 빈 목록."""
        return []

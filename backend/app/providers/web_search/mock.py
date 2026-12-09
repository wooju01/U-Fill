"""웹 검색 mock. 숫자가 없는 예시 결과 하나를 돌려준다."""

from app.providers.web_search.base import WebResult, WebSearchProvider


class MockWebSearch(WebSearchProvider):
    def search(self, query: str, max_results: int) -> list[WebResult]:
        return [
            WebResult(
                title=f"(예시) '{query[:30]}' 위키백과 검색 결과",
                url="https://example.com/mock-web-result",
                snippet="웹 검색 결과 자리입니다. 실제 검색은 USE_MOCK_WEB=false로 켭니다.",
            )
        ][:max_results]

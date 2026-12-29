"""동물용 약: 농림축산검역본부 동물의약품 허가 현황 API (공공데이터포털 odcloud).

- 3037261/v1: 동물의약품 허가결과정보 (2014~2019년 분기별 자료, 가장 최근 20190930)
- 15112723/v1: 동물의약품등 허가 현황 정보 (최신, 따로 활용신청 필요)
두 자료 모두 응답 열이 CSV와 같아서(용도·허가번호·업종·품목명·성분명…) animal_csv.parse_row로 바꾼다.
제품명 검색은 odcloud 조건 검색 `cond[품목명::LIKE]=검색어`를 쓴다.
"""

import time

import httpx

from app.core.exceptions import AppError
from app.providers.public_data.animal_csv import SOURCE, parse_row
from app.providers.public_data.e_drug import FetchedDrug

# 기본 자료: 3037261의 가장 최근 분기 (2019-09-30)
DEFAULT_PATH = "3037261/v1/uddi:1d12f4d3-4b40-4ccf-88e0-e8d496fd5be4"
# 최신 자료 번호. 이 자료가 아니면 허가 취소된 약이 섞여 있을 수 있다
LATEST_DATASET = "15112723"
_RETRIES = 3

__all__ = ["SOURCE", "AnimalApiClient", "DEFAULT_PATH", "LATEST_DATASET"]


class AnimalApiClient:
    def __init__(self, base_url: str, path: str, api_key: str, timeout: float, retries: int = _RETRIES) -> None:
        self.url = f"{base_url.rstrip('/')}/{(path or DEFAULT_PATH).strip('/')}"
        self.api_key = api_key
        self.timeout = timeout
        self.retries = retries  # 실패했을 때 다시 부르는 횟수

    @property
    def is_latest(self) -> bool:
        """최신 허가 현황 자료를 쓰는지 (아니면 DB에 이미 있는 약만 갱신해야 함)."""
        return f"/{LATEST_DATASET}/" in f"/{self.url}"

    def fetch(self, page: int = 1, per_page: int = 100, item_name: str | None = None) -> tuple[list[dict], int]:
        """한 페이지를 받는다. (행 목록, 조건에 맞는 전체 건수)"""
        params: dict[str, str | int] = {"page": page, "perPage": per_page, "returnType": "JSON", "serviceKey": self.api_key}
        if item_name:
            params["cond[품목명::LIKE]"] = item_name
        for attempt in range(self.retries + 1):
            try:
                res = httpx.get(self.url, params=params, timeout=self.timeout)
                res.raise_for_status()
                body = res.json()
                return body.get("data") or [], int(body.get("matchCount") or 0)
            except httpx.HTTPError as e:
                if attempt == self.retries:
                    # 요청 주소에 키가 들어가므로 원래 예외(주소 포함)를 잇지 않는다 (부르는 쪽이 traceback을 로그에 남김)
                    status = f"HTTP {e.response.status_code}" if isinstance(e, httpx.HTTPStatusError) else type(e).__name__
                    raise AppError("PUBLIC_API_ERROR", f"동물용 약 API 호출 실패: {status}", 502) from None
                time.sleep(2**attempt)
        raise AssertionError("unreachable")

    def search_by_name(self, item_name: str, limit: int = 30) -> list[FetchedDrug]:
        """제품명에 검색어가 들어간 약 (의료기기 제외)."""
        rows, _ = self.fetch(1, limit, item_name)
        clean = [{k.strip(): str(v if v is not None else "").strip() for k, v in r.items()} for r in rows]
        return [d for d in map(parse_row, clean) if d]

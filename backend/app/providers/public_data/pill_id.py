"""식약처 의약품 낱알식별 정보 API 클라이언트 (공공데이터포털, MdcinGrnIdntfcInfoService03).

알약의 각인(PRINT_FRONT·PRINT_BACK)·모양·색·분할선·제형과 식약처 알약 사진 주소를 준다.
각인·모양·색으로 거르는 요청변수가 없어(넣어도 전체 25,554건이 나옴, 2026-12-18 실측) 전체를 페이지로 받아 DB에 넣는다.
한 번에 500건, 1~2.6초(실측) → 전체 52번, 1~2분.
"""

import time

import httpx

from app.core.exceptions import AppError
from app.providers.public_data.base import PillIdClient
from app.providers.public_data.e_drug import clean_text
from app.schemas.pill import PillIdentity

LIST_OP = "getMdcinGrnIdntfcInfoList03"
# 한 페이지 최대 건수 (500건까지 받아짐, 실측)
MAX_ROWS = 500
# 일시 오류 때 다시 시도하는 횟수
_RETRIES = 3


def _text(item: dict, key: str) -> str:
    value = item.get(key)
    if value is None:
        return ""
    return clean_text(str(value)).strip()


def to_identity(item: dict) -> PillIdentity | None:
    """API 응답 한 건 → PillIdentity. 품목일련번호가 없으면 None."""
    item_seq = _text(item, "ITEM_SEQ")
    if not item_seq:
        return None
    return PillIdentity(
        item_seq=item_seq,
        item_name=_text(item, "ITEM_NAME"),
        entp_name=_text(item, "ENTP_NAME"),
        print_front=_text(item, "PRINT_FRONT"),
        print_back=_text(item, "PRINT_BACK"),
        drug_shape=_text(item, "DRUG_SHAPE"),
        color_front=_text(item, "COLOR_CLASS1"),
        color_back=_text(item, "COLOR_CLASS2"),
        line_front=_text(item, "LINE_FRONT"),
        line_back=_text(item, "LINE_BACK"),
        form_name=_text(item, "FORM_CODE_NAME"),
        chart=_text(item, "CHART"),
        image_url=_text(item, "ITEM_IMAGE"),
        etc_otc=_text(item, "ETC_OTC_NAME"),
        class_name=_text(item, "CLASS_NAME"),
        change_date=_text(item, "CHANGE_DATE"),
    )


class PillIdApiClient(PillIdClient):
    def __init__(self, base_url: str, api_key: str, timeout: float, transport: httpx.BaseTransport | None = None) -> None:
        self.url = f"{base_url.rstrip('/')}/{LIST_OP}"
        self.api_key = api_key
        self.timeout = timeout
        self.transport = transport  # 테스트용 가짜 응답

    def fetch_page(self, page: int, rows: int = MAX_ROWS) -> tuple[int, list[PillIdentity]]:
        params = {"serviceKey": self.api_key, "type": "json", "pageNo": page, "numOfRows": min(rows, MAX_ROWS)}
        last: Exception | None = None
        for attempt in range(_RETRIES):
            try:
                with httpx.Client(timeout=self.timeout, transport=self.transport) as client:
                    res = client.get(self.url, params=params)
                if res.status_code != 200:
                    # 주소에 키가 들어 있어 예외를 잇지 않고 상태만 남긴다
                    raise AppError("PILL_ID_API_ERROR", f"낱알식별 API가 오류를 돌려줬습니다 (HTTP {res.status_code}).", 502)
                body = res.json().get("body") or {}
                items = body.get("items") or []
                pills = [p for p in (to_identity(i) for i in items) if p]
                return int(body.get("totalCount") or 0), pills
            except AppError:
                raise
            except (httpx.HTTPError, ValueError) as exc:
                last = exc
                time.sleep(1 + attempt * 2)
        raise AppError(
            "PILL_ID_API_ERROR", f"낱알식별 API에 연결할 수 없습니다 ({type(last).__name__}).", 502
        ) from None

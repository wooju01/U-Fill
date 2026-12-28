"""식약처 e약은요(의약품개요정보) API 클라이언트 (공공데이터포털 15075057).

목록 조회(getDrbEasyDrugList)로 페이지 단위로 받아 오고, 항목을 U-Fill의 6개 항목(section)으로 나눈다.
"""

import html
import re
from dataclasses import dataclass, field
from datetime import date

import httpx

from app.core.exceptions import AppError
from app.schemas.drugs import DrugSection

SOURCE = "식약처 e약은요"

# API 필드 → 항목 종류. 같은 종류에 필드가 여럿이면 순서대로 이어 붙인다.
_FIELD_TO_SECTION: list[tuple[str, str]] = [
    ("efcyQesitm", "효능"),
    ("useMethodQesitm", "사용법"),
    ("atpnWarnQesitm", "주의사항"),
    ("atpnQesitm", "주의사항"),
    ("intrcQesitm", "상호작용"),
    ("seQesitm", "부작용"),
    ("depositMethodQesitm", "보관법"),
]


@dataclass(frozen=True)
class FetchedDrug:
    """API에서 받은 약 하나 (DB 저장 전)."""

    item_code: str  # 품목기준코드 (itemSeq)
    product_name: str
    company_name: str | None
    image_url: str | None
    updated_at: date | None
    sections: list[DrugSection] = field(default_factory=list)
    # DUR 품목정보에서 채우는 값 (e약은요에는 없음)
    ingredients: list[str] = field(default_factory=list)
    efficacy_group: str | None = None  # 약효 분류 (예: 진해거담제)
    etc_otc: str | None = None  # 전문의약품 / 일반의약품
    narcotic_kind: str | None = None  # 마약류 구분 (허가정보에서만, ''이면 마약류 아님)
    permit_status: str | None = None  # 동물용 약: 최신 허가 목록에 있는지 (animal_csv.LISTED / UNLISTED)


@dataclass(frozen=True)
class FetchedPage:
    total_count: int
    items: list[FetchedDrug]


def clean_text(value: str | None) -> str:
    """HTML 태그·엔티티를 지우고 줄바꿈은 문단 단위로 정리한다."""
    if not value:
        return ""
    text = html.unescape(re.sub(r"<[^>]+>", " ", value))
    lines = [re.sub(r"[ \t ]+", " ", line).strip() for line in text.splitlines()]
    return "\n".join(line for line in lines if line)


def parse_date(value: str | None) -> date | None:
    digits = re.sub(r"\D", "", value or "")
    if len(digits) < 8:
        return None
    try:
        return date(int(digits[:4]), int(digits[4:6]), int(digits[6:8]))
    except ValueError:
        return None


def parse_item(item: dict) -> FetchedDrug:
    """API 응답 item 하나를 FetchedDrug로 바꾼다."""
    merged: dict[str, list[str]] = {}
    for field_name, section_type in _FIELD_TO_SECTION:
        body = clean_text(item.get(field_name))
        if body:
            merged.setdefault(section_type, []).append(body)
    sections = [
        DrugSection(section_type=st, body="\n".join(parts), source=SOURCE)  # type: ignore[arg-type]
        for st, parts in merged.items()
    ]
    return FetchedDrug(
        item_code=str(item["itemSeq"]),
        product_name=clean_text(item.get("itemName")) or str(item["itemSeq"]),
        company_name=clean_text(item.get("entpName")) or None,
        image_url=item.get("itemImage") or None,
        updated_at=parse_date(item.get("updateDe")) or parse_date(item.get("openDe")),
        sections=sections,
    )


class EDrugApiClient:
    def __init__(self, base_url: str, api_key: str, timeout: float) -> None:
        if not base_url or not api_key:
            raise AppError("CONFIG_MISSING", "E_DRUG_API_URL과 DATA_GO_KR_API_KEY를 .env에 설정하세요.", 500)
        self.base_url = base_url
        self.api_key = api_key
        self.timeout = timeout

    def search_by_name(self, item_name: str, limit: int = 30) -> list[FetchedDrug]:
        """제품명(부분 일치)으로 찾는다 (검색 화면의 즉시 조회용)."""
        return self.fetch_page(1, limit, item_name).items

    def fetch_page(self, page_no: int, num_of_rows: int = 100, item_name: str | None = None) -> FetchedPage:
        params = {"serviceKey": self.api_key, "type": "json", "pageNo": page_no, "numOfRows": num_of_rows}
        if item_name:
            params["itemName"] = item_name
        try:
            res = httpx.get(self.base_url, params=params, timeout=self.timeout)
            res.raise_for_status()
            payload = res.json()
        except (httpx.HTTPError, ValueError) as e:
            # 키가 틀리면 XML 오류 본문이 오므로 JSON 파싱도 실패로 본다
            # 요청 주소에 키가 들어가므로 원래 예외(주소 포함)를 잇지 않는다
            status = f"HTTP {e.response.status_code}" if isinstance(e, httpx.HTTPStatusError) else type(e).__name__
            raise AppError("PUBLIC_API_ERROR", f"e약은요 API 호출 실패: {status}", 502) from None

        header = payload.get("header", {})
        if header.get("resultCode") != "00":
            raise AppError("PUBLIC_API_ERROR", f"e약은요 API 오류: {header.get('resultMsg')}", 502)
        body = payload.get("body", {})
        items = body.get("items") or []
        return FetchedPage(total_count=int(body.get("totalCount", 0)), items=[parse_item(i) for i in items])

"""식약처 DUR 품목정보 API 클라이언트 (공공데이터포털 15059486, DURPrdlstInfoService03).

e약은요에 없는 약(대부분 전문의약품, 약 2만 3천 건)을 보강한다.
- 품목 목록(getDurPrdlstInfoList03): 제품명·업체·성분·약효 분류·보관법·DUR 유형
- 유형별 상세(임부금기·노인주의 등): 성분과 금기 내용 → '주의사항' 항목
병용금기(약 79만 건)는 적재하지 않고, 약 상세 화면에서 그 약 하나만 실시간으로 조회한다(getUsjntTabooInfoList03).
"""

import re
import time
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass

import httpx

from app.core.exceptions import AppError
from app.providers.public_data.e_drug import FetchedDrug, clean_text
from app.schemas.drugs import DrugSection

SOURCE = "식약처 DUR"

# 일시 오류 시 다시 시도하는 횟수
_RETRIES = 4

LIST_OP = "getDurPrdlstInfoList03"
# 병용금기 (약 상세 화면에서 품목기준코드로 실시간 조회)
COMBO_TABOO_OP = "getUsjntTabooInfoList03"
# 병용금기 조회 최대 페이지 수 (한 페이지 100건)
COMBO_TABOO_MAX_PAGES = 10
# 효능군중복 (조합 경고 F09에서 품목기준코드로 실시간 조회)
EFFICACY_DUP_OP = "getEfcyDplctInfoList03"
# 유형별 상세 오퍼레이션 (주의사항 문장을 만든다)
DETAIL_OPS = [
    "getPwnmTabooInfoList03",  # 임부금기
    "getOdsnAtentInfoList03",  # 노인주의
    "getSpcifyAgrdeTabooInfoList03",  # 특정연령대금기
    "getCpctyAtentInfoList03",  # 용량주의
    "getMdctnPdAtentInfoList03",  # 투여기간주의
    "getEfcyDplctInfoList03",  # 효능군중복
    "getSeobangjeongPartitnAtentInfoList03",  # 분할주의
]


@dataclass(frozen=True)
class DurPage:
    total_count: int
    items: list[dict]


def _get(item: dict, key: str) -> str:
    """키 뒤에 공백이 붙어 오는 필드('TYPE_NAME  ')도 있어 공백을 무시하고 찾는다."""
    for k, v in item.items():
        if k.strip() == key:
            return clean_text(v) if isinstance(v, str) else ("" if v is None else str(v))
    return ""


def parse_ingredients(material_name: str) -> list[str]:
    """'에페드린염산염,,40,밀리그램,KP,/카페인,,…' → ['에페드린염산염', '카페인'] (순서 유지, 중복 제거)."""
    names = [part.split(",")[0].strip() for part in material_name.split("/")]
    return list(dict.fromkeys(n for n in names if n))


def parse_class_name(class_no: str) -> str | None:
    """'[222]진해거담제' → '진해거담제'."""
    name = re.sub(r"^\[[^\]]*\]\s*", "", class_no).strip()
    return name or None


def detail_sentence(row: dict) -> str:
    """유형별 상세 한 줄 → '[임부금기] 아미노필린 성분. 동물실험에서 …'."""
    type_name = _get(row, "TYPE_NAME")
    ingr = _get(row, "INGR_NAME") or _get(row, "INGR_KOR_NAME")
    parts = [f"[{type_name}]"]
    if ingr:
        parts.append(f"{ingr} 성분.")
    effect = _get(row, "EFFECT_NAME")
    if effect:
        sers = _get(row, "SERS_NAME")
        parts.append(f"효능군 '{effect}'{f'({sers})' if sers else ''} — 같은 효능군 약과 함께 먹지 않도록 주의.")
    content = _get(row, "PROHBT_CONTENT")
    if content:
        parts.append(content)
    return " ".join(parts)


def build_drug(item: dict, details: list[str]) -> FetchedDrug:
    """품목 한 건 + 유형별 상세 문장 → FetchedDrug (성분·약효 분류·전문/일반 포함)."""
    ingredients = parse_ingredients(_get(item, "MATERIAL_NAME"))
    class_name = parse_class_name(_get(item, "CLASS_NO"))
    etc_otc = _get(item, "ETC_OTC_CODE") or None

    sections: list[DrugSection] = []
    efficacy = []
    if class_name:
        efficacy.append(f"약효 분류: {class_name}.")
    if etc_otc:
        efficacy.append(f"{etc_otc}.")
    if ingredients:
        efficacy.append(f"성분: {', '.join(ingredients)}.")
    if efficacy:
        sections.append(DrugSection(section_type="효능", body=" ".join(efficacy), source=SOURCE))

    cautions = list(dict.fromkeys(details))
    if not cautions and (types := _get(item, "TYPE_NAME")):
        cautions = [f"DUR 주의 유형: {types.replace(',', ', ')}."]  # 상세가 없는 유형(첨가제주의 등)
    if cautions:
        sections.append(DrugSection(section_type="주의사항", body="\n".join(cautions), source=SOURCE))

    storage = " ".join(x for x in [_get(item, "STORAGE_METHOD").rstrip(","), _get(item, "VALID_TERM")] if x)
    if storage:
        sections.append(DrugSection(section_type="보관법", body=storage, source=SOURCE))

    return FetchedDrug(
        item_code=_get(item, "ITEM_SEQ"),
        product_name=_get(item, "ITEM_NAME") or _get(item, "ITEM_SEQ"),
        company_name=_get(item, "ENTP_NAME") or None,
        image_url=None,
        updated_at=None,
        sections=sections,
        ingredients=ingredients,
        efficacy_group=class_name,
        etc_otc=etc_otc,
    )


def _error_text(error: Exception) -> str:
    """키가 든 요청 주소 없이 오류 종류만 (HTTP 오류면 상태 코드도). 403은 대개 그 서비스에 활용신청이 안 된 키."""
    if isinstance(error, httpx.HTTPStatusError):
        return f"HTTP {error.response.status_code}"
    return type(error).__name__


class DurApiClient:
    def __init__(self, base_url: str, api_key: str, timeout: float, retries: int = _RETRIES) -> None:
        if not base_url or not api_key:
            raise AppError("CONFIG_MISSING", "DUR_API_URL과 DUR_API_KEY를 .env에 설정하세요.", 500)
        self.base_url = base_url.rstrip("/")
        self.api_key = api_key
        self.timeout = timeout
        self.retries = retries

    def fetch(
        self, op: str, page_no: int, num_of_rows: int = 100, item_name: str | None = None, item_seq: str | None = None
    ) -> DurPage:
        params = {"serviceKey": self.api_key, "type": "json", "pageNo": page_no, "numOfRows": num_of_rows}
        if item_name:
            params["itemName"] = item_name  # 부분 일치
        if item_seq:
            params["itemSeq"] = item_seq  # 품목기준코드 (정확히 일치)
        # 공공 API가 가끔 일시적인 오류(5xx)를 내서 잠깐 쉬고 몇 번 다시 시도한다
        for attempt in range(self.retries):
            try:
                res = httpx.get(f"{self.base_url}/{op}", params=params, timeout=self.timeout)
                res.raise_for_status()
                payload = res.json()
                break
            except (httpx.HTTPError, ValueError) as e:
                if attempt == self.retries - 1:
                    # 요청 주소에 키가 들어가므로 원래 예외(주소 포함)를 잇지 않는다 — 로그 traceback에 키가 남았음
                    raise AppError("PUBLIC_API_ERROR", f"DUR API 호출 실패({op}): {_error_text(e)}", 502) from None
                time.sleep(2 * (attempt + 1))
        header = payload.get("header", {})
        if header.get("resultCode") != "00":
            raise AppError("PUBLIC_API_ERROR", f"DUR API 오류({op}): {header.get('resultMsg')}", 502)
        body = payload.get("body", {})
        return DurPage(total_count=int(body.get("totalCount", 0)), items=body.get("items") or [])

    def fetch_details(self, item_name: str | None = None, rows: int = 500) -> dict[str, list[str]]:
        """유형별 상세를 모두 받아 품목기준코드 → 주의 문장 목록으로 모은다. item_name이 있으면 그 이름만."""
        def fetch_op(op: str) -> list[dict]:
            rows_all, page = [], 1
            while True:
                result = self.fetch(op, page, rows, item_name)
                rows_all.extend(result.items)
                if page * rows >= result.total_count or not result.items:
                    return rows_all
                page += 1

        # 유형 7개를 동시에 받는다 (하나씩 받으면 검색 화면에서 수 초가 더 걸림)
        with ThreadPoolExecutor(max_workers=len(DETAIL_OPS)) as pool:
            results = list(pool.map(fetch_op, DETAIL_OPS))
        details: dict[str, list[str]] = {}
        for op_rows in results:
            for row in op_rows:
                details.setdefault(_get(row, "ITEM_SEQ"), []).append(detail_sentence(row))
        return details

    def fetch_combo_taboos(self, item_seq: str) -> tuple[list[dict], int]:
        """품목기준코드 하나의 병용금기 행(상대 약 제품별 한 줄)과 전체 건수.

        건수가 많으면 COMBO_TABOO_MAX_PAGES 페이지까지만 받는다 (나머지 페이지는 동시에).
        """
        first = self.fetch(COMBO_TABOO_OP, 1, 100, item_seq=item_seq)
        pages = min(-(-first.total_count // 100), COMBO_TABOO_MAX_PAGES)
        rows = list(first.items)
        if pages > 1:
            with ThreadPoolExecutor(max_workers=min(pages - 1, 5)) as pool:
                for page in pool.map(lambda n: self.fetch(COMBO_TABOO_OP, n, 100, item_seq=item_seq), range(2, pages + 1)):
                    rows += page.items
        return rows, first.total_count

    def fetch_ingredients(self, item_seq: str) -> list[str]:
        """품목기준코드 하나의 성분 이름들 (DUR 품목정보 MATERIAL_NAME). 같은 성분 중복 판정용. 없으면 빈 목록."""
        page = self.fetch(LIST_OP, 1, 5, item_seq=item_seq)
        for item in page.items:
            if _get(item, "ITEM_SEQ") in ("", item_seq):
                return parse_ingredients(_get(item, "MATERIAL_NAME"))
        return []

    def fetch_etc_otc(self, item_seq: str) -> str:
        """품목기준코드 하나의 전문/일반 구분 ('전문의약품'·'일반의약품', DUR 품목정보 ETC_OTC_CODE). 없으면 ''."""
        page = self.fetch(LIST_OP, 1, 5, item_seq=item_seq)
        for item in page.items:
            if _get(item, "ITEM_SEQ") in ("", item_seq):
                return _get(item, "ETC_OTC_CODE")
        return ""

    def fetch_efficacy_groups(self, item_seq: str) -> list[str]:
        """품목기준코드 하나의 DUR 효능군 이름들 ('해열진통소염제' 등). 효능군중복 대상이 아니면 빈 목록."""
        page = self.fetch(EFFICACY_DUP_OP, 1, 100, item_seq=item_seq)
        return list(dict.fromkeys(g for row in page.items if (g := _get(row, "EFFECT_NAME"))))

    def search_list(self, item_name: str, limit: int = 30) -> list[FetchedDrug]:
        """제품명으로 품목 목록만 받는다 (유형별 상세 없이, 빠름). 주의사항은 'DUR 주의 유형'만 들어간다."""
        return [build_drug(i, []) for i in self.fetch(LIST_OP, 1, limit, item_name).items]

    def quick(self) -> "DurQuickSearch":
        """스트리밍 검색용: search_by_name이 목록만 받는 클라이언트."""
        return DurQuickSearch(self)

    def search_by_name(self, item_name: str, limit: int = 30) -> list[FetchedDrug]:
        """제품명(부분 일치)으로 품목과 상세를 받아 온다 (검색 화면의 즉시 조회용)."""
        result = self.fetch(LIST_OP, 1, limit, item_name)
        if not result.items:
            return []
        details = self.fetch_details(item_name, rows=100)
        return [build_drug(i, details.get(_get(i, "ITEM_SEQ"), [])) for i in result.items]



class DurQuickSearch:
    """DurApiClient.search_list를 search_by_name 이름으로 쓰게 하는 감싸개 (화면에 먼저 보여 줄 때)."""

    def __init__(self, client: DurApiClient) -> None:
        self.client = client

    def search_by_name(self, item_name: str, limit: int = 30) -> list[FetchedDrug]:
        return self.client.search_list(item_name, limit)


def group_combo_taboos(rows: list[dict]) -> list[dict]:
    """병용금기 행을 상대 성분·금기 사유별로 묶는다.

    API는 상대 '제품'마다 한 줄이라 같은 성분이 수십 줄 반복된다.
    → [{"ingredient", "ingredient_en", "reason", "products": [제품명…]}], 성분 이름순.
    """
    groups: dict[tuple[str, str], dict] = {}
    for row in rows:
        ingr = _get(row, "MIXTURE_INGR_KOR_NAME")
        if not ingr:
            continue
        reason = _get(row, "PROHBT_CONTENT")
        g = groups.setdefault(
            (ingr, reason),
            {"ingredient": ingr, "ingredient_en": _get(row, "MIXTURE_INGR_ENG_NAME") or None, "reason": reason, "products": []},
        )
        product = _get(row, "MIXTURE_ITEM_NAME")
        if product and product not in g["products"]:
            g["products"].append(product)
    return sorted(groups.values(), key=lambda g: g["ingredient"])

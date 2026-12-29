"""식약처 공공데이터 API로 약 설명서를 찾는다 (공공데이터포털, DATA_GO_KR_API_KEY).

1) 의약품 제품 허가정보 (getDrugPrdtPrmsnDtlInq): 허가된 약 전부. 전문의약품 포함.
   효능(EE)·용법(UD)·사용상의 주의사항(NB)이 XML 문서로 들어 있어, 주의사항은 조(ARTICLE) 제목으로 부작용·상호작용을 나눈다
2) DUR 품목정보: 허가정보에 없을 때. 약효 분류·성분·DUR 주의사항
3) e약은요 (getDrbEasyDrugList): DUR에도 없을 때. 일반의약품. 항목별 필드가 있어 그대로 쓴다

질문에서 뽑은 약 이름 후보(최근 말부터)마다 1 → 2 → 3 순서로 찾고, 처음 찾은 결과를 돌려준다.
물어본 항목(부작용 등)이 그 자료에 없으면 다음 자료에서 같은 약을 더 찾는다.
키가 없거나, 허가정보 활용신청이 아직 반영되지 않아(403) 실패하면 그 단계는 건너뛴다.
"""

import html
import logging
import re
import time
from collections.abc import Sequence
from dataclasses import replace
from typing import Any

import httpx

from app.core.exceptions import AppError
from app.providers.drug_label.base import CancelledPermit, DrugLabel, DrugLabelProvider, LabelList, LabelSection, PermitSearch
from app.providers.public_data.dur import SOURCE as DUR_SOURCE
from app.providers.public_data.dur import DurApiClient
from app.providers.public_data.e_drug import FetchedDrug, parse_date
from app.providers.web_search.text import keywords

logger = logging.getLogger(__name__)

E_DRUG_SOURCE = "식약처 e약은요"
PERMIT_SOURCE = "식약처 의약품 제품 허가정보"
# 의약품안전나라 약 상세 화면 (품목기준코드)
DETAIL_URL = "https://nedrug.mfds.go.kr/pbp/CCBBB01/getItemDetail?itemSeq={}"

# e약은요 필드 → 항목 종류 (같은 종류가 여럿이면 순서대로 이어 붙인다)
_E_DRUG_FIELDS: tuple[tuple[str, str], ...] = (
    ("efcyQesitm", "효능"),
    ("useMethodQesitm", "사용법"),
    ("atpnWarnQesitm", "주의사항"),
    ("atpnQesitm", "주의사항"),
    ("intrcQesitm", "상호작용"),
    ("seQesitm", "부작용"),
    ("depositMethodQesitm", "보관법"),
)

# 사용상의 주의사항 조 제목 → 항목 종류 (맞는 것이 없으면 주의사항)
_ARTICLE_TYPES: tuple[tuple[re.Pattern[str], str], ...] = (
    # 일반의약품은 '다음과 같은 경우 이 약의 복용을 즉각 중지하고 … 상의할 것' 조에 부작용이 있다 (실측: 타이레놀·게보린·판콜)
    (re.compile(r"이상\s*반응|부작용|즉각\s*중지"), "부작용"),
    (re.compile(r"상호\s*작용|다음의\s*약"), "상호작용"),
    (re.compile(r"보관|취급|저장"), "보관법"),
)
# 같이 먹는 약 이야기가 든 줄
_TOGETHER = re.compile(r"상호\s*작용|병용|함께\s*(?:복용|투여)|약물을\s*복용|알코올을\s*투여")

_CDATA = re.compile(r"<!\[CDATA\[(.*?)\]\]>", re.S)
_TAG = re.compile(r"<[^>]+>")
# 조(ARTICLE): 내용이 제목에만 있는 경우(<ARTICLE title="..."/>)도 있다
_ARTICLE = re.compile(r'<ARTICLE\s+title="([^"]*)"[^>]*?(?:/>|>(.*?)</ARTICLE>)', re.S)


def clean_text(value: str | None) -> str:
    """HTML/XML 태그·기호를 지우고 줄마다 공백을 정리한다."""
    if not value:
        return ""
    text = _CDATA.sub(lambda m: m.group(1), value)
    text = html.unescape(_TAG.sub("\n", text))
    lines = (re.sub(r"\s+", " ", line).strip() for line in text.splitlines())
    return "\n".join(line for line in lines if line)


def _items(data: Any) -> list[dict]:
    """공공데이터 응답의 body.items를 꺼낸다 ({"item": {...}}로 한 번 더 감싼 형식도 처리)."""
    if not isinstance(data, dict):
        return []
    items = (data.get("body") or {}).get("items") or []
    if isinstance(items, dict):  # {"item": [...]} 형식
        items = items.get("item") or []
    if isinstance(items, dict):
        items = [items]
    return [i.get("item", i) if isinstance(i, dict) else {} for i in items if isinstance(i, dict)]


def parse_e_drug(data: Any) -> list[DrugLabel]:
    labels = []
    for item in _items(data):
        name = clean_text(item.get("itemName"))
        sections = [
            LabelSection(section_type, body)
            for field, section_type in _E_DRUG_FIELDS
            if (body := clean_text(item.get(field)))
        ]
        if name and sections:
            labels.append(
                DrugLabel(
                    name,
                    clean_text(item.get("entpName")),
                    E_DRUG_SOURCE,
                    DETAIL_URL.format(item.get("itemSeq", "")),
                    sections,
                    item_code=str(item.get("itemSeq") or ""),
                    image_url=item.get("itemImage") or None,
                    updated_at=parse_date(item.get("updateDe")) or parse_date(item.get("openDe")),
                )
            )
    return labels


def parse_permit_doc(doc: str | None, default_type: str) -> list[LabelSection]:
    """허가정보 XML 문서(EE/UD/NB)를 항목으로 나눈다.

    조(ARTICLE) 제목에 내용이 들어 있는 경우가 많아 제목도 본문으로 쓴다.
    주의사항(NB)은 조 제목으로 부작용·상호작용을 나누고, 효능·용법은 한 항목으로 합친다.
    """
    if not doc:
        return []
    articles = [(clean_text(title), clean_text(content)) for title, content in _ARTICLE.findall(doc)]
    if not articles:
        body = clean_text(doc)
        return [LabelSection(default_type, body)] if body else []
    sections = []
    for title, body in articles:
        text = f"{title} {body}".strip()
        if not text:
            continue
        section_type = default_type
        if default_type == "주의사항":
            section_type = next((t for p, t in _ARTICLE_TYPES if p.search(title)), "주의사항")
        sections.append(LabelSection(section_type, text))
    if default_type == "주의사항" and not any(s.section_type == "상호작용" for s in sections):
        if together := _together_lines(articles):
            sections.append(LabelSection("상호작용", together))
    return sections


def _together_lines(articles: list[tuple[str, str]]) -> str:
    """'상호작용' 조가 없는 설명서에서 같이 먹는 약 이야기가 든 줄을 원문 그대로 모은다.

    일반의약품은 '복용하지 말 것'·'상의할 것' 조에 약 이름이 흩어져 있다 (실측: 타이레놀정의 바르비탈계·와파린).
    금지인지 상의인지 알 수 있게 그 조의 제목을 앞에 붙인다.
    """
    lines = []
    for title, body in articles:
        head = re.sub(r"^\d+\.\s*", "", title)
        for line in body.splitlines():
            if _TOGETHER.search(line) and len(line) > 10:
                lines.append(f"{head}: {line}" if "사람" in head or "환자" in head else line)
    return "\n".join(lines)


# 허가 상태 (CANCEL_NAME). 이 값이 아니면 취소·취하·유효기간만료된 약 (실측: '은엑손연질캡슐' 유효기간만료)
ACTIVE_PERMIT = "정상"


def _cancel_state(item: dict) -> str:
    state = clean_text(item.get("CANCEL_NAME"))
    return "" if state == ACTIVE_PERMIT else state


def _cancel_date(item: dict) -> str | None:
    day = re.sub(r"\D", "", str(item.get("CANCEL_DATE") or ""))
    return day if len(day) == 8 else None


def parse_cancelled(data: Any) -> list[CancelledPermit]:
    """허가정보 응답에서 허가가 끝난 약의 이름·상태·날짜 (실측: 알비스정 '취하' 20240207)."""
    found = []
    for item in _items(data):
        name, state = clean_text(item.get("ITEM_NAME")), _cancel_state(item)
        if name and state:
            found.append(CancelledPermit(name, state, _cancel_date(item)))
    return found


def permit_ingredients(material: str | None) -> tuple[str, ...]:
    """허가정보 MATERIAL_NAME → 주성분 이름들 (순서 유지, 중복 제거).

    '총량 : 1정 중|성분명 : 아세트아미노펜|분량 : 300|단위 : 밀리그램|…;총량 : …|성분명 : 카페인무수물|…' → ('아세트아미노펜', '카페인무수물')
    """
    names = []
    for block in (material or "").split(";"):
        for cell in block.split("|"):
            key, _, value = cell.partition(":")
            if key.strip() == "성분명" and value.strip():
                names.append(value.strip())
    return tuple(dict.fromkeys(names))


def parse_permit(data: Any, active_only: bool = False) -> list[DrugLabel]:
    """허가정보 응답 → 설명서. active_only면 허가가 살아 있는 약만 (취소·취하·유효기간만료 뺌)."""
    labels = []
    for item in _items(data):
        if active_only and _cancel_state(item):
            continue
        name = clean_text(item.get("ITEM_NAME"))
        sections = (
            parse_permit_doc(item.get("EE_DOC_DATA"), "효능")
            + parse_permit_doc(item.get("UD_DOC_DATA"), "사용법")
            + parse_permit_doc(item.get("NB_DOC_DATA"), "주의사항")
        )
        if name and sections:
            labels.append(
                DrugLabel(
                    name,
                    clean_text(item.get("ENTP_NAME")),
                    PERMIT_SOURCE,
                    DETAIL_URL.format(item.get("ITEM_SEQ", "")),
                    sections,
                    prescription="전문" in clean_text(item.get("ETC_OTC_CODE")),
                    item_code=str(item.get("ITEM_SEQ") or ""),
                    etc_otc=clean_text(item.get("ETC_OTC_CODE")),
                    narcotic=clean_text(item.get("NARCOTIC_KIND_CODE")),
                    ingredients=permit_ingredients(item.get("MATERIAL_NAME")),
                    cancelled=_cancel_state(item),
                    cancelled_date=_cancel_date(item) if _cancel_state(item) else None,
                )
            )
    return labels


# 이 글자 수보다 짧은 검색어는 제품명이 그 글자로 시작할 때만 쓴다
# (실측: '머리가 어지러워'의 '머리'로 찾아 이름 중간에 '머리'가 든 둥근머리버물리겔(벌레 물린 데 바르는 약)을 근거로 씀)
_SHORT_WORD = 3


def rank(labels: list[DrugLabel], keyword: str) -> list[DrugLabel]:
    """약 이름이 검색어로 시작하는 제품을 앞에 둔다 ("타이레놀" → 타이레놀정이 어린이타이레놀보다 먼저).
    짧은 검색어(2글자)는 이름 중간에만 든 제품을 버린다.
    허가가 끝난 약은 같은 이름(함량만 다름)의 살아 있는 약이 있으면 뒤로 보낸다. 이름이 다른 약보다 뒤로 보내지는 않는다
    (실측: '알비스' → 취하된 알비스정 대신 혈압약 알비스톨정으로 답하지 않게).
    이름이 검색어로 시작하지 않는 약끼리는 살아 있는 약 먼저 (실측: '와파린' → 취하된 제일와파린정보다 쿠파린정)."""
    if len(keyword) < _SHORT_WORD:
        labels = [label for label in labels if label.product_name.replace(" ", "").startswith(keyword)]
    alive = {_plain_name(label.product_name) for label in labels if not label.cancelled}
    return sorted(
        labels,
        key=lambda label: (
            not label.product_name.startswith(keyword),
            bool(label.cancelled)
            and (_plain_name(label.product_name) in alive or not label.product_name.startswith(keyword)),
        ),
    )


def _fullest(results: list[list[DrugLabel]], need: Sequence[str]) -> list[DrugLabel]:
    """자료별 결과 중 물어본 항목을 가장 많이 가진 것 (같으면 앞 자료)."""
    best = max(results, key=lambda labels: sum(bool(labels[0].section(t)) for t in need))
    # e약은요에는 전문의약품 표시가 없다. 앞 자료에서 알았으면 이어받는다 ('임의로 끊지 마세요' 안내가 빠지지 않게)
    if any(labels[0].prescription for labels in results) and not best[0].prescription:
        best = [replace(best[0], prescription=True), *best[1:]]
    return best


def _plain_name(name: str) -> str:
    """함량·괄호 앞까지의 이름 ('알비스톨정5밀리그램(…)' → '알비스톨정')."""
    return re.split(r"[\d(]", name.replace(" ", ""), maxsplit=1)[0]


def name_candidates(query: str) -> list[str]:
    """검색할 약 이름 후보. 함량이 붙은 이름은 함량을 뺀 이름도 뒤에 넣는다.

    실측: '타이레놀정500밀리그램'은 식약처 제품명이 '…밀리그람'이라 0건. '타이레놀정'으로는 찾는다.
    """
    out: list[str] = []
    for word in keywords(query):
        out.append(word)
        base = re.split(r"\d", word, maxsplit=1)[0]
        if re.search(r"\d", word) and len(base) >= 2 and base not in out:
            out.append(base)
    return list(dict.fromkeys(out))


def _dur_label(drug: FetchedDrug) -> DrugLabel:
    """DUR 품목을 채팅이 쓰는 설명서 모양으로."""
    return DrugLabel(
        drug.product_name,
        drug.company_name or "",
        DUR_SOURCE,
        DETAIL_URL.format(drug.item_code),
        [LabelSection(s.section_type, s.body) for s in drug.sections],
        prescription="전문" in (drug.etc_otc or ""),
        item_code=drug.item_code,
        etc_otc=drug.etc_otc or "",
        ingredients=tuple(drug.ingredients or ()),
    )


# 허가정보 다시 부르기: 뒤 단계(DUR·e약은요, 실측 1~2초)에 남길 시간과, 이보다 적게 남으면 다시 부르지 않는 시간(초)
_RETRY_RESERVE = 5.0
_RETRY_MIN = 5.0


class MfdsDrugLabel(DrugLabelProvider):
    def __init__(
        self,
        e_drug_url: str,
        permit_url: str,
        api_key: str,
        timeout: float,
        transport: httpx.BaseTransport | None = None,
        dur: DurApiClient | None = None,
    ) -> None:
        self._e_drug_url = e_drug_url
        self._permit_url = permit_url
        self._key = api_key
        self._timeout = timeout
        self._dur = dur  # 없으면 DUR은 건너뛴다
        self._transport = transport  # 테스트에서 가짜 응답을 넣을 때

    def lookup(self, query: str, max_results: int = 3, need: Sequence[str] = ()) -> list[DrugLabel]:
        """약 이름 후보마다 허가정보 → DUR → e약은요 순서로 찾는다. 앞에서 못 찾았거나 조회가 실패했을 때만 다음을 부른다
        (사용자 결정, 약 봉투와 같은 순서). 허가가 끝난 약도 허가정보에서 찾은 것으로 본다 (채팅이 그 사실을 알린다).

        찾았어도 물어본 항목(need)이 그 자료에 없으면 다음 자료에서 같은 약을 찾는다 (사용자 결정, 실측: '지르텍 부작용'에
        DUR만 찾아 '부작용은 찾은 자료에 없어요'로 끝남). 끝까지 다 갖춘 자료가 없으면 가장 많이 가진 앞 자료를 쓴다."""
        found = LabelList()
        if not self._key:
            return found
        # 약 이름 후보가 여러 개여도 채팅이 너무 오래 멈추지 않도록 전체 시간을 제한한다
        deadline = time.monotonic() + self._timeout * 2
        steps = (
            # 허가정보만 시간 초과·연결 오류면 남은 시간 안에서 한 번 더 부른다 (retry_until)
            lambda word: self._fetch(self._permit_url, {"item_name": word}, parse_permit, word, retry_until=deadline),
            self._fetch_dur,
            lambda word: self._fetch(self._e_drug_url, {"itemName": word}, parse_e_drug, word),
        )
        for word in name_candidates(query):
            partial: list[list[DrugLabel]] = []  # 약은 찾았지만 물어본 항목이 모자란 자료
            for step in steps:
                if time.monotonic() > deadline:
                    logger.warning("식약처 약 정보 조회 시간 초과로 중단")
                    found.failed = True
                    return _fullest(partial, need)[:max_results] if partial else found
                labels = step(word)
                if labels is None:
                    found.failed = True  # 없는 약인지 확인하지 못함
                    continue
                if partial:  # 앞 자료에서 찾은 바로 그 약만 쓴다 (이름이 비슷한 다른 약의 부작용을 말하지 않게)
                    name = _plain_name(partial[0][0].product_name)
                    labels = [label for label in labels if _plain_name(label.product_name) == name]
                if not labels:
                    continue
                partial.append(labels)
                if labels[0].cancelled or all(labels[0].section(t) for t in need):
                    break
            if partial:
                return _fullest(partial, need)[:max_results]
        return found

    def _fetch_dur(self, word: str) -> list[DrugLabel] | None:
        """DUR 품목정보 (약효 분류·성분·DUR 주의사항). 설정이 없으면 빈 목록, 실패하면 None."""
        if self._dur is None:
            return []
        try:
            return rank([_dur_label(d) for d in self._dur.search_by_name(word, 5)], word)
        except AppError as error:
            logger.warning("DUR 약 정보 조회 실패: %s", error.message)
            return None

    def find_by_efficacy(self, term: str, max_results: int = 100) -> list[DrugLabel]:
        """e약은요(일반의약품)를 효능 문장(efcyQesitm)으로 찾는다. 실측: '졸음' 4건, '숙취' 9건, '두통' 726건, 0.5초 안팎."""
        if not self._key or not term:
            return []
        with httpx.Client(timeout=self._timeout, transport=self._transport) as client:
            return parse_e_drug(self._get(client, self._e_drug_url, {"efcyQesitm": term, "numOfRows": max_results}))

    def narcotic_kind(self, item_code: str) -> str | None:
        """품목기준코드로 허가정보의 마약류 구분 ('향정' 등, 마약류가 아니면 ''). 못 찾았거나 실패하면 None.

        이미 저장된 약의 마약류 구분을 채우는 스크립트(scripts/backfill_narcotic)가 쓴다. 실측: 스틸녹스정 → '향정'.
        """
        if not self._key or not item_code:
            return None
        with httpx.Client(timeout=self._timeout, transport=self._transport) as client:
            items = _items(self._get(client, self._permit_url, {"item_seq": item_code, "numOfRows": 1}))
        item = next((i for i in items if str(i.get("ITEM_SEQ") or "") == item_code), None)
        return clean_text(item.get("NARCOTIC_KIND_CODE")) if item is not None else None

    def ingredients_of(self, item_code: str) -> list[str] | None:
        """품목기준코드로 주성분 이름들: 허가정보(MATERIAL_NAME) → 없으면 DUR 품목정보. 못 찾았거나 실패하면 None.

        이미 저장된 약의 성분을 채우는 스크립트(scripts/backfill_ingredients)가 쓴다. e약은요에는 성분 칸이 없다.
        """
        if not self._key or not item_code:
            return None
        with httpx.Client(timeout=self._timeout, transport=self._transport) as client:
            items = _items(self._get(client, self._permit_url, {"item_seq": item_code, "numOfRows": 1}))
        item = next((i for i in items if str(i.get("ITEM_SEQ") or "") == item_code), None)
        names = list(permit_ingredients(item.get("MATERIAL_NAME"))) if item is not None else []
        if not names and self._dur is not None:
            try:
                names = self._dur.fetch_ingredients(item_code)
            except Exception:
                logger.warning("DUR 성분 조회 실패")
                names = []
        return names or None

    def etc_otc_of(self, item_code: str) -> str | None:
        """품목기준코드로 전문/일반 구분: 허가정보(ETC_OTC_CODE) → 없으면 DUR 품목정보. 못 찾았거나 실패하면 None.

        e약은요에는 이 칸이 없어 e약은요로만 저장된 약은 비어 있다 (2026-12-29 실측: 이 PC 사람 약 461개 중 177개).
        비어 있는 약을 채우는 스크립트(scripts/backfill_etc_otc)와, 약을 저장한 뒤 뒤에서 채우는 일
        (dependencies.fill_etc_otc_in_background)이 쓴다. 둘 다에 없으면 짐작해 넣지 않는다 (사용자 결정).
        """
        if not self._key or not item_code:
            return None
        with httpx.Client(timeout=self._timeout, transport=self._transport) as client:
            items = _items(self._get(client, self._permit_url, {"item_seq": item_code, "numOfRows": 1}))
        item = next((i for i in items if str(i.get("ITEM_SEQ") or "") == item_code), None)
        value = clean_text(item.get("ETC_OTC_CODE")) if item is not None else ""
        if not value and self._dur is not None:
            try:
                value = self._dur.fetch_etc_otc(item_code)
            except Exception:
                logger.warning("DUR 전문/일반 조회 실패")
                value = ""
        return value or None

    def search_permit(self, name: str, limit: int) -> PermitSearch | None:
        """의약품 제품 허가정보에서 제품명에 이 글자가 들어간 약: 살아 있는 약의 설명서 + 허가가 끝난 약의 이름.
        실패(시간 초과 등)하면 None — '없는 약'과 '확인 못 함'을 나눠 알리려고 (사용자 결정).

        약 봉투 분석이 e약은요·DUR에 없는 약을 찾을 때 쓴다 (사용자 결정, 실측: '엑손SR정'은 허가정보에만 있음).
        """
        if not self._key or not name.strip():
            return None
        with httpx.Client(timeout=self._timeout, transport=self._transport) as client:
            data = self._get(client, self._permit_url, {"item_name": name.strip(), "numOfRows": limit})
        if data is None:
            return None
        return PermitSearch(parse_permit(data, active_only=True), parse_cancelled(data))

    def _fetch(
        self, url: str, params: dict, parse, word: str, retry_until: float | None = None
    ) -> list[DrugLabel] | None:
        """실패(시간 초과 등)하면 None, 없는 약이면 빈 목록. retry_until을 주면 시간 초과·연결 오류일 때 한 번 더 부른다."""
        # 스레드마다 클라이언트를 따로 쓴다
        with httpx.Client(timeout=self._timeout, transport=self._transport) as client:
            data = self._get(client, url, params, retry_until)
        return None if data is None else rank(parse(data), word)

    def _get(
        self, client: httpx.Client, url: str, params: dict, retry_until: float | None = None,
        timeout: float | None = None,
    ) -> Any:
        """실패(키 미등록 403, 시간 초과, 형식 오류)하면 None — 다음 단계로 넘어간다.

        시간 초과·연결 오류는 retry_until(전체 마감)을 받았을 때만 한 번 더 부른다 (2026-12-17 사용자 결정,
        실측: 허가정보 한 번 시간 초과로 와파린+아스피린 답에 상호작용이 빠짐). 뒤 단계(DUR·e약은요)를 부를 시간
        _RETRY_RESERVE를 남기고, 남은 시간이 _RETRY_MIN보다 적으면 다시 부르지 않는다. 403·형식 오류는 다시 불러도 같아서 그대로.
        """
        if not url:
            return None
        query = {"serviceKey": self._key, "type": "json", "numOfRows": 5, **params}
        try:
            res = client.get(url, params=query, timeout=timeout or self._timeout)
            res.raise_for_status()
            return res.json()
        except httpx.TransportError as error:  # 시간 초과·연결 끊김
            logger.warning("식약처 약 정보 조회 실패 (%s): %s", url.rsplit("/", 1)[-1], type(error).__name__)
            left = (retry_until - time.monotonic() - _RETRY_RESERVE) if retry_until else 0
            if left < _RETRY_MIN:
                return None
            logger.info("식약처 약 정보 다시 조회 (%s, 최대 %.0f초)", url.rsplit("/", 1)[-1], min(left, self._timeout))
            return self._get(client, url, params, None, min(left, self._timeout))
        except (httpx.HTTPError, ValueError) as error:
            # 키가 URL에 들어가므로 예외 내용 전체를 남기지 않는다
            logger.warning("식약처 약 정보 조회 실패 (%s): %s", url.rsplit("/", 1)[-1], type(error).__name__)
            return None

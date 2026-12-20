"""식약처 공공데이터 API로 약 설명서를 찾는다 (공공데이터포털, DATA_GO_KR_API_KEY).

1) e약은요 (getDrbEasyDrugList): 일반의약품. 항목별 필드가 있어 그대로 쓴다
2) 의약품 제품 허가정보 (getDrugPrdtPrmsnDtlInq): e약은요에 없을 때. 전문의약품 포함.
   효능(EE)·용법(UD)·사용상의 주의사항(NB)이 XML 문서로 들어 있어, 주의사항은 조(ARTICLE) 제목으로 부작용·상호작용을 나눈다

질문에서 뽑은 약 이름 후보(최근 말부터)마다 1 → 2 순서로 찾고, 처음 찾은 결과를 돌려준다.
키가 없거나, 허가정보 활용신청이 아직 반영되지 않아(403) 실패하면 그 단계는 건너뛴다.
"""

import html
import logging
import re
import time
from concurrent.futures import ThreadPoolExecutor
from typing import Any

import httpx

from app.providers.drug_label.base import DrugLabel, DrugLabelProvider, LabelSection
from app.providers.public_data.e_drug import parse_date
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
    (re.compile(r"이상\s*반응|부작용"), "부작용"),
    (re.compile(r"상호\s*작용"), "상호작용"),
    (re.compile(r"보관|취급"), "보관법"),
)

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
    return sections


# 허가 상태 (CANCEL_NAME). 이 값이 아니면 취소·취하·유효기간만료된 약 (실측: '은엑손연질캡슐' 유효기간만료)
ACTIVE_PERMIT = "정상"


def parse_permit(data: Any, active_only: bool = False) -> list[DrugLabel]:
    """허가정보 응답 → 설명서. active_only면 허가가 살아 있는 약만 (취소·취하·유효기간만료 뺌)."""
    labels = []
    for item in _items(data):
        if active_only and clean_text(item.get("CANCEL_NAME")) not in ("", ACTIVE_PERMIT):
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
                )
            )
    return labels


# 이 글자 수보다 짧은 검색어는 제품명이 그 글자로 시작할 때만 쓴다
# (실측: '머리가 어지러워'의 '머리'로 찾아 이름 중간에 '머리'가 든 둥근머리버물리겔(벌레 물린 데 바르는 약)을 근거로 씀)
_SHORT_WORD = 3


def rank(labels: list[DrugLabel], keyword: str) -> list[DrugLabel]:
    """약 이름이 검색어로 시작하는 제품을 앞에 둔다 ("타이레놀" → 타이레놀정이 어린이타이레놀보다 먼저).
    짧은 검색어(2글자)는 이름 중간에만 든 제품을 버린다."""
    if len(keyword) < _SHORT_WORD:
        labels = [label for label in labels if label.product_name.replace(" ", "").startswith(keyword)]
    return sorted(labels, key=lambda label: not label.product_name.startswith(keyword))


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


class MfdsDrugLabel(DrugLabelProvider):
    def __init__(
        self,
        e_drug_url: str,
        permit_url: str,
        api_key: str,
        timeout: float,
        transport: httpx.BaseTransport | None = None,
    ) -> None:
        self._e_drug_url = e_drug_url
        self._permit_url = permit_url
        self._key = api_key
        self._timeout = timeout
        self._transport = transport  # 테스트에서 가짜 응답을 넣을 때

    def lookup(self, query: str, max_results: int = 3) -> list[DrugLabel]:
        """약 이름 후보마다 e약은요와 허가정보를 **동시에** 부르고, e약은요 결과를 먼저 쓴다.

        차례로 부르면 e약은요가 멈췄을 때 허가정보는 시도도 못 했다 (실측: 공공데이터포털이 20~30초 걸릴 때
        e약은요 시간 초과 → 전체 제한 초과로 중단). 동시에 부르면 둘 중 늦은 쪽만큼만 걸린다.
        """
        if not self._key:
            return []
        # 약 이름 후보가 여러 개여도 채팅이 너무 오래 멈추지 않도록 전체 시간을 제한한다
        deadline = time.monotonic() + self._timeout * 2
        for word in name_candidates(query):
            if time.monotonic() > deadline:
                logger.warning("식약처 약 정보 조회 시간 초과로 중단")
                return []
            pool = ThreadPoolExecutor(max_workers=2)
            e_drug = pool.submit(self._fetch, self._e_drug_url, {"itemName": word}, parse_e_drug, word)
            permit = pool.submit(self._fetch, self._permit_url, {"item_name": word}, parse_permit, word)
            try:
                labels = e_drug.result() or permit.result()
            finally:
                # e약은요에서 찾았으면 허가정보 응답은 기다리지 않는다 (요청은 타임아웃 안에 스스로 끝난다)
                pool.shutdown(wait=False, cancel_futures=True)
            if labels:
                return labels[:max_results]
        return []

    def find_by_efficacy(self, term: str, max_results: int = 100) -> list[DrugLabel]:
        """e약은요(일반의약품)를 효능 문장(efcyQesitm)으로 찾는다. 실측: '졸음' 4건, '숙취' 9건, '두통' 726건, 0.5초 안팎."""
        if not self._key or not term:
            return []
        with httpx.Client(timeout=self._timeout, transport=self._transport) as client:
            return parse_e_drug(self._get(client, self._e_drug_url, {"efcyQesitm": term, "numOfRows": max_results}))

    def search_permit(self, name: str, limit: int) -> list[DrugLabel]:
        """의약품 제품 허가정보에서 제품명에 이 글자가 들어간 약 (허가가 살아 있는 약만). 실패하면 빈 목록.

        약 봉투 분석이 e약은요·DUR에 없는 약을 찾을 때 쓴다 (사용자 결정, 실측: '엑손SR정'은 허가정보에만 있음).
        """
        if not self._key or not name.strip():
            return []
        with httpx.Client(timeout=self._timeout, transport=self._transport) as client:
            data = self._get(client, self._permit_url, {"item_name": name.strip(), "numOfRows": limit})
        return parse_permit(data, active_only=True)

    def _fetch(self, url: str, params: dict, parse, word: str) -> list[DrugLabel]:
        # 스레드마다 클라이언트를 따로 쓴다
        with httpx.Client(timeout=self._timeout, transport=self._transport) as client:
            return rank(parse(self._get(client, url, params)), word)

    def _get(self, client: httpx.Client, url: str, params: dict) -> Any:
        """실패(키 미등록 403, 시간 초과, 형식 오류)하면 None — 다음 단계로 넘어간다.

        시간 초과는 다시 시도하지 않는다 (공공데이터포털이 느릴 때 다시 기다리면 채팅이 두 배로 멈춘다).
        """
        if not url:
            return None
        query = {"serviceKey": self._key, "type": "json", "numOfRows": 5, **params}
        try:
            res = client.get(url, params=query)
            res.raise_for_status()
            return res.json()
        except (httpx.HTTPError, ValueError) as error:
            # 키가 URL에 들어가므로 예외 내용 전체를 남기지 않는다
            logger.warning("식약처 약 정보 조회 실패 (%s): %s", url.rsplit("/", 1)[-1], type(error).__name__)
            return None

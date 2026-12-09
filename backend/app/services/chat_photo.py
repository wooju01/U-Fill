"""F07 AI 채팅 사진 첨부: 사진(약 봉투·처방전·약 상자)에서 약 이름을 찾고, 실제 약 이름인지 확인한다.

사진은 약 이름을 찾는 데만 쓴다. 답변은 사용자가 화면에서 이름을 확인한 뒤 글자 질문으로 한다
(OCR이 잘못 읽은 이름으로 비슷한 다른 약 정보를 답하지 않도록).
사진과 OCR 원문은 저장하지도, 로그에 남기지도 않는다 (처방전에는 이름·병원 같은 개인정보가 있다).
OCR 모델과는 무관하다 — OCRProvider.extract_lines만 쓴다.
"""

import re
from concurrent.futures import ThreadPoolExecutor

from app.providers.drug_label.base import DrugLabelProvider
from app.providers.ocr.base import OCRProvider
from app.providers.public_data.base import PublicDataClient
from app.providers.web_search.base import WebSearchProvider
from app.schemas.chat import PhotoDrug

# 사진 한 장에서 확인할 약 이름 후보 수 (후보마다 식약처를 조회하므로 너무 많으면 느리다)
MAX_CANDIDATES = 6
# 동시에 확인할 후보 수
_WORKERS = 4

OUR_DATA_SOURCE = "우리 약 정보"

_PAREN = re.compile(r"\([^)]*\)|\[[^\]]*\]")
# 약 이름 뒤에 오는 용량·횟수·복용 시간 ('해열진통정 500mg 1일 3회' → '해열진통정')
_DOSE_START = re.compile(
    r"\s\d|\d+(?:[.,]\d+)*\s*(?:mg|밀리그램|밀리그람|ml|mL|g|그램|mcg|μg|IU|%)|1일|하루|식[전후]|취침|아침|점심|저녁|매일",
    re.IGNORECASE,
)
# 약 이름의 끝 (제형). 이것으로 끝나는 글자만 약 이름 후보로 본다
_FORM_END = re.compile(
    r"(?:정|캡슐|시럽|액|과립|산|연고|크림|겔|젤|패치|주|환|로션|스프레이|좌제|tab|tablet|cap|capsule)$",
    re.IGNORECASE,
)
# 약 이름이 아닌 줄 (약국·병원 이름, 안내 문구, 개인정보 칸)
_NOT_DRUG_LINE = re.compile(r"약국|병원|의원|약사|복약|안내|처방|조제|환자|성명|주소|전화|일수|합계|금액|보험|영수")
_NO_SPACE = re.compile(r"\s+")


def drug_name_candidates(lines: list[str]) -> list[str]:
    """OCR 줄에서 약 이름 후보를 뽑는다 (줄 앞부분에서 용량·횟수 앞까지, 제형으로 끝나는 것만)."""
    found: list[str] = []
    for line in lines:
        if _NOT_DRUG_LINE.search(line):
            continue
        head = _PAREN.sub(" ", line)
        if m := _DOSE_START.search(head):
            head = head[: m.start()]
        head = _NO_SPACE.sub(" ", head).strip(" ,.-·:")
        if len(head) >= 2 and _FORM_END.search(head) and head not in found:
            found.append(head)
    return found[:MAX_CANDIDATES]


def _plain(name: str) -> str:
    return _NO_SPACE.sub("", _PAREN.sub("", name))


def same_name(candidate: str, product_name: str) -> bool:
    """제품명이 읽은 글자로 시작하면 같은 약으로 본다 ('타이레놀정' ↔ '타이레놀정500밀리그람(아세트아미노펜)').

    비슷하기만 한 이름은 같은 약으로 보지 않는다 — 사용자가 확인하게 한다.
    """
    c = _plain(candidate)
    return bool(c) and _plain(product_name).startswith(c)


def ask_name(product_name: str) -> str:
    """질문에 넣을 이름: 괄호 속 성분명을 뺀다 (성분명으로 검색하면 같은 성분의 다른 제품이 걸린다)."""
    return _NO_SPACE.sub(" ", _PAREN.sub(" ", product_name)).strip()


def verify_name(
    candidate: str, client: PublicDataClient, label: DrugLabelProvider, web: WebSearchProvider
) -> PhotoDrug:
    """읽은 이름이 실제 약인지 우리 약 정보 → 식약처 순서로 확인한다. 못 찾으면 비슷한 이름을 제안한다."""
    hit = next((d for d in client.search_drugs("human", candidate) if same_name(candidate, d.product_name)), None)
    if hit:
        return PhotoDrug(text=candidate, confirmed=True, name=hit.product_name, ask_name=ask_name(hit.product_name), source=OUR_DATA_SOURCE)
    found = next((lb for lb in label.lookup(candidate, 3) if same_name(candidate, lb.product_name)), None)
    if found:
        return PhotoDrug(text=candidate, confirmed=True, name=found.product_name, ask_name=ask_name(found.product_name), source=found.source)
    suggestion = next(iter(web.suggest(candidate, 1)), None)
    return PhotoDrug(text=candidate, confirmed=False, suggestion=suggestion.name if suggestion else None)


def find_photo_drugs(
    ocr: OCRProvider,
    client: PublicDataClient,
    label: DrugLabelProvider,
    web: WebSearchProvider,
    image: bytes,
) -> list[PhotoDrug]:
    """사진에서 약 이름 후보를 찾아 하나씩 확인한다 (식약처 조회가 느려서 여러 후보를 동시에 확인)."""
    candidates = drug_name_candidates(ocr.extract_lines(image))
    if not candidates:
        return []
    with ThreadPoolExecutor(max_workers=min(_WORKERS, len(candidates))) as pool:
        drugs = list(pool.map(lambda c: verify_name(c, client, label, web), candidates))
    # 서로 다른 글자가 같은 제품으로 확인되면 하나만 남긴다
    seen: set[str] = set()
    unique: list[PhotoDrug] = []
    for drug in drugs:
        key = drug.name or drug.text
        if key not in seen:
            seen.add(key)
            unique.append(drug)
    return unique

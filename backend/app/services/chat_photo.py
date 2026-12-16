"""F07 AI 채팅 사진 첨부: 사진(약 봉투·처방전·약 상자)에서 약 이름을 찾고, 실제 약 이름인지 확인한다.

사진은 약 이름을 찾는 데만 쓴다. 답변은 사용자가 화면에서 이름을 확인한 뒤 글자 질문으로 한다
(OCR이 잘못 읽은 이름으로 비슷한 다른 약 정보를 답하지 않도록).
OCR 원문은 저장하지도, 로그에 남기지도 않는다 (처방전에는 이름·병원 같은 개인정보가 있다).
사진은 원본이 아니라 보기용으로 줄인 JPEG(shrink_photo)만 대화와 함께 남긴다 — 다시 열었을 때 어떤 사진으로 물었는지 보이게
(건강정보 동의서 2026-12-16 버전).
OCR 모델과는 무관하다 — OCRProvider.extract_lines만 쓴다 (실제로는 약 봉투 분석과 같은 Surya 2.5 서버).
"""

import io
import re
import threading
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor

from PIL import Image, ImageOps

from app.providers.drug_label.base import DrugLabelProvider
from app.providers.ocr.base import OCRProvider
from app.providers.web_search.base import WebSearchProvider
from app.repositories.drugs import DrugsRepository
from app.schemas.chat import PhotoDrug
from app.schemas.ocr import EnvelopeDrug, OcrEnvelopeResponse
from app.services.ocr import extract_envelope_drugs, looks_like_envelope

# 사진 한 장에서 확인할 약 이름 후보 수 (후보마다 식약처를 조회하므로 너무 많으면 느리다)
MAX_CANDIDATES = 6
# 동시에 확인할 후보 수
_WORKERS = 4

OUR_DATA_SOURCE = "우리 약 정보"

# 대화에 남기는 사진: 긴 쪽 1600px JPEG (보통 200~500KB, 원본은 남기지 않음)
PHOTO_KEEP_SIDE = 1600
PHOTO_KEEP_QUALITY = 80


def shrink_photo(data: bytes) -> bytes | None:
    """대화에 남길 보기용 사진을 만든다 (돌아간 사진은 바로 세우고, 긴 쪽 1600px JPEG). 읽지 못하면 None — 사진 없이 카드만 남긴다."""
    try:
        with Image.open(io.BytesIO(data)) as img:
            img = ImageOps.exif_transpose(img).convert("RGB")
            img.thumbnail((PHOTO_KEEP_SIDE, PHOTO_KEEP_SIDE))
            out = io.BytesIO()
            # 위치·기기 같은 EXIF 정보는 새로 저장하면서 빠진다
            img.save(out, format="JPEG", quality=PHOTO_KEEP_QUALITY, optimize=True)
            return out.getvalue()
    except Exception:
        return None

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
# Surya가 그림을 보고 지어낸 영어 설명 줄 ('An illustration showing a white tablet') — 약 봉투 분석과 같은 기준
_PICTURE_TEXT = re.compile(r"^[A-Za-z][A-Za-z ,.'()-]{25,}$")
# Surya는 표의 칸을 ' | '로 잇는다
_CELL = re.compile(r"\s*\|\s*")


def _head(text: str) -> str | None:
    """글자 한 칸에서 약 이름 부분 (용량·횟수 앞까지, 제형으로 끝날 때만)."""
    head = _PAREN.sub(" ", text)
    if m := _DOSE_START.search(head):
        head = head[: m.start()]
    head = _NO_SPACE.sub(" ", head).strip(" ,.-·:")
    return head if len(head) >= 2 and _FORM_END.search(head) else None


def drug_name_candidates(lines: list[str]) -> list[str]:
    """OCR 줄에서 약 이름 후보를 뽑는다.

    ① 약 봉투 분석과 같은 규칙(표·영수증·개인정보 줄을 아는 규칙)으로 찾은 이름 먼저
    ② 봉투가 아닌 사진(약 상자·처방전)도 찾게 칸마다 줄 앞부분에서 용량·횟수 앞까지, 제형으로 끝나는 것.
    """
    found: list[str] = []
    texts = [d.name for d in extract_envelope_drugs(lines) if d.name]
    for line in lines:
        if not _NOT_DRUG_LINE.search(line) and not _PICTURE_TEXT.match(line.strip()):
            texts += _CELL.split(line)
    for text in texts:
        head = _head(text)
        if head and _plain(head) not in {_plain(f) for f in found}:
            found.append(head)
    # 사진에 나온 순서대로 (①·②로 찾은 이름이 섞여도 위에서 아래로)
    plain_lines = [_plain(line) for line in lines]
    found.sort(key=lambda f: next((i for i, line in enumerate(plain_lines) if _plain(f) in line), len(lines)))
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
    candidate: str, client: DrugsRepository, label: DrugLabelProvider, web: WebSearchProvider
) -> PhotoDrug:
    """읽은 이름이 실제 약인지 우리 약 정보 → 식약처 순서로 확인한다. 못 찾으면 비슷한 이름을 제안한다."""
    hit = next((d for d in client.search_drugs("human", candidate) if same_name(candidate, d.product_name)), None)
    if hit:
        return PhotoDrug(text=candidate, confirmed=True, name=hit.product_name, ask_name=ask_name(hit.product_name), source=OUR_DATA_SOURCE)
    found = next((lb for lb in label.lookup(candidate, 3) if same_name(candidate, lb.product_name)), None)
    if found:
        return PhotoDrug(text=candidate, confirmed=True, name=found.product_name, ask_name=ask_name(found.product_name), source=found.source)
    suggestion = next(iter(web.suggest(candidate, 1)), None)
    name = suggestion.name if suggestion else None
    return PhotoDrug(text=candidate, confirmed=False, suggestion=name, suggestions=[name] if name else [])


def from_envelope(drug: EnvelopeDrug) -> PhotoDrug:
    """약 봉투 분석(F05) 결과 하나 → 채팅 확인 카드 한 줄. 우리 약 데이터와 똑같은 이름만 확인됨."""
    suggestions = drug.suggestions[:3]
    first = suggestions[0] if suggestions else None
    # 복용방법과 이름 상태(잘림·허가 목록에 없음)도 그대로 넘긴다 (카드가 약 봉투 화면과 같게 보여 준다)
    dosage = drug.model_dump(include={"truncated", "not_found", "amount", "unit", "times_per_day", "days", "timing", "unclear_fields", "suggestion_units"})
    if drug.unclear or not drug.name:
        return PhotoDrug(
            text=drug.read_text or "읽을 수 없는 글자", confirmed=False, suggestion=first, suggestions=suggestions, unclear=True, **dosage
        )
    if drug.verified and not drug.truncated:
        return PhotoDrug(text=drug.name, confirmed=True, name=drug.name, ask_name=ask_name(drug.name), source=OUR_DATA_SOURCE, **dosage)
    text = f"{drug.name}…" if drug.truncated else drug.name
    return PhotoDrug(text=text, confirmed=False, suggestion=first, suggestions=suggestions, **dosage)


def find_photo_drugs(
    ocr: OCRProvider,
    client: DrugsRepository,
    label: DrugLabelProvider,
    web: WebSearchProvider,
    image: bytes,
    analyze: Callable[[bytes], OcrEnvelopeResponse] | None = None,
) -> list[PhotoDrug]:
    """사진에서 약 이름을 찾아 확인한다.

    analyze가 있으면 약 봉투 분석(F05, 소휘님)을 그대로 쓴다: 흐린 글자 가리기·우리 약 데이터 확인·공공 API 조회·
    '혹시 이 약인가요?' 제안까지 같다. 거기서 약 이름을 하나도 못 찾으면(약 상자·처방전 등 봉투가 아닌 사진) 읽은 글자에서
    아래 후보 규칙으로 다시 찾는다. 사진을 두 번 읽지 않는다.
    봉투·영수증인데 못 찾았으면 다시 찾지 않는다 — 후보 규칙은 '약제비총액'·'노란색 장용정' 같은 글자를 약 이름으로 본다 (실측).
    """
    if analyze is not None:
        result = analyze(image)
        if result.drugs:
            return _unique([from_envelope(d) for d in result.drugs])
        if looks_like_envelope(result.lines):
            return []
        # 개인정보 줄을 뺀 글자만 쓴다
        lines = result.lines
    else:
        lines = ocr.extract_lines(image)
    candidates = drug_name_candidates(lines)
    if not candidates:
        return []
    # 우리 약 데이터(DB 세션 하나)는 여러 스레드가 함께 쓰면 안 되므로 하나씩 (식약처·백과사전 조회는 동시에)
    lock = threading.Lock()

    class _Locked:
        def search_drugs(self, kind, query):  # noqa: ANN001
            with lock:
                return client.search_drugs(kind, query)

    with ThreadPoolExecutor(max_workers=min(_WORKERS, len(candidates))) as pool:
        drugs = list(pool.map(lambda c: verify_name(c, _Locked(), label, web), candidates))
    return _unique(drugs)


def _unique(drugs: list[PhotoDrug]) -> list[PhotoDrug]:
    """서로 다른 글자가 같은 제품으로 확인되면 하나만 남긴다."""
    seen: set[str] = set()
    unique: list[PhotoDrug] = []
    for drug in drugs:
        key = drug.name or drug.text
        if key not in seen:
            seen.add(key)
            unique.append(drug)
    return unique

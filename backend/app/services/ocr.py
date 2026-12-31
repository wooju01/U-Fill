"""F05 약 봉투 사진 분석: OCR로 글자를 읽고, 약 이름과 복용방법(1회 양·하루 횟수·일수)만 골라낸다.

읽은 이름은 바꾸지 않는다. 우리 약 데이터(drugs)에 똑같은 이름이 있으면 '확인됨',
없으면 비슷한 제품명을 '혹시 이 약인가요?'로 같이 돌려주고 사용자가 고른다 (사용자 결정. 식약처 조회는 하지 않음).
약 봉투(복약안내)는 약마다 '약 이름 → 생김새 → [약 종류] → 효능 → 1정씩3회7일분 → 보관법' 순서로 적혀 있다.
OCR은 글자를 틀리게 읽을 수 있어서(1캡슐씩 → 1알술박) 단위는 약 이름의 제형(정·캡슐)으로 채운다.
환자 이름·병원·약사 같은 개인정보는 돌려주지 않는다. 사진과 읽은 글자는 저장하지 않는다.
"""

import re
import unicodedata
import uuid
from collections.abc import Callable
from difflib import SequenceMatcher

from app.providers.drug_label.base import PermitReport
from app.providers.ocr.base import OcrProgress, OcrReading, OCRProvider
from app.core.exceptions import AppError
from app.repositories.drugs import DrugsRepository, has_inserted_letters, letter_similarity, match_name
from app.repositories.ocr_jobs import OcrJobRecord, OcrJobsRepository
from app.schemas.ocr import EnvelopeDrug, EnvelopeNameCheckResponse, OcrEnvelopeResponse

# 복용방법: '1정씩3회7일분', '0.5정씩 3회 3일분', OCR이 단위를 틀리게 읽은 '1알술박2회7일분'
_DOSAGE = re.compile(r"(\d+(?:\.\d+)?)([^\d]{0,4}?)(\d{1,2})회(\d{1,3})일분")
# 칸이 나뉜 복용방법: '1정 | 3회 | 5일' → '1정씩3회5일분'으로 붙여서 위 규칙으로 읽는다
_SPLIT_DOSAGE = re.compile(r"(\d+(?:\.\d+)?\s*[가-힣A-Za-z]{0,3})\s*\|\s*(\d{1,2})\s*회\s*\|\s*(\d{1,3})\s*일분?")
# 문장으로 쓴 복용방법: '트리메부틴정100mg : 1회 1정, 1일 3회 식후 30분' (일수는 있을 때만)
_SENTENCE_DOSAGE = re.compile(
    r"1회\s*(\d+(?:\.\d+)?)\s*([가-힣A-Za-z]{0,3})\s*[,，]?\s*(?:1일|하루)\s*(\d{1,2})\s*회"
)
_SENTENCE_DAYS = re.compile(r"(\d{1,3})\s*일\s*분")
# 복용 시간 ('식후 30분', '식전 즉시', '취침 전'). 문장 복용방법 줄에서만 읽는다
# (봉투 아래 '○식후 즉시 ○식후 30분 …' 같은 고르는 칸은 무엇에 표시했는지 알 수 없어서 읽지 않음)
_TIMING = re.compile(r"식[전후]\s*(?:\d+\s*분|즉시)?|식간|취침\s*전|공복\s*시?")
# 표의 칸 구분 (OCR 결과에서 ' | ')
_CELL = re.compile(r"\s*\|\s*")
# 약 이름 칸에서 뒤에 붙은 약 종류 ('에디약디에스장용캡슐 [정장제]')
_CATEGORY = re.compile(r"[\[【].*$")
# 괄호 속이 한글 약 종류일 때만 '이름 뒤 약 종류'로 본다 (영수증 고르는 칸 '[ V ]'은 아님. 실측: '야간 [ V ]'을 '여간'으로 읽어 약으로 봄)
_CATEGORY_WORD = re.compile(r"[\[【]\s*[가-힣]{2,}")
# 이름 끝의 함량 ('액사딘캡슐150mg' → 제형 확인은 '액사딘캡슐'로)
# '…그람·그램' 앞 글자는 OCR이 틀리게 읽어도 함량으로 본다 (실측: '2밀리그람'을 '2일리그람'으로 읽음)
# 칸이 좁아 함량 단위가 잘려 인쇄돼도('500밀', '500밀리') 함량으로 본다 (실측: '종근당아목시실린캡슐500밀')
# 복합제 함량은 '/'로 이어진다 ('타진서방정10/5mg')
_STRENGTH = re.compile(r"\s*\d+(?:[.,/]\d+)*\s*(?:mg|[가-힣]{0,2}그[램람]|밀리?|ml|mL|g|mcg|μg|iu)$", re.IGNORECASE)
_PAREN = re.compile(r"\([^)]*\)")
# 약 이름의 끝(제형). OCR이 '캅셀·칼셀·갑낼'처럼 읽는 경우도 받는다
# 실측: Surya가 '캡슐'을 '캡슬'로, '캡 술'(띄어쓰기까지)로 읽음 — 제형은 띄어쓰기를 빼고 본다(_form_base)
_FORM_END = re.compile(r"(?:정|캡슐|캡슬|캡술|캅셀|셀|슐|슬|낼|시럽|과립|세립|산|액|연고|크림|겔|젤|패치|플라스터|좌제|주|환|tab|cap)$", re.IGNORECASE)
_CAPSULE = re.compile(r"(?:캡슐|캡슬|캡술|캅셀|캡셀|셀|슐|슬|낼)$")
# 약 이름이 아닌 칸 (생김새·보관법·표 제목·개인정보 칸)
_NOT_NAME = re.compile(
    r"용기|보관|개월|실온|상온|냉장|백색|흰색|색의|원형|타원|장방형|정제$|필름|코팅|코딩|분말|충진|충전|경질|"
    r"복약|약품|안내|주의|환자|약사|번호|병원|조제|처방|내방|일분|\d회|"
    # 약제비 영수증의 금액 칸 ('약제비총액'이 '액'으로 끝나도 약이 아님)
    r"금액|총액|충액|부담금|수납|급여|현금|카드|합계|영수|약제비|"
    # 영수증의 야간·공휴일 칸과 금액 칸을 틀리게 읽은 글자 (실측: '야간'→'여간', '…전액'→'신생환전액')
    r"야간|여간|공휴|전액|환액|증액"
)
# 영수증 금액 칸 ('6,880 원', '0 원', '22,310')과 ①②③ 표시. 이런 칸이 있는 줄에서는 약 이름을 찾지 않는다
_MONEY_CELL = re.compile(r"^\(?\d[\d,]*\)?\s*원$|^\d{1,3}(?:,\d{3})+$")
_RECEIPT_MARK = re.compile(r"[①②③④⑤⑥⑦⑧⑨]|\[\s*[Vv✓]?\s*\]")
# 약제비 영수증 제목 줄 ('약제비 계산서·영수증'). 이 줄부터 다음 표 제목 줄 전까지는 영수증이라 약 이름을 찾지 않는다
_RECEIPT_TITLE = re.compile(r"계산서|약제비.*영수증")
_HANGUL_OR_ALPHA = re.compile(r"[가-힣A-Za-z]")
# 숫자만 있는 복용방법 표의 제목 줄 ('투약량 | 횟수 | 일수', '1회 | 횟수 | 일수').
# 제목이 한 칸에 붙어 읽히고 앞 두 낱말을 틀리게 읽어도('… | 부약성 항수 일수', 실제 '투약량 횟수 일수')
# 마지막 칸이 '낱말 낱말 일수'면 같은 제목으로 본다 (사용자 결정)
# 칸 구분 없이 띄어쓰기로만 읽혀도('투약량 횟수 일수') 줄 끝이면 제목으로 본다
# (실측: 줄인 사진에서 '|'가 빠져 제목을 못 알아보고, 표까지 영수증으로 봐 약이 0개)
_DOSAGE_HEADER = re.compile(
    r"(?:투약량|1회)\s*\|\s*횟수\s*\|\s*일수|"
    r"(?:투약량|1회)[\s|]+횟수[\s|]+일\s*수\s*$|"
    r"\|\s*[^\s|]+\s+[^\s|]+\s+일\s*수\s*$"
)
# 숫자만 있는 복용방법 칸 ('씨레메드캡슬 100mg | 1 | 2 | 7') → '1씩2회7일분'으로 붙여서 읽는다. 위 표 제목 아래에서만.
# 숫자 셋이 칸으로 나뉘지 않고 한 칸에 띄어 읽혀도('… | 1 6 3') 같은 칸으로 본다 (사용자 결정)
_NUMBER_DOSAGE = re.compile(r"\|\s*(\d+(?:\.\d+)?)(?:\s*\|\s*|\s+)(\d{1,2})(?:\s*\|\s*|\s+)(\d{1,3})\s*$")
# 표 제목 줄. 이 줄 위(영수증·환자 정보)는 약을 찾지 않는다
_HEADER = re.compile(r"약품명|" + _DOSAGE_HEADER.pattern)
# 약 이름 바로 아래 괄호로만 된 약 종류 줄 ('(당뇨병 치료제)'). 이 줄 다음부터 복용방법 숫자까지는 성분·설명 줄이다
# 닫는 괄호를 ']'로 읽어도 같은 줄로 본다 (사용자 결정, 실측: '(당뇨병 치료제)'를 '(1선노별 한 치료제]'로 읽어 성분 줄이 약 이름으로 나옴)
_CATEGORY_LINE = re.compile(r"^\s*\(.+[)\]]\s*$")
# 표 제목이 여러 줄로 나뉘어 읽힌 나머지 줄 ('투약량 | 1 일', '투여량수 | 투 약', '일 수'). 약 이름 찾기에서 건너뛴다
_HEADER_REST = re.compile(r"^[\s|1회일투약여량횟수복용법및]+$")
# Surya가 그림을 보고 지어낸 영어 설명 줄 ('An illustration showing a white capsule ...')
_PICTURE_TEXT = re.compile(r"^[A-Za-z][A-Za-z ,.'()-]{25,}$")
# 개인정보 줄 (읽은 글자 전체 보기에서도 뺀다). '약사와 상담하세요' 같은 안내 문장은 남긴다
_PRIVATE = re.compile(
    r"환자|성명|이름|약사(?![와과에나·])|교부번호|사업자|병원|의원|의사(?![항와과에나·])|전화|주소|주민|생년|tel|el\.|팩스|fax|만\s*\d+\s*세|"
    r"\d{2,4}\s*-\s*\d{3,4}\s*-\s*\d{4}|"
    # 주소 줄 ('부산광역시 테스트구 가상길 23', OCR이 틀리게 읽은 '일명로 119')
    r"특별시|광역시|특별자치|[가-힣]+(?:시|군|구)\s+[가-힣\d]+(?:로|길|동|읍|면)(?:\s|\d|$)|"
    r"[가-힣]+(?:로|길)\s*\d+(?:-\d+)?(?:\s|$|\()|\d+\s*번지",
    re.IGNORECASE,
)


def _base_name(name: str) -> str:
    """제형을 보려고 괄호와 끝의 함량을 뺀다 ('해열진통정500mg (예시)' → '해열진통정')."""
    return _STRENGTH.sub("", _PAREN.sub("", name).strip()).strip()


def _form_base(name: str) -> str:
    """제형 확인용: _base_name에서 띄어쓰기까지 뺀다 (실측: '뮤카란캡슐200mg'을 '뮤카란캡 술200 mg'으로 읽음)."""
    return re.sub(r"\s+", "", _base_name(name))


# 봉투 칸이 좁아 이름 끝을 잘라 인쇄한 표시 ('울트라셋이알세미...', '카두라액스얼셔방정…')
_TRUNCATED = re.compile(r"(?:\.{2,}|…)\s*$")


def _truncated(cell: str) -> bool:
    """칸의 글자가 '...'으로 잘려 있는지 (뒤에 붙은 [약 종류]는 빼고 본다)."""
    return bool(_TRUNCATED.search(_CATEGORY.sub("", cell)))


# 이름 앞뒤에 붙은 특수 문자 ('*타이레놀정', '타이레놀정*', '"타이레놀정"', '▶타이레놀정◀'). 떼고 이름으로 본다 (사용자 결정).
# 괄호는 이름에 붙은 성분·함량('(아세트아미노펜)')일 수 있어 짝이 맞으면 남긴다
_EDGE_LEAD = re.compile(r"^[^가-힣A-Za-z0-9(]+")
_EDGE_TAIL = re.compile(r"[^가-힣A-Za-z0-9)]+$")


def _trim_edges(text: str) -> str:
    """이름 앞뒤의 특수 문자와 짝 없는 괄호를 뗀다."""
    text = _EDGE_LEAD.sub("", _EDGE_TAIL.sub("", text))
    while text.endswith(")") and text.count(")") > text.count("("):
        text = _EDGE_TAIL.sub("", text[:-1])
    while text.startswith("(") and text.count("(") > text.count(")"):
        text = _EDGE_LEAD.sub("", text[1:])
    return text


# 이름 앞의 한 글자 표시 ('(비)푸링정'의 비급여 표시, 여는 괄호를 못 읽은 '비)푸링정')와, 닫히지 않고 잘린 끝 괄호 ('타진서방정10/5mg_(1정').
# 붙어 있으면 DB·식약처에서 이름을 찾지 못해 뗀다 (사용자 결정)
_LEAD_MARK = re.compile(r"^\(?[가-힣]\)\s*")
_OPEN_TAIL = re.compile(r"[\s_]*\([^()]*$")


def _name_from_cell(cell: str) -> str | None:
    """칸 하나가 약 이름이면 이름을 돌려준다."""
    # 괄호 앞 '_'도 뗀다 (실측: '*코푸시럽_(0.2g,3mg)')
    name = _OPEN_TAIL.sub("", _LEAD_MARK.sub("", _trim_edges(_CATEGORY.sub("", cell))))
    name = re.sub(r"_+(?=\()", "", name)
    if len(name) < 2 or not _HANGUL_OR_ALPHA.search(name) or _NOT_NAME.search(name):
        return None
    # 숫자로 시작하는 칸은 이름이 아니다 (표의 '1정' 칸이 '정'으로 끝나도)
    if name[0].isdigit():
        return None
    # 효능 문장은 쉼표·띄어쓰기가 많다 ('위산화의 회체제, 위적항, 상이지침결정'이 '정'으로 끝나도 이름이 아님).
    # 괄호 속 쉼표는 함량이라 괜찮다 ('코푸시럽(0.2g,3mg)')
    if "," in _PAREN.sub("", name) or _base_name(name).count(" ") > 1:
        return None
    if _FORM_END.search(_form_base(name)):
        return name
    # '...'으로 잘린 이름은 끝(제형)이 없어도 이름으로 본다 (사용자 결정, 실측: '울트라셋이알세미...').
    # 띄어쓰기가 있는 글자('흰색 필름코팅정으로...')는 설명이라 빼고, 설명 말('흰색·필름코팅' 등)은 위 _NOT_NAME에서 이미 뺐다
    if _truncated(cell) and " " not in name and len(re.findall(r"[가-힣]", name)) >= 2:
        return name
    # 이름 바로 뒤에 [약 종류]가 붙은 띄어쓰기 없는 낱말은 끝 글자를 틀리게 읽었어도 이름으로 본다
    # (실측: '메디락디에스장용캡슐 [정장제]'를 '에디약디에스장용잡별 [정장제]'로 읽음)
    if _CATEGORY_WORD.search(cell) and " " not in name:
        return name
    return None


def _loose_name(cell: str) -> str | None:
    """복용방법 표 안에서만 쓰는 느슨한 이름: 끝 글자(제형)를 틀리게 읽었어도 이름 모양이면 받는다 (사용자 결정).

    실측: '세브론캡슐'을 '세브론랩솔'로 읽음. 숫자 칸(1.00 | 3 | 1) 앞에 오는 이름일 때만 쓴다.
    효능 설명 줄('- 진정 및 안정 효과를…')과 표 제목의 나머지 줄은 이름이 아니다.
    """
    if cell.lstrip()[:1] in ("-", "·", "•") or _HEADER_REST.match(cell):
        return None
    name = _trim_edges(_CATEGORY.sub("", cell))
    base = _base_name(name)
    if len(base) < 2 or not _HANGUL_OR_ALPHA.search(base) or _NOT_NAME.search(name) or name[0].isdigit():
        return None
    if "," in name or base.count(" ") > 1:
        return None
    return name


def _amount(text: str) -> str:
    """1회 양의 끝 0을 뺀다 ('1.00' → '1', '0.50' → '0.5')."""
    return text.rstrip("0").rstrip(".") if "." in text else text


def _dosage_from_cell(cell: str) -> tuple[str, str, int, int] | None:
    """칸 하나에서 복용방법을 찾는다: (1회 양, 읽은 단위, 하루 횟수, 일수)."""
    m = _DOSAGE.search(re.sub(r"\s+", "", cell))
    if not m or m.group(2).startswith("일"):  # '1일3회3일분'은 봉투 아래 안내 칸 (1회 양이 아님)
        return None
    times, days = int(m.group(3)), int(m.group(4))
    if not (1 <= times <= 12 and 1 <= days <= 365):
        return None
    return _amount(m.group(1)), m.group(2), times, days


# 약 이름 끝(제형) → 복용 단위 (사용자 결정). 연고·크림·겔은 양을 숫자로 쓰지 않아 단위를 비운다
_POWDER = re.compile(r"(?:산|과립|세립)$")
_LIQUID = re.compile(r"(?:시럽|액)$")  # 현탁액·내용액도 '액'으로 끝남
_PATCH = re.compile(r"(?:패치|플라스터)$")
# 봉투에 읽힌 물약·가루약 단위 글자 ('5mL씩', '1포씩', '1봉씩'). 봉은 포로 쓴다
_READ_UNIT_WORD = re.compile(r"m[lL]|ML|cc|CC|밀리리터|포|봉")


def _name_unit(name: str | None) -> str | None:
    """약 이름의 제형으로 정한 단위: 정·캡슐·포(가루약)·mL(물약)·매(붙이는 약). 모르면 None."""
    if not name:
        return None
    base = _form_base(name)
    if _CAPSULE.search(base):
        return "캡슐"
    if base.endswith("정"):
        return "정"
    if _POWDER.search(base):
        return "포"
    if _LIQUID.search(base):
        return "mL"
    if _PATCH.search(base):
        return "매"
    return None


def _read_unit(read_unit: str) -> str | None:
    """봉투에서 읽은 단위 글자를 단위로 바꾼다 ('mL씩' → 'mL', '봉' → '포'). 모르는 글자면 None."""
    text = read_unit.strip()
    if text.startswith("캡슐"):
        return "캡슐"
    if text.startswith("정"):
        return "정"
    m = _READ_UNIT_WORD.match(text)
    if not m:
        return None
    return "포" if m.group(0) in ("포", "봉") else "mL"


def unit_for(name: str | None, read_unit: str) -> str | None:
    """복용 단위를 정한다 (사용자 결정).

    정·캡슐은 약 이름의 제형을 먼저 쓴다 (OCR이 단위 글자를 자주 틀리게 읽음: '1캡슐씩' → '1알술박').
    물약·가루약은 이름만으로 mL인지 포인지 확실하지 않아(스틱 포장 시럽은 '1포씩') 봉투에 읽힌 mL·포·봉을 먼저 쓰고,
    못 읽었으면 이름으로 정한다. 이름으로도 모르면 읽은 단위가 정·캡슐일 때만 쓴다.
    """
    by_name = _name_unit(name)
    if by_name in ("정", "캡슐"):
        return by_name
    read = _read_unit(read_unit)
    if read in ("mL", "포"):
        return read
    return by_name or read


def looks_like_envelope(lines: list[str]) -> bool:
    """약 봉투·약제비 영수증 사진인지 (약 표 제목이나 영수증 제목이 있음). 채팅 사진이 예비 규칙을 쓸지 정할 때 쓴다."""
    return any(_HEADER.search(line) or _RECEIPT_TITLE.search(line) or "영수증" in line for line in lines)


def _header_index(lines: list[str]) -> int | None:
    """표 제목 줄의 위치. 못 읽었으면 None."""
    return next((i for i, line in enumerate(lines) if _HEADER.search(line)), None)


def _body_start(lines: list[str]) -> int:
    """표 제목 줄 다음부터 약을 찾는다(여러 줄로 나뉜 제목의 나머지 줄도 건너뜀). 제목 줄을 못 읽었으면 처음부터."""
    i = _header_index(lines)
    if i is None:
        return 0
    i += 1
    while i < len(lines) and _HEADER_REST.match(lines[i]):
        i += 1
    return i


def _has_dosage_table(lines: list[str]) -> bool:
    """숫자만 있는 복용방법 표('투약량 | 횟수 | 일수')가 있는지.

    제목이 여러 줄로 나뉘어 읽혀도('약품명 및 용량 | 복 용 법 | 1 회' / '투약량 | 1 일' / '투여량수 | 투 약' / '일 수')
    제목 줄과 그 아래 나머지 줄을 붙여 '투약량(1회)·투여(횟수)·일수'가 다 있으면 표로 본다 (사용자 결정).
    """
    if any(_DOSAGE_HEADER.search(line) for line in lines):
        return True
    i = _header_index(lines)
    if i is None:
        return False
    head = "".join(re.sub(r"[\s|]", "", line) for line in lines[i:_body_start(lines)])
    return ("투약량" in head or "1회" in head) and ("횟수" in head or "투여" in head) and "일수" in head


def _receipt_line(line: str) -> bool:
    """영수증 금액·고르는 칸이 있는 줄 ('약제내용액(①+②+③) | 6,880 원', '야간 [ V ] (공휴일) [ ]')."""
    return bool(_RECEIPT_MARK.search(line)) or any(_MONEY_CELL.match(c) for c in _CELL.split(line.strip()))


def _same(a: str | None, b: str | None) -> bool:
    return bool(a and b) and re.sub(r"\s+", "", a) == re.sub(r"\s+", "", b)


def _sentence_dosage(line: str, index: int = -1) -> dict | None:
    """문장으로 쓴 복용방법 줄을 읽는다: 앞에 약 이름이 있으면 이름도 ('· 약이름 : 1회 1정, 1일 3회 식후 30분')."""
    m = _SENTENCE_DOSAGE.search(line)
    if not m:
        return None
    times = int(m.group(3))
    if not 1 <= times <= 12:
        return None
    head = line[: m.start()].strip(" ·•-:：")
    days = _SENTENCE_DAYS.search(line[m.end():])
    timing = _TIMING.search(line[m.end():])
    src = {"amount": (index, m.start(1), m.end(1)), "times": (index, m.start(3), m.end(3))}
    if m.group(2):
        src["read_unit"] = (index, m.start(2), m.end(2))
    if days:
        src["days"] = (index, m.end() + days.start(1), m.end() + days.end(1))
    return {
        "src": src,
        "name": _name_from_cell(head) if head else None,
        "amount": _amount(m.group(1)),
        "read_unit": m.group(2),
        "times": times,
        "days": int(days.group(1)) if days and 1 <= int(days.group(1)) <= 365 else None,
        "timing": re.sub(r"\s+", " ", timing.group(0)).strip() if timing else None,
    }


# 이름표가 붙은 복용방법 ('1회투약량 1' / '1일투여횟수 3 총투약일수 3'). 두 줄로 나뉘어 읽혀도 받는다.
# 실측: Surya가 '총'을 '충'으로 읽음
_LABEL_AMOUNT = re.compile(r"1\s*회\s*투\s*약\s*량\s*[:：]?\s*(\d+(?:\.\d+)?)")
_LABEL_TIMES = re.compile(r"1\s*일\s*투\s*여\s*횟\s*수\s*[:：]?\s*(\d{1,2})")
_LABEL_DAYS = re.compile(r"[총충]\s*투\s*약\s*일\s*수\s*[:：]?\s*(\d{1,3})")


def _labeled_dosage(lines: list[str], index: int) -> tuple[dict, int] | None:
    """'1회투약량 1'로 시작하는 줄과 (필요하면) 다음 줄에서 복용방법을 읽는다. (찾은 값, 쓴 줄 수). 아니면 None."""
    m = _LABEL_AMOUNT.search(lines[index])
    if not m:
        return None
    found: dict = {"amount": _amount(m.group(1)), "src": {"amount": (index, m.start(1), m.end(1))}}
    used = 1
    for key, pattern, low, high in (("times", _LABEL_TIMES, 1, 12), ("days", _LABEL_DAYS, 1, 365)):
        for i in (index, index + 1):
            if i >= len(lines):
                continue
            hit = pattern.search(lines[i])
            if hit and low <= int(hit.group(1)) <= high:
                found[key] = int(hit.group(1))
                found["src"][key] = (i, hit.start(1), hit.end(1))
                used = max(used, i - index + 1)
                break
    if "times" not in found and "days" not in found:
        return None
    return found, used


def _fill(drug: dict, found: dict) -> None:
    """표에서 읽은 값을 먼저 쓰고, 비어 있는 값만 문장에서 읽은 값으로 채운다 (사용자 결정)."""
    for key in ("amount", "read_unit", "times", "days", "timing"):
        if drug.get(key) is None and found.get(key) is not None:
            drug[key] = found[key]
            if key in found.get("src", {}):
                drug.setdefault("src", {})[key] = found["src"][key]


# 복용방법 숫자의 위치를 원래 줄에서 다시 찾는 규칙 (확신 점수 검사용). 띄어쓰기가 있어도 찾는다
_LOOSE_DOSAGE = re.compile(r"(\d+(?:\.\d+)?)[^\d]{0,8}?(\d{1,2})\s*회\s*(\d{1,3})\s*일\s*분")
_SPLIT_NUMBERS = re.compile(r"(\d+(?:\.\d+)?)\s*[가-힣A-Za-z]{0,3}\s*\|\s*(\d{1,2})\s*회\s*\|\s*(\d{1,3})\s*일")


def _dosage_spans(line: str, index: int, dosage_table: bool, values: tuple[str, int, int]) -> dict:
    """줄에서 (1회 양, 하루 횟수, 일수) 숫자가 있는 자리 {값 이름: (줄 번호, 시작, 끝)}. 읽은 값과 다르면 비운다."""
    patterns = ([_NUMBER_DOSAGE] if dosage_table else []) + [_SPLIT_NUMBERS, _LOOSE_DOSAGE]
    for pattern in patterns:
        m = pattern.search(line)
        if m and (_amount(m.group(1)), int(m.group(2)), int(m.group(3))) == values:
            spans = {key: (index, m.start(g), m.end(g)) for key, g in (("amount", 1), ("times", 2), ("days", 3))}
            # 1회 양과 횟수 사이의 단위 글자 ('5mL씩', '1포') 자리
            unit = _READ_UNIT_WORD.search(line, m.end(1), m.start(2))
            if unit:
                spans["read_unit"] = (index, unit.start(), unit.end())
            return spans
    return {}


def extract_envelope_drugs(lines: list[str]) -> list[EnvelopeDrug]:
    """OCR 줄에서 약 이름과 복용방법을 뽑는다 (아래 _extract에서 숫자 위치는 뺀 것)."""
    return [drug for drug, _ in _extract(lines)]


def _extract(lines: list[str]) -> list[tuple[EnvelopeDrug, dict]]:
    """OCR 줄에서 약 이름과 복용방법을 짝지어 뽑는다.

    약 이름 칸이 나오면 새 약을 시작하고, 그 뒤 처음 나오는 복용방법을 그 약에 붙인다.
    '1회 1정, 1일 3회' 같은 문장은 앞에 적힌 이름과 같은 약에 붙여 빈 값만 채운다 (같은 약을 두 번 세지 않음).
    이름 없이 복용방법만 읽혔으면 이름을 비워 둔다 (지어내지 않음).
    """
    drugs: list[dict] = []
    # 숫자만 있는 복용방법 표('투약량 | 횟수 | 일수')가 있는지. 약은 표 제목 줄 아래에서만 찾는다(_body_start)
    dosage_table = _has_dosage_table(lines)
    # 복용방법 표 안에서 끝 글자를 틀리게 읽은 이름 (다음 숫자 칸에 붙인다)
    loose: str | None = None
    in_receipt = False
    # 복용방법 표에서 '약 이름 → (약 종류)' 줄 다음이면 복용방법 숫자가 나올 때까지 이름을 찾지 않는다 (사용자 결정).
    # 실측: 성분 줄 '메트포르민염산염 500mg'을 '헤로로로임상상정 100mg'으로 읽어 끝 '정' 때문에 약 이름으로 봄
    in_ingredients = False
    # 이름표 복용방법('1회투약량 1')이 이름보다 먼저 읽혔을 때 다음 이름에 붙일 값.
    # 실측: Surya가 어떤 약은 이름 → 복용방법, 어떤 약은 복용방법 → 이름 순서로 읽음
    pending: dict | None = None
    skip_until = 0
    start = _body_start(lines)
    for index, line in enumerate(lines[start:], start):
        if index < skip_until:
            continue
        original = line
        # 약제비 영수증 칸(제목 줄부터 다음 표 제목 전까지)과 금액·고르는 칸이 있는 줄에서는 약 이름을 찾지 않는다 (사용자 결정)
        if _RECEIPT_TITLE.search(line) and "|" not in line:
            in_receipt = True
        elif _HEADER.search(line):
            in_receipt = False
        if in_receipt or _receipt_line(line):
            continue
        labeled = _labeled_dosage(lines, index)
        if labeled:
            found, used = labeled
            skip_until = index + used
            if drugs and drugs[-1]["amount"] is None:
                # 복용방법을 아직 못 찾은 바로 앞 약의 것
                _fill(drugs[-1], found)
            else:
                if pending:
                    # 이름을 못 찾은 복용방법은 이름을 비워 둔다 (지어내지 않음)
                    drugs.append({"name": None, "amount": None})
                    _fill(drugs[-1], pending)
                pending = found
            continue
        sentence = _sentence_dosage(line, index)
        if sentence:
            target = next((d for d in drugs if _same(d["name"], sentence["name"])), None)
            if target is None and sentence["name"] is None:
                # 이름 없는 문장: 복용방법을 아직 못 찾은 마지막 약에 붙인다
                target = next((d for d in reversed(drugs) if d["amount"] is None), None)
            if target is None:
                target = {"name": sentence["name"], "amount": None}
                drugs.append(target)
            _fill(target, sentence)
            continue
        if dosage_table and _CATEGORY_LINE.match(line) and (loose or (drugs and drugs[-1]["amount"] is None)):
            in_ingredients = True
            continue
        line = _SPLIT_DOSAGE.sub(r"\1씩\2회\3일분", line)
        if dosage_table:
            line = _NUMBER_DOSAGE.sub(r"| \1씩\2회\3일분", line)
        for cell in _CELL.split(line):
            dosage = _dosage_from_cell(cell)
            if dosage:
                if not drugs or drugs[-1]["amount"] is not None:
                    # 이름 칸을 못 알아봤으면 표 안에서 바로 앞에 읽은 이름 모양의 글자를 쓴다 (없으면 비움)
                    drugs.append({"name": loose, "amount": None})
                loose = None
                in_ingredients = False
                amount, read_unit, times, days = dosage
                drugs[-1].update(amount=amount, read_unit=read_unit, times=times, days=days)
                drugs[-1]["src"] = _dosage_spans(original, index, dosage_table, (amount, times, days))
                continue
            if in_ingredients:
                continue
            name = _name_from_cell(cell)
            if name and drugs and drugs[-1]["amount"] is None and _same(drugs[-1]["name"], name):
                # Surya가 같은 이름 줄을 연달아 두 번 읽는다 (실측: 칸마다 '레드로피정' / '레드로피정').
                # 복용방법이 나오기 전에 같은 이름이 또 나오면 같은 약으로 본다
                continue
            if name:
                drugs.append({"name": name, "amount": None, "truncated": _truncated(cell)})
                loose = None
                if pending:
                    _fill(drugs[-1], pending)
                    pending = None
            elif dosage_table and (candidate := _loose_name(cell)):
                loose = candidate
    if pending:
        drugs.append({"name": None, "amount": None})
        _fill(drugs[-1], pending)
    if dosage_table:
        # 복용방법 표가 있으면 표의 약만 보여 준다 (사용자 결정). 표 밖(복약안내 칸)에 이름만 따로 적힌 약은 뺀다
        # (실측: 오른쪽 칸의 같은 약을 '짜레메드캡슬'로 다르게 읽어 약이 하나 더 생김)
        drugs = [d for d in drugs if d.get("amount") is not None]
    return [
        (
            EnvelopeDrug(
                name=d["name"],
                amount=d.get("amount"),
                unit=unit_for(d["name"], d.get("read_unit") or "") if d.get("amount") else None,
                times_per_day=d.get("times"),
                days=d.get("days"),
                timing=d.get("timing"),
                truncated=bool(d.get("truncated")),
            ),
            d.get("src", {}),
        )
        for d in drugs
    ]


def public_line_numbers(lines: list[str]) -> list[int]:
    """화면에 보여 줄 읽은 글자의 줄 번호: 표 제목 줄부터, 개인정보 줄은 뺀다."""
    start = _header_index(lines) or 0
    return [i for i in range(start, len(lines)) if not _PRIVATE.search(lines[i]) and not _PICTURE_TEXT.match(lines[i])]


def public_lines(lines: list[str]) -> list[str]:
    """화면에 보여 줄 읽은 글자."""
    return [lines[i] for i in public_line_numbers(lines)]


# '혹시 이 약인가요?'로 보여 줄 비슷한 이름 수
SUGGEST_LIMIT = 3


def _compact(name: str) -> str:
    """이름 비교용: 괄호 속 글자와 띄어쓰기를 뺀다 ('라니스정 (위산과다증약)' → '라니스정')."""
    return re.sub(r"\s+", "", _PAREN.sub("", name))


# OCR이 '캡슐'을 틀리게 읽은 글자 ('타론캡술', '타론캡슬', '타론캡 술', '유테란캡셀'). 공공 API 검색어에서는 '캡슐'로 바꾼다.
# '캅셀'은 실제 제품명에도 있어('아세락캅셀') 검색어에서는 그대로 두고, 견줄 때만 같은 글자로 본다(match_name)
_CAPSULE_MISREAD = re.compile(r"캡\s*[술슬셀]")


def _match_key(name: str) -> str:
    """같은 약인지 볼 때: match_name에서 띄어쓰기까지 빼고, 한 글자 기호('㎖' 등)는 푼다."""
    return re.sub(r"\s+", "", match_name(unicodedata.normalize("NFKC", name)))


def _official_name(read: str, product: str) -> str:
    """읽은 이름을 약 데이터의 이름으로 고친다. 읽은 이름 뒤의 괄호('(진통제)')는 남긴다."""
    tail = re.search(r"\s*\(.*$", read)
    return _PAREN.sub("", product).strip() + (tail.group() if tail else "")


def check_names(drugs: list[EnvelopeDrug], catalog: DrugsRepository) -> list[EnvelopeDrug]:
    """읽은 이름을 우리 약 데이터와 견준다: 똑같으면 확인됨, 아니면 비슷한 제품명 제안 (이름은 그대로).

    '캡술·캡셀/캡슐', '그람/그램', 'mg/밀리그램'만 다르면 같은 약으로 보고, 이름도 약 데이터의 이름으로 고쳐 보여 준다 (사용자 결정).
    """
    checked = []
    for d in drugs:
        if not d.name:
            checked.append(d)
            continue
        query = match_name(d.name)
        found = catalog.similar_names("human", query, SUGGEST_LIMIT + 1)
        same = [n for n in found if _match_key(n) == _match_key(query)]
        if same:
            update: dict = {"verified": True}
            # 글자까지 똑같은 약이 있으면 읽은 이름 그대로
            if not any(_compact(n) == _compact(d.name) for n in same):
                update["name"] = _official_name(d.name, same[0])
            checked.append(d.model_copy(update=update))
        else:
            checked.append(d.model_copy(update={"suggestions": found[:SUGGEST_LIMIT]}))
    return checked


# 이보다 확신 점수가 낮은 글자가 약 이름에 있으면 '흐려서 읽을 수 없음'으로 본다 (사용자 결정).
# 실측: 틀리게 읽은 글자 0.07~0.55 ('세토펜이압서방정'의 '압' 0.15), 맞게 읽었지만 낮은 글자 0.42~0.62.
# 0.5로 낮춰 봤으나 틀린 글자('카두라엑스'를 '카두라액스'로, '액' 0.54)까지 잘 읽은 글자가 되어 제안을 못 찾아 0.6으로 되돌림 (사용자 결정)
UNCLEAR_CONFIDENCE = 0.6
# 점수를 볼 글자: 한글·영문·숫자 (괄호·띄어쓰기는 빼고)
_SCORED_CHAR = re.compile(r"[가-힣A-Za-z0-9]")
# 모델 답에서 그림 설명(<img alt="...">)은 화면 글자가 아니라 건너뛴다 (alt에 약 이름이 들어 있을 때가 있음)
_IMG_TAG = re.compile(r"<img\b[^>]*>", re.IGNORECASE)


def _name_scores(reading: OcrReading, bare: str) -> list[tuple[str, float | None]] | None:
    """이름 글자마다 확신 점수 [(글자, 점수)]. 띄어쓰기는 빼고, 점수를 안 보는 글자(괄호 등)는 None.

    같은 이름이 여러 번 있으면 가장 잘 읽힌 곳(가장 낮은 점수가 가장 높은 곳)을 쓴다.
    그림 설명(<img alt>) 속 글자는 보지 않는다. 점수가 없거나 답에서 이름을 못 찾으면 None.
    """
    if not reading.tokens:
        return None
    chars = [c for c in bare if not c.isspace()]
    if not chars:
        return None
    raw, scores = _raw_scores(reading)
    hidden = [m.span() for m in _IMG_TAG.finditer(raw)]
    pattern = re.compile(r"\s*".join(re.escape(c) for c in chars))
    best, best_low = None, None
    for m in pattern.finditer(raw):
        if any(a <= m.start() < b for a, b in hidden):
            continue
        found = [(raw[i], scores[i] if _SCORED_CHAR.match(raw[i]) else None)
                 for i in range(m.start(), m.end()) if not raw[i].isspace()]
        low = min((p for _, p in found if p is not None), default=None)
        if low is not None and (best_low is None or low > best_low):
            best, best_low = found, low
    return best


def name_confidence(reading: OcrReading, name: str) -> float | None:
    """약 이름 글자 중 가장 낮은 확신 점수. 점수가 없거나 답에서 이름을 못 찾으면 None (검사하지 않음).

    괄호 속 약 종류('(항불안제)')는 보지 않는다.
    """
    found = _name_scores(reading, _PAREN.sub("", name).strip())
    return min((p for _, p in found or [] if p is not None), default=None)


def search_term(reading: OcrReading, name: str) -> str | None:
    """공공 API에서 찾을 검색어: 이름(괄호·함량 뺌)에서 잘 읽은 글자(점수 0.6 이상)가 이어진 가장 긴 부분 (사용자 결정).

    공공 API는 이름에 검색어가 그대로 들어 있어야 찾으므로 틀린 글자를 빼고 찾는다
    ('세브론랩솔' → '세브론', '에디약디에스장용잡별' → '디에스장용'). 2글자보다 짧으면 찾지 않는다.
    점수를 못 주는 OCR이면 이름 앞 3글자.
    """
    bare = _base_name(name)
    found = _name_scores(reading, bare)
    if found is None:
        compact = re.sub(r"\s+", "", bare)
        return compact[:3] if len(compact) >= 2 else None
    best, run = "", ""
    for c, p in found:
        if p is not None and p >= UNCLEAR_CONFIDENCE:
            run += c
            best = max(best, run, key=len)
        else:
            run = ""
    best = _CAPSULE_MISREAD.sub("캡슐", best)
    return best if len(best) >= 2 else None


# 검색어 끝에서 '캡슐'을 틀리게 읽은 두 글자 ('칼셀', '갑낼', '랩슐'). 제대로 읽은 '캡슐·캅셀'은 아니다
_MISREAD_FORM = re.compile(r"(?!캡슐|캅셀)[가-힣][슐슬술셀낼]$")
# 제형을 뗀 이름이 이보다 짧으면 쓰지 않는다 (짧은 말로 시작하는 다른 약이 많아서)
STEM_MIN = 3


def name_stem(term: str | None) -> str | None:
    """끝의 제형('캡슐')을 틀리게 읽은 검색어에서 이름만 ('뮤테란칼셀' → '뮤테란'). 제형이 맞거나 3글자보다 짧으면 None.

    틀린 글자를 OCR이 높은 점수로 읽으면 검색어 전체로는 DB·공공 API에서 하나도 못 찾는다 (사용자 결정).
    제형을 제대로 읽은 이름은 지금처럼 찾는다 ('알비스'처럼 짧게 또 찾아 관계없는 약을 넣지 않게).
    """
    stem = _MISREAD_FORM.sub("", term or "")
    return stem if stem != term and len(stem) >= STEM_MIN else None


def _search_terms(term: str) -> list[str]:
    """공공 API에서 찾을 검색어: 잘 읽은 부분 + 제형을 뗀 이름 + '캅셀'을 '캡슐'로 바꾼 이름.

    봉투에는 '캅셀', 공공 데이터에는 '캡슐'로 적힌 약이 있다 (실측: '뮤테란캅셀' 0건, '뮤테란캡슐' 2건).
    """
    return [t for t in dict.fromkeys((term, name_stem(term), term.replace("캅셀", "캡슐"))) if t]


def _stem_matches(catalog: DrugsRepository, name: str, term: str | None) -> list[str]:
    """제형을 뗀 이름으로 시작하는 약. 함량 숫자가 같은 것, 글자가 더 닮은 것부터 3개까지."""
    stem = name_stem(term)
    if not stem:
        return []
    read = _match_key(name)
    numbers = set(re.findall(r"\d+", read))

    def closeness(product: str) -> tuple:
        key = _match_key(product)
        return (not numbers <= set(re.findall(r"\d+", key)), -SequenceMatcher(None, read, key).ratio(), len(key))

    return sorted(catalog.names_starting("human", stem, 30), key=closeness)[:SUGGEST_LIMIT]


def hide_unclear_names(drugs: list[EnvelopeDrug], reading: OcrReading) -> list[EnvelopeDrug]:
    """흐린 글자가 있는 약 이름은 지우고 '읽을 수 없음'으로 표시한다 (지어낸 글자를 보여 주지 않음).

    약 데이터나 허가가 끝난 약에 똑같은 이름이 있으면(verified·cancelled) 점수가 낮아도 맞게 읽은 것으로 본다 (사용자 결정).
    '혹시 이 약인가요?' 제안은 남기고, 비교할 수 있게 흐린 글자를 '?'로 바꾼 읽힌 글자(read_text)를 같이 준다 (사용자 결정).
    """
    result = []
    for d in drugs:
        score = name_confidence(reading, d.name) if d.name and not d.verified and not d.cancelled else None
        if score is not None and score < UNCLEAR_CONFIDENCE:
            d = d.model_copy(update={"name": None, "unclear": True, "read_text": masked_name(reading, d.name)})
        result.append(d)
    return result


def masked_name(reading: OcrReading, name: str) -> str | None:
    """사진에서 읽힌 이름(괄호 속 약 종류 뺌)에서 흐린 글자(점수 0.6 미만)를 '?'로 바꾼다 ('세토?이?서방정').

    글자가 거의 다 흐려도('???정') 그대로 돌려준다 — 글자 수와 남은 글자가 비교에 도움이 된다 (사용자 결정).
    """
    found = _name_scores(reading, _PAREN.sub("", name).strip())
    if not found:
        return None
    return "".join("?" if p is not None and p < UNCLEAR_CONFIDENCE else c for c, p in found)


# 모델 답에서 화면 글자가 아닌 부분: 태그·특수 토큰(<|Text|>)·칸 구분·띄어쓰기
_SKIP_TAG = re.compile(r"<[^>]*>")


def _raw_scores(reading: OcrReading) -> tuple[str, list[float]]:
    """모델 답 전체 글자와 글자마다의 확신 점수."""
    raw = "".join(t for t, _ in reading.tokens)
    scores: list[float] = []
    for token, p in reading.tokens:
        scores.extend([p] * len(token))
    return raw, scores


def _align(raw: str, scores: list[float], line: str, from_pos: int) -> tuple[list[float | None], int] | None:
    """답의 from_pos부터 줄을 찾아 글자마다 점수와 끝난 자리를 돌려준다. 못 찾으면 None.

    줄은 모델 답(HTML)에서 태그를 빼고 만든 것이라, 태그·띄어쓰기·칸 구분을 건너뛰며 줄 글자와 맞춰 본다.
    그림 설명(<img alt>)은 태그째 건너뛴다.
    """
    wanted = [(i, c) for i, c in enumerate(line) if not c.isspace() and c != "|"]
    if not wanted:
        return None
    first = re.compile(re.escape(wanted[0][1]))
    for m in first.finditer(raw, from_pos):
        found: list[float | None] = [None] * len(line)
        pos = m.start()
        for i, c in wanted:
            while pos < len(raw):
                if raw[pos].isspace() or raw[pos] == "|":
                    pos += 1
                elif raw[pos] == "<" and (tag := _SKIP_TAG.match(raw, pos)):
                    pos = tag.end()
                else:
                    break
            if pos >= len(raw) or raw[pos] != c:
                break
            found[i] = scores[pos]
            pos += 1
        else:
            return found, pos
    return None


def line_scores(reading: OcrReading, line: str) -> list[float | None] | None:
    """글자 줄 하나의 글자마다 확신 점수 (띄어쓰기·칸 구분 '|'은 None). 점수가 없거나 답에서 줄을 못 찾으면 None."""
    if not reading.tokens:
        return None
    aligned = _align(*_raw_scores(reading), line, 0)
    return aligned[0] if aligned else None


def all_line_scores(reading: OcrReading) -> list[list[float | None] | None]:
    """모든 줄의 글자별 점수. 줄 순서대로 답을 따라가며 찾는다 (같은 글자 줄이 두 번 있어도 제자리 점수를 쓰게).

    앞 줄 다음에서 못 찾으면 처음부터 찾는다. 점수가 없으면 모두 None.
    """
    if not reading.tokens:
        return [None] * len(reading.lines)
    raw, scores = _raw_scores(reading)
    result: list[list[float | None] | None] = []
    cursor = 0
    for line in reading.lines:
        aligned = _align(raw, scores, line, cursor) or _align(raw, scores, line, 0)
        if aligned and aligned[1] > cursor:
            cursor = aligned[1]
        result.append(aligned[0] if aligned else None)
    return result


def unclear_marks(reading: OcrReading, line_numbers: list[int], per_line: list | None = None) -> list[list[int]]:
    """보여 줄 줄마다 흐린 글자(점수 0.6 미만)의 위치. '읽은 글자 전체 보기'에서 노란 배경으로 칠한다 (사용자 결정)."""
    per_line = per_line if per_line is not None else all_line_scores(reading)
    return [
        [i for i, p in enumerate(per_line[n] or []) if p is not None and p < UNCLEAR_CONFIDENCE]
        for n in line_numbers
    ]


def hide_unclear_dosage(
    drugs: list[EnvelopeDrug], sources: list[dict], per_line: list[list[float | None] | None]
) -> list[EnvelopeDrug]:
    """복용방법 숫자(1회 양·하루 횟수·일수)에 흐린 글자가 있으면 그 값만 지우고 unclear_fields에 적는다 (사용자 결정).

    숫자 자리를 모르거나 점수가 없으면 검사하지 않는다.
    """
    fields = {"amount": "amount", "times": "times_per_day", "days": "days"}
    result = []
    for d, src in zip(drugs, sources):
        update: dict = {}
        unclear: list[str] = []
        for key, (index, start, end) in src.items():
            if key not in fields or getattr(d, fields[key]) is None:
                continue
            line = per_line[index] if 0 <= index < len(per_line) else None
            scored = [p for p in (line or [])[start:end] if p is not None]
            if scored and min(scored) < UNCLEAR_CONFIDENCE:
                update[fields[key]] = None
                unclear.append(fields[key])
                if key == "amount":
                    update["unit"] = None
        result.append(d.model_copy(update={**update, "unclear_fields": unclear}) if unclear else d)
    return result


def settle_units(
    drugs: list[EnvelopeDrug], extracted: list[EnvelopeDrug], sources: list[dict], per_line: list[list[float | None] | None]
) -> list[EnvelopeDrug]:
    """봉투의 단위 글자가 흐리게 읽혔으면(점수 0.6 미만) 그 글자는 버리고 이름으로만 단위를 다시 정한다 (사용자 결정: 또렷할 때만 봉투 글자).

    extracted는 이름을 지우기 전의 약 (흐린 이름이어도 제형 글자는 쓸 수 있음).
    """
    result = []
    for d, original, src in zip(drugs, extracted, sources):
        span = src.get("read_unit")
        if span and d.amount is not None:
            index, start, end = span
            line = per_line[index] if 0 <= index < len(per_line) else None
            scored = [p for p in (line or [])[start:end] if p is not None]
            if scored and min(scored) < UNCLEAR_CONFIDENCE:
                d = d.model_copy(update={"unit": unit_for(original.name, "")})
        result.append(d)
    return result


def add_suggestion_units(drugs: list[EnvelopeDrug]) -> list[EnvelopeDrug]:
    """1회 양은 있는데 단위를 모르는 약에, 제안 이름마다 제형으로 정한 단위를 붙인다 (사용자가 고르면 화면이 채움)."""
    result = []
    for d in drugs:
        if d.amount is not None and d.unit is None and d.suggestions:
            units = {n: u for n in d.suggestions if (u := unit_for(n, ""))}
            if units:
                d = d.model_copy(update={"suggestion_units": units})
        result.append(d)
    return result


def add_prefix_matches(drugs: list[EnvelopeDrug], catalog: DrugsRepository) -> list[EnvelopeDrug]:
    """'...'으로 잘린 이름은 그 글자로 시작하는 약을 많아도 가장 비슷한 3개까지 '혹시 이 약인가요?' 맨 앞에 넣는다 (사용자 결정).

    잘린 이름은 뒤가 무엇인지 몰라 약 데이터에 똑같은 이름이 있어도 '확인됨'으로 보지 않는다
    ('카두라엑스엘서방정...'의 실제 약은 '…서방정4mg'일 수 있음).
    """
    result = []
    for d in drugs:
        if d.truncated and d.name:
            found = catalog.names_starting("human", _compact(d.name), SUGGEST_LIMIT)
            merged = list(dict.fromkeys([*found, *d.suggestions]))[:SUGGEST_LIMIT]
            d = d.model_copy(update={"verified": False, "suggestions": merged})
        result.append(d)
    return result


# 잘 읽은 부분이 그대로 들어간 약이 이만큼 이하일 때만 제안에 넣는다 ('서방정'처럼 흔한 말은 수십 개라 넣지 않음)
PART_MATCH_LIMIT = 3


def add_part_matches(drugs: list[EnvelopeDrug], reading: OcrReading, catalog: DrugsRepository) -> list[EnvelopeDrug]:
    """잘 읽은 부분(search_term)이 제품명에 그대로 들어 있는 약이 3개 이하면 '혹시 이 약인가요?' 맨 앞에 넣는다 (사용자 결정).

    실측: '에디약디에스장용잡별'은 '메디락디에스장용캡슐'과 글자가 셋 달라 비슷함 점수(0.16)로는 못 찾지만,
    잘 읽은 '디에스장용'이 들어간 약은 그것 하나뿐이다.
    """
    result = []
    for d in drugs:
        term = search_term(reading, d.name) if d.name and not d.verified else None
        if term:
            found = catalog.names_containing("human", term, PART_MATCH_LIMIT + 1)
            if not found:
                # 제형을 틀리게 읽었으면 이름만으로 (실측: '뮤테란칼셀' 0건, '뮤테란' 2건)
                found = _stem_matches(catalog, d.name, term)
            if 0 < len(found) <= PART_MATCH_LIMIT:
                # 둘 다에 있는 약은 비슷한 순서 그대로, 그다음 잘 읽은 부분만 맞는 약, 그다음 나머지 비슷한 약
                both = [n for n in d.suggestions if n in found]
                merged = list(dict.fromkeys([*both, *found, *d.suggestions]))[:SUGGEST_LIMIT]
                d = d.model_copy(update={"suggestions": merged})
        result.append(d)
    return result


def _whole_name(name: str) -> str:
    """흐린 글자도 읽은 그대로 넣은 이름 전체 (괄호·함량·띄어쓰기 뺌)."""
    return _CAPSULE_MISREAD.sub("캡슐", re.sub(r"\s+", "", _base_name(name)))


def name_variants(term: str) -> list[str]:
    """검색어에서 앞·뒤 한 글자를 뺀 검색어 ('액손SR정' → '손SR정', '액손SR'). 2글자보다 짧으면 뺀다.

    사진 읽기가 글자 하나를 틀렸는데 점수가 높아 못 알아챈 이름을 찾으려고 (사용자 결정, 실측: '엑손SR정'을 '액손SR정'으로 읽음).
    """
    # 제형까지 틀리게 읽었을 때를 위해 제형을 뗀 이름에서 앞 글자를 뺀 것도 ('유테란칼셀' → '테란')
    stem = name_stem(term)
    return [v for v in dict.fromkeys((term[1:], term[:-1], *([stem[1:]] if stem else []))) if len(v) >= 2]


def _needs_retry(d: EnvelopeDrug, term: str) -> bool:
    """앞·뒤 한 글자를 뺀 검색어로 더 찾아볼지: 확인되지 않았고, 잘 읽은 부분이 들어간 제안이 하나도 없을 때 (사용자 결정).

    함량·제형만 닮은 엉뚱한 제안이 있다고 멈추지 않게 (실측: '유테란…'에 '아세락·유닉심·알텐정'이 나와 '테란'으로 찾지 않음).
    """
    keys = [_match_key(t) for t in _search_terms(term)]
    return not d.verified and not any(k in _match_key(n) for k in keys for n in d.suggestions)


# 지금 식약처에서 찾거나 다시 읽는 약들을 알리는 함수 (진행 상황 표시)
TellDrugs = Callable[[list[EnvelopeDrug]], None]


def searching_name(reading: OcrReading, name: str) -> str:
    """진행 상황에 보여 줄 약 이름. 흐린 글자는 결과 화면처럼 '?'로 가린다 (점수가 없으면 읽은 그대로)."""
    return masked_name(reading, name) or _PAREN.sub("", name).strip() or name


def retry_with_variants(
    drugs: list[EnvelopeDrug],
    reading: OcrReading,
    catalog: DrugsRepository,
    lookup: Callable[[list[str]], None],
    tell: TellDrugs | None = None,
) -> list[EnvelopeDrug]:
    """읽은 이름으로 찾아 확인되지 않고 맞는 제안도 없는 약(_needs_retry)은 앞·뒤 한 글자를 뺀 검색어로 공공 API에서 한 번 더 찾는다 (사용자 결정).

    흐린 글자도 읽은 그대로 넣은 이름 전체에서 뺀다 (사용자 결정). 실측: '모티리톤정'을 '오티리톤정'('톤'이 흐림)으로 읽었을 때
    잘 읽은 부분 '오티리'에서 빼면 '티리'(세티리진 약 수십 개)라 못 찾고, 이름 전체에서 빼면 '티리톤정'으로 찾는다.
    그 검색어가 제품명에 들어간 약이 3개 이하면 '혹시 이 약인가요?'에 넣는다 (잘 읽은 부분 규칙과 같은 기준).
    이름은 바꾸지 않고 사용자가 고른다.
    """
    variants: dict[int, list[str]] = {}
    for i, d in enumerate(drugs):
        if not d.name:
            continue
        whole = _whole_name(d.name)
        if _needs_retry(d, search_term(reading, d.name) or whole):
            if found := name_variants(whole):
                variants[i] = found
    if not variants:
        return drugs
    if tell:
        tell([drugs[i] for i in variants])
    lookup(list(dict.fromkeys(v for vs in variants.values() for v in vs)))
    result = list(drugs)
    for i, terms in variants.items():
        d = check_names([drugs[i]], catalog)[0]
        if not d.verified:
            parts: list[str] = []
            for term in terms:
                found = catalog.names_containing("human", term, PART_MATCH_LIMIT + 1)
                if 0 < len(found) <= PART_MATCH_LIMIT:
                    parts += found
            both = [n for n in d.suggestions if n in parts]
            d = d.model_copy(update={"suggestions": list(dict.fromkeys([*both, *parts, *d.suggestions]))[:SUGGEST_LIMIT]})
        result[i] = d
    return result


# 앞의 또렷한 글자로 찾은 약은 이만큼 닮아야 제안한다 (실측: '동광록시트로마이신정' 0.91~0.95, 성분이 다른 '동광클래리트로마이신정' 0.78)
FRONT_SIMILARITY = 0.8


def front_part(reading: OcrReading, name: str) -> str | None:
    """이름에서 첫 흐린 글자 앞의 또렷한 글자 ('동광?시스로마이신정' → '동광'). 흐린 글자가 없거나 2글자보다 짧으면 None."""
    run = ""
    for c, p in _name_scores(reading, _base_name(name)) or []:
        if p is None or p < UNCLEAR_CONFIDENCE:
            return run if len(run) >= 2 else None
        run += c
    return None


def is_front_match(name: str, front: str, product: str) -> bool:
    """또렷하게 읽은 앞글자로 시작하고 이름 전체도 많이 닮은 약인지."""
    return product.startswith(front) and letter_similarity(_base_or_full(name), product) >= FRONT_SIMILARITY


def add_front_matches(drugs: list[EnvelopeDrug], reading: OcrReading, catalog: DrugsRepository) -> list[EnvelopeDrug]:
    """앞의 또렷한 글자로 시작하는 닮은 약을 제안하고, 그런 약이 있으면 앞글자가 다른 약은 뺀다 (사용자 결정).

    실측: '동광?시스로마이신정'을 가장 긴 '시스로마이신정'으로만 찾아 다른 회사 약 '제이알록시스로마이신정'을 제안함.
    봉투의 '동광록시스로마이신정'은 식약처에 '동광록시트로마이신정'으로 있다.
    """
    result = []
    for d in drugs:
        if d.name and not d.verified and not d.truncated and (front := front_part(reading, d.name)):
            found = [n for n in catalog.names_starting("human", front, FRONT_SCAN) if is_front_match(d.name, front, n)]
            if found:
                found.sort(key=lambda n: -letter_similarity(_base_or_full(d.name), n))
                same_front = [n for n in d.suggestions if n.startswith(front)]
                d = d.model_copy(update={"suggestions": list(dict.fromkeys([*found, *same_front]))[:SUGGEST_LIMIT]})
        result.append(d)
    return result


# 앞글자로 시작하는 약을 약 데이터에서 이만큼까지 견줘 본다
FRONT_SCAN = 300


def clear_front(name: str) -> str | None:
    """흐린 글자 없이 읽었는데 못 찾은 이름의 앞 두 글자 ('라베종정 10mg' → '라베'). 제형을 뺀 이름이 3글자보다 짧으면 None."""
    base = re.sub(r"\s+", "", _base_name(name))
    stem = _FORM_END.sub("", base)
    return base[:2] if len(stem) >= 3 else None


def retry_clear_front(
    drugs: list[EnvelopeDrug],
    reading: OcrReading,
    catalog: DrugsRepository,
    lookup: Callable[..., None],
    tell: TellDrugs | None = None,
) -> list[EnvelopeDrug]:
    """또렷하게 읽었는데 약 데이터·공공 API 어디에도 없고 제안도 없는 약은 앞 두 글자로 한 번 더 찾는다 (사용자 결정).

    또렷한데 없는 이름이면 글자를 틀리게 읽은 것이다. 실측: '라베졸정10mg'을 '라베종정'(네 글자 모두 0.99)으로 읽어
    '라베종정'·'베종정'·'라베종' 모두 0건 — 틀린 글자가 가운데라 앞·뒤를 빼도 남는다. '라베'로 찾으면 라베졸정.
    흐린 글자가 있는 이름은 처음 조회에서 이미 흐린 글자 앞(front_part)으로 찾았으므로 하지 않는다.
    이름 전체가 많이 닮은 약(is_front_match)만 저장하고 '혹시 이 약인가요?'에 넣는다. 이름은 바꾸지 않는다.
    """
    wanted: dict[int, str] = {}
    for i, d in enumerate(drugs):
        if d.name and not d.verified and not d.truncated and not d.suggestions and front_part(reading, d.name) is None:
            if front := clear_front(d.name):
                wanted[i] = front
    if not wanted:
        return drugs
    if tell:
        tell([drugs[i] for i in wanted])
    near: dict[str, list[str]] = {}
    for i, front in wanted.items():
        near.setdefault(front, []).append(drugs[i].name)
    lookup(list(near), near)
    result = list(drugs)
    for i, front in wanted.items():
        d = check_names([drugs[i]], catalog)[0]
        if not d.verified:
            found = [n for n in catalog.names_starting("human", front, FRONT_SCAN) if is_front_match(d.name, front, n)]
            found.sort(key=lambda n: -letter_similarity(_base_or_full(d.name), n))
            d = d.model_copy(update={"suggestions": found[:SUGGEST_LIMIT]})
        result[i] = d
    return result


def add_letter_matches(drugs: list[EnvelopeDrug], catalog: DrugsRepository) -> list[EnvelopeDrug]:
    """확인되지 않은 이름은 자음·모음으로 쪼개 견줘 닮은 약을 '혹시 이 약인가요?'에 넣는다 (사용자 요청).

    두 글자가 틀려도 찾는다 (실측: '역사던캡슐150mg' → '액사딘캡슐150㎎'). 이미 닮은 약이 제안에 있으면 그대로 둔다.
    """
    result = []
    for d in drugs:
        # '...'으로 잘린 이름은 뒤를 몰라 제형을 견줄 수 없다
        if d.name and not d.verified and not d.truncated:
            found = catalog.names_by_letters("human", _base_or_full(d.name), SUGGEST_LIMIT)
            if found and not set(found) & set(d.suggestions) and not _stem_in(d):
                d = d.model_copy(update={"suggestions": list(dict.fromkeys([*found, *d.suggestions]))[:SUGGEST_LIMIT]})
            # 제형·함량까지 닮은 약을 맨 앞에 (실측: '뮤테란칼셀200mg'에 '…과립200…'이 '…캡슐200…'보다 먼저 나옴)
            name = _base_or_full(d.name)
            d = d.model_copy(update={"suggestions": sorted(d.suggestions, key=lambda n: -letter_similarity(name, n))})
        result.append(d)
    return result


def _base_or_full(name: str) -> str:
    return _PAREN.sub("", name).strip()


def _stem_in(d: EnvelopeDrug) -> bool:
    """읽은 이름(괄호·함량·틀린 제형 뺌)이 제안에 그대로 들어 있는지."""
    term = re.sub(r"\s+", "", _base_name(d.name or ""))
    return any(_match_key(t) in _match_key(n) for t in _search_terms(term) for n in d.suggestions)


def _whole_terms(name: str) -> list[str]:
    """이름 전체로 찾는 검색어: 괄호·함량을 뺀 이름 + 제형까지 뗀 이름(3글자 이상) ('액사딘캡슐150mg' → '액사딘캡슐', '액사딘')."""
    whole = _whole_name(name)
    stem = re.sub(r"(?:캡슐|캅셀|정)$", "", whole)
    return [t for t in dict.fromkeys((whole, name_stem(whole) or stem)) if len(t) >= STEM_MIN]


# 크게 다시 읽은 이름이 처음 읽은 이름과 이만큼 닮아야 같은 약으로 본다 (자음·모음 비교)
REREAD_SIMILARITY = 0.5


def _reread_similarity(a: str, b: str) -> float:
    """처음 읽은 이름과 크게 다시 읽은 이름이 같은 약인지 볼 때의 비슷함. 짧은 이름('부팅정'·'푸밍정')은 이름 전체를 자음·모음으로 견준다."""
    if score := letter_similarity(_base_or_full(a), _base_or_full(b)):
        return score
    x, y = _form_base(a), _form_base(b)
    if min(len(x), len(y)) > SHORT_NAME:
        return 0.0
    return SequenceMatcher(None, unicodedata.normalize("NFD", x), unicodedata.normalize("NFD", y), autojunk=False).ratio()


# 제형까지 이 글자 수 이하면 짧은 이름 (letter_similarity가 견주지 않는 길이: 제형 빼고 2글자)
SHORT_NAME = 3


def blank_pattern(reading: OcrReading, name: str) -> tuple[str, re.Pattern[str]] | None:
    """흐린 글자가 딱 하나인 이름에서 그 글자를 빈칸으로 둔 모양과, 찾을 또렷한 글자 ('푸밍정'의 '밍'이 흐림 → '푸', '푸○정') (사용자 결정).

    실측: 뭉개진 '푸링정'은 어떻게 키워도 '링'을 못 읽지만(점수 0.04~0.29), '푸○정'인 약은 식약처에 푸링정 하나다.
    빈칸이 둘 이상이면 맞는 약이 너무 많고, 제형만 또렷하면('○정') 찾을 글자가 없어 쓰지 않는다.
    """
    scored = _name_scores(reading, _base_name(name)) or []
    blank = [i for i, (_, p) in enumerate(scored) if p is not None and p < UNCLEAR_CONFIDENCE]
    if len(blank) != 1:
        return None
    text = "".join(c for c, _ in scored)
    front, back = text[: blank[0]], text[blank[0] + 1 :]
    parts = [t for t in (front, back) if t and _FORM_END.sub("", t)]
    if not parts:
        return None
    return max(parts, key=len), re.compile(re.escape(front) + "." + re.escape(back))


def is_blank_match(pattern: re.Pattern[str], product: str) -> bool:
    """제품명(괄호·함량·띄어쓰기 뺌)이 빈칸 모양과 맞는지."""
    return bool(pattern.fullmatch(_form_base(product)))


def _blank_matches(catalog: DrugsRepository, name: str, blank: tuple[str, re.Pattern[str]]) -> list[str]:
    """빈칸 모양과 맞는 약이 3개 이하일 때만 (많으면 어느 약인지 알 수 없음). 함량 숫자를 읽었으면 함량도 같은 약만."""
    term, pattern = blank
    numbers = re.findall(r"\d+", _PAREN.sub("", name))
    found = [
        n for n in catalog.names_containing("human", term, BLANK_SCAN)
        if is_blank_match(pattern, n) and (not numbers or re.findall(r"\d+", _PAREN.sub("", match_name(n))) == numbers)
    ]
    return found if len(found) <= PART_MATCH_LIMIT else []


# 빈칸 모양을 약 데이터에서 이만큼까지 견줘 본다
BLANK_SCAN = 1000


def _maybe_blurry(reading: OcrReading | None, name: str) -> bool:
    """이름에 흐린 글자(UNCLEAR_CONFIDENCE 미만)가 있으면 True. 점수가 없어 알 수 없으면 True(예전처럼 다시 읽음)."""
    scored = _name_scores(reading, _base_name(name)) if reading else None
    if scored is None:
        return True
    return any(p is not None and p < UNCLEAR_CONFIDENCE for _, p in scored)


def reread_missing(
    drugs: list[EnvelopeDrug],
    ocr: OCRProvider,
    image: bytes,
    catalog: DrugsRepository,
    lookup: Callable[[list[str]], None] | None,
    progress: OcrProgress | None = None,
    other_names: Callable[[list[str]], list[str]] | None = None,
    first: OcrReading | None = None,
    tell: TellDrugs | None = None,
) -> list[EnvelopeDrug]:
    """확인도 제안도 없는 약 중 이름에 흐린 글자가 있는 약이 있으면 사진을 크게 키워 한 번 더 읽고, 그 이름을 DB → 공공 API에서 찾는다 (사용자 요청).

    또렷하게 읽은 이름은 다시 읽어도 같은 글자라 다시 읽지 않는다 — 식약처까지 찾아 없으면 끝 (사용자 결정).
    실측(사진 23장): 다시 읽은 약 7개 중 찾은 건 흐린 글자가 있던 '부팅정' → 푸링정 하나, 또렷한 이름 2개는 53.7초를 쓰고 0개.
    first(처음 읽은 결과)에 점수가 없어 흐린지 알 수 없는 이름은 예전처럼 다시 읽는다.
    다시 읽은 이름도 틀릴 수 있어 이름은 바꾸지 않고, 실제로 있는 약만 '혹시 이 약인가요?'로 제안한다.
    다시 읽기가 실패하면 처음 결과를 그대로 쓴다.
    """
    missing = [
        i for i, d in enumerate(drugs)
        if d.name and not d.verified and not d.suggestions and _maybe_blurry(first, d.name)
    ]
    if not missing:
        return drugs

    def started() -> None:
        progress("reread", None)
        if tell:
            tell([drugs[i] for i in missing])

    try:
        reading = ocr.read_larger(image, started if progress else None)
    except AppError:
        return drugs
    if reading is None:
        return drugs
    names = list(dict.fromkeys(d.name for d, _ in _extract_any(reading.lines, other_names) if d.name))
    pairs: dict[int, str] = {}
    for i in missing:
        scored = [(_reread_similarity(drugs[i].name, n), n) for n in names]
        best = max(scored, default=(0.0, ""))
        if best[0] >= REREAD_SIMILARITY:
            pairs[i] = best[1]
    if not pairs:
        return drugs
    blanks = {i: b for i, n in pairs.items() if (b := blank_pattern(reading, n))}
    result = list(drugs)
    for attempt in range(2):
        # 처음엔 DB만, 못 찾은 약이 남았으면 공공 API에서 찾아 넣고 한 번 더
        left = [i for i in pairs if not result[i].suggestions]
        if attempt:
            # 다시 읽은 글자는 맞아도 점수가 낮을 수 있어(실측: '액사딘캡슐'의 '액' 0.55, '캡' 0.19) 흐린 글자를 빼지 않고
            # 이름 전체와 제형을 뗀 이름으로 찾는다. 실제로 있는 약만 제안하므로 틀린 이름이면 아무것도 안 나온다
            terms = [t for i in left for t in _whole_terms(pairs[i])]
            if not lookup or not terms:
                break
            terms = list(dict.fromkeys(terms))
            near: dict[str, list] = {}
            for i in left:
                if i in blanks and blanks[i][0] not in terms:
                    near.setdefault(blanks[i][0], []).append(blanks[i][1])
            if near:
                lookup([*terms, *near], near)
            else:
                lookup(terms)
        for i in left:
            found = catalog.names_by_letters("human", _base_or_full(pairs[i]), SUGGEST_LIMIT)
            found = [n for n in found if not has_inserted_letters(pairs[i], n)]
            # 흐린 글자를 빈칸으로 둔 이름은 식약처까지 찾은 뒤에만 견준다 (우리 DB에는 일부 약만 있어 하나뿐인지 알 수 없음)
            if not found and i in blanks and (attempt or not lookup):
                found = _blank_matches(catalog, pairs[i], blanks[i])
            if found:
                result[i] = result[i].model_copy(update={"suggestions": found})
    return result


def mark_cancelled(drugs: list[EnvelopeDrug], lookup: Callable[[list[str]], None] | None) -> list[EnvelopeDrug]:
    """읽은 이름이 식약처 허가가 끝난 약과 똑같으면 그 사실을 적고 다른 약은 제안하지 않는다 (사용자 결정).

    실측: 2015년 봉투의 '알비스정'(2024-02-07 취하)을 못 찾은 약으로 보고 혈압약 '알비스톨정'을 제안함.
    같은 이름으로 허가가 살아 있는 약이 있으면 약 데이터에 들어가 확인됨이 되므로 여기 오지 않는다.
    """
    report: PermitReport | None = getattr(lookup, "report", None)
    if not report or not report.cancelled:
        return drugs
    result = []
    for d in drugs:
        if d.name and not d.verified and not d.truncated:
            key = _match_key(d.name)
            same = [c for c in report.cancelled if _match_key(c.product_name) == key]
            if same:
                last = max(same, key=lambda c: c.date or "")
                d = d.model_copy(update={"cancelled": last.state, "cancelled_date": last.date, "suggestions": []})
        result.append(d)
    return result


def drop_inserted(drugs: list[EnvelopeDrug]) -> list[EnvelopeDrug]:
    """읽은 이름에 없던 글자가 끼어든 다른 약은 제안에서 뺀다 (사용자 결정). 잘려 인쇄된 이름은 뒤가 더 있어 그대로 둔다."""
    return [
        d.model_copy(update={"suggestions": [n for n in d.suggestions if not has_inserted_letters(d.name, n)]})
        if d.name and d.suggestions and not d.truncated
        else d
        for d in drugs
    ]


def mark_lookup_failed(
    drugs: list[EnvelopeDrug], terms: list[str | None], lookup: Callable[[list[str]], None] | None
) -> list[EnvelopeDrug]:
    """허가정보가 제때 답하지 않았거나 시간이 모자라 다 찾아보지 못한 약은 '허가 목록에 없는 약'이라고 하지 않고 확인하지 못했다고 적는다 (사용자 결정)."""
    report: PermitReport | None = getattr(lookup, "report", None)
    if report is None:
        return drugs
    return [
        d.model_copy(update={"not_found": False, "lookup_failed": True})
        if d.not_found and (report.timed_out or t not in report.answered)
        else d
        for d, t in zip(drugs, terms)
    ]


def mark_not_found(drugs: list[EnvelopeDrug]) -> list[EnvelopeDrug]:
    """또렷하게 읽었는데 약 데이터(DB·공공 API)에 똑같은 약도 비슷한 약도 없으면 '약 데이터에서 찾지 못했어요' (사용자 결정).

    흐린 글자가 있는 약은 '읽을 수 없어요'(unclear)로 따로 보여 준다.
    """
    return [
        d.model_copy(update={"not_found": True})
        if d.name and not d.verified and not d.suggestions and not d.cancelled
        else d
        for d in drugs
    ]


def _part_matches(catalog: DrugsRepository, terms: list[str]) -> list[str]:
    """검색어가 제품명에 그대로 들어간 약이 검색어마다 3개 이하일 때만 모은다 (잘 읽은 부분 규칙과 같은 기준)."""
    parts: list[str] = []
    for term in terms:
        found = catalog.names_containing("human", term, PART_MATCH_LIMIT + 1)
        if 0 < len(found) <= PART_MATCH_LIMIT:
            parts += found
    return parts


def check_edited_name(
    catalog: DrugsRepository, name: str, lookup: Callable[[list[str]], None] | None = None
) -> EnvelopeNameCheckResponse:
    """분석 결과에서 사용자가 직접 고친 이름을 사진 분석과 같은 기준으로 다시 찾는다 (사용자 결정).

    우리 약 데이터에 똑같은 약 → 확인됨, 없으면 공공 API(lookup, e약은요·DUR·허가정보)에서 찾아 넣고 다시 견준다.
    그래도 없으면 이름(괄호·함량 뺌)이 그대로 들어간 약 3개 이하, 그다음 앞·뒤 한 글자 뺀 검색어로 한 번 더.
    직접 친 이름은 흐린 글자가 없으니 이름 전체를 잘 읽은 부분으로 본다. 아무것도 없으면 '약 데이터에서 찾지 못했어요'.
    """
    name = name.strip()
    d = check_names([EnvelopeDrug(name=name)], catalog)[0]
    compact = _whole_name(name)
    term = compact if len(compact) >= 2 else None
    if lookup and term and not d.verified:
        lookup(_search_terms(term))
        d = mark_cancelled(check_names([d.model_copy(update={"suggestions": []})], catalog), lookup)[0]
    if term and not d.verified and not d.cancelled:
        parts = _part_matches(catalog, [term]) or _stem_matches(catalog, name, term)
        both = [n for n in d.suggestions if n in parts]
        d = d.model_copy(update={"suggestions": list(dict.fromkeys([*both, *parts, *d.suggestions]))[:SUGGEST_LIMIT]})
    if lookup and term and not d.cancelled and _needs_retry(d, term) and (variants := name_variants(term)):
        lookup(variants)
        d = check_names([d], catalog)[0]
        if not d.verified:
            parts = _part_matches(catalog, variants)
            d = d.model_copy(update={"suggestions": list(dict.fromkeys([*parts, *d.suggestions]))[:SUGGEST_LIMIT]})
    if not d.cancelled:
        d = mark_cancelled(drop_inserted(add_letter_matches([d], catalog)), lookup)[0]
    d = mark_lookup_failed(mark_not_found([d]), [term], lookup)[0]
    return EnvelopeNameCheckResponse(
        name=name,
        verified=d.verified,
        suggestions=d.suggestions,
        suggestion_units={n: u for n in d.suggestions if (u := unit_for(n, ""))},
        not_found=d.not_found,
        cancelled=d.cancelled,
        cancelled_date=d.cancelled_date,
        lookup_failed=d.lookup_failed,
    )


# 조제일자 칸 ('조제일 2020.02.07', '조 제 일 자 | 2020.02.13', '조제일자: 2020-02-13'). 글자 사이 띄어쓰기도 받는다
_DISPENSE_DATE = re.compile(
    r"조\s*제\s*일(\s*자)?\s*[:|]?\s*(\d{4})\s*[.\-/년]\s*(\d{1,2})\s*[.\-/월]\s*(\d{1,2})"
)


def find_dispense_date(reading: OcrReading) -> str | None:
    """사진에서 조제일자를 읽는다 ('YYYYMMDD'). 못 읽었으면 None (사용자 결정: 그때는 저장한 날을 쓰고 사용자가 고침).

    날짜가 여러 개면 약제비 영수증 칸(영수증 제목 줄 아래)의 날짜를 먼저 쓴다 (사용자 결정,
    실측: 봉투 위 '조제일 2020.02.07', 영수증 '조제일자 2020.02.13'). 숫자에 흐린 글자(점수 0.6 미만)가 있거나
    없는 날짜면 쓰지 않는다. 조제일자 줄은 개인정보 줄이라 날짜만 꺼내고 줄은 보여 주지 않는다.
    """
    from datetime import date

    per_line = all_line_scores(reading)
    found: list[tuple[bool, str]] = []
    in_receipt = False
    for i, line in enumerate(reading.lines):
        # 영수증 제목은 앞 글자를 틀리게 읽기도 해서('약재비 재산사·영수증') '영수증'만 있어도 영수증 칸으로 본다
        if _RECEIPT_TITLE.search(line) or "영수증" in line:
            in_receipt = True
        m = _DISPENSE_DATE.search(line)
        if not m:
            continue
        scores = per_line[i] if i < len(per_line) and per_line[i] else []
        digits = [p for p in scores[m.start(2):m.end(4)] if p is not None]
        if digits and min(digits) < UNCLEAR_CONFIDENCE:
            continue
        y, mo, d = int(m.group(2)), int(m.group(3)), int(m.group(4))
        try:
            date(y, mo, d)
        except ValueError:
            continue
        found.append((in_receipt, f"{y:04d}{mo:02d}{d:02d}"))
    receipt = [v for r, v in found if r]
    return (receipt or [v for _, v in found] or [None])[0]


def _suggest(
    drugs: list[EnvelopeDrug],
    ocr: OCRProvider,
    image: bytes,
    reading: OcrReading,
    catalog: DrugsRepository,
    lookup: Callable[[list[str]], None] | None,
    progress: OcrProgress | None,
    other_names: Callable[[list[str]], list[str]] | None = None,
    tell: TellDrugs | None = None,
) -> list[EnvelopeDrug]:
    """확인되지 않은 약의 '혹시 이 약인가요?' 제안을 채운다 (잘 읽은 부분 → 다시 조회 → 잘린 이름 → 자음·모음 → 크게 다시 읽기)."""
    # 잘린 이름은 그 글자로 시작하는 약을 맨 앞에 (잘 읽은 부분 제안 뒤에 해서 순서가 밀리지 않게)
    drugs = add_part_matches(drugs, reading, catalog)
    if lookup:
        drugs = retry_with_variants(drugs, reading, catalog, lookup, tell)
        drugs = retry_clear_front(drugs, reading, catalog, lookup, tell)
    drugs = add_prefix_matches(drugs, catalog)
    drugs = drop_inserted(add_front_matches(add_letter_matches(drugs, catalog), reading, catalog))
    return reread_missing(drugs, ocr, image, catalog, lookup, progress, other_names, reading, tell)


def _extract_any(
    lines: list[str], other_names: Callable[[list[str]], list[str]] | None
) -> list[tuple[EnvelopeDrug, dict]]:
    """봉투 규칙으로 약을 찾고, 하나도 없으면(약 상자·처방전) other_names가 고른 이름을 쓴다.

    봉투·영수증인데 못 찾았으면 쓰지 않는다 — '약제비총액'·'노란색 장용정' 같은 글자를 약 이름으로 본다 (실측).
    """
    found = _extract(lines)
    if found or other_names is None or looks_like_envelope(lines):
        return found
    return [(EnvelopeDrug(name=n), {}) for n in other_names(public_lines(lines))]


def analyze_envelope(
    ocr: OCRProvider,
    repo: OcrJobsRepository,
    catalog: DrugsRepository,
    image: bytes,
    lookup: Callable[[list[str]], None] | None = None,
    progress: OcrProgress | None = None,
    other_names: Callable[[list[str]], list[str]] | None = None,
    on_search: Callable[[list[str], int], None] | None = None,
) -> OcrEnvelopeResponse:
    """사진 → 약 이름·복용방법. 우리 약 데이터에 없는 이름은 공공 API(lookup)에서 찾아 넣은 뒤 다시 견준다 (사용자 결정).

    lookup은 검색어들을 공공 API에서 찾아 약 데이터에 저장하는 함수 (mock이거나 API 설정이 없으면 None).
    other_names는 봉투가 아닌 사진(약 상자·처방전)에서 약 이름을 고르는 규칙 — 채팅 사진이 넘긴다. 고른 뒤 찾는 방식은 봉투와 같다.
    progress가 있으면 단계를 알린다 (사용자 결정: 진행 상황 표시): "prepare" 사진 준비 → "read" 글자 읽기 →
    "lines" 읽은 줄 수 → "match" 약 데이터 찾기 → ("reread" 못 찾은 약이 있으면 크게 다시 읽기) → "finish" 정리. 읽은 글자 내용은 알리지 않는다.
    on_search(약 이름들, 전체 약 수)는 지금 식약처에서 찾거나 크게 다시 읽는 약을 알린다 (사용자 결정: 찾는 약 이름을 보여 줌).
    """
    # 원본 사진과 읽은 글자는 저장하지 않고, 찾은 약 이름만 기록한다
    if progress:
        progress("prepare", None)
    reading = ocr.read(image, progress) if progress else ocr.read(image)
    if progress:
        progress("match", None)
    extracted = _extract_any(reading.lines, other_names)
    drugs = check_names([d for d, _ in extracted], catalog)
    total = len({searching_name(reading, d.name) for d in drugs if d.name})

    def tell(targets: list[EnvelopeDrug]) -> None:
        if on_search and (shown_names := list(dict.fromkeys(searching_name(reading, d.name) for d in targets if d.name))):
            on_search(shown_names, total)

    terms: dict[int, str] = {}
    if lookup:
        missing = [i for i, d in enumerate(drugs) if d.name and (not d.verified or d.truncated)]
        terms = {i: t for i in missing if (t := search_term(reading, drugs[i].name))}
        if terms:
            tell([drugs[i] for i in terms])
            asked = list(dict.fromkeys(s for t in terms.values() for s in _search_terms(t)))
            # 앞의 또렷한 글자로도 찾는다. 흔한 말('동광')이라 많이 나오므로 읽은 이름과 닮은 약만 저장하게 한다
            near: dict[str, list[str]] = {}
            for i in missing:
                if (front := front_part(reading, drugs[i].name)) and front not in asked:
                    near.setdefault(front, []).append(drugs[i].name)
            if near:
                lookup([*asked, *near], near)
            else:
                lookup(asked)
            rechecked = check_names([drugs[i].model_copy(update={"suggestions": []}) for i in terms], catalog)
            for i, d in zip(terms, rechecked):
                drugs[i] = d
    # 허가가 끝난 약으로 확인된 약은 여기서 끝 — 비슷한 이름도, 크게 다시 읽기도 필요 없다
    drugs = mark_cancelled(drugs, lookup)
    rest = [i for i, d in enumerate(drugs) if not d.cancelled]
    for i, d in zip(rest, _suggest([drugs[i] for i in rest], ocr, image, reading, catalog, lookup, progress, other_names, tell)):
        drugs[i] = d
    drugs = mark_not_found(hide_unclear_names(mark_cancelled(drugs, lookup), reading))
    drugs = mark_lookup_failed(drugs, [terms.get(i) for i in range(len(drugs))], lookup)
    per_line = all_line_scores(reading)
    sources = [src for _, src in extracted]
    drugs = settle_units(drugs, [d for d, _ in extracted], sources, per_line)
    drugs = add_suggestion_units(hide_unclear_dosage(drugs, sources, per_line))
    if progress:
        progress("finish", None)
    # 약 데이터(DB·식약처)에서 확인된 이름만 찾은 약으로 기록한다. '정'으로 끝나는 글자라고 약으로 보지 않는다 (사용자 결정)
    names = [d.name for d in drugs if d.name and (d.verified or d.cancelled)]
    # 약 이름을 하나도 못 읽었어도 사진 전체를 오류로 내지 않고, 약마다 '읽을 수 없어요'로 보여 준다 (사용자 결정)
    job = OcrJobRecord(job_id=uuid.uuid4().hex, status="done", extracted_names=tuple(names))
    repo.save(job)
    shown = public_line_numbers(reading.lines)
    return OcrEnvelopeResponse(
        job_id=job.job_id,
        status=job.status,
        extracted_names=names,
        drugs=drugs,
        lines=[reading.lines[i] for i in shown],
        line_marks=unclear_marks(reading, shown, per_line),
        dispense_date=find_dispense_date(reading),
    )

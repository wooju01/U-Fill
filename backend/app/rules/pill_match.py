"""알약 사진에서 읽은 생김새와 식약처 낱알식별 정보를 견줘 일치도(0~100)를 매긴다. 표준 라이브러리만 쓴다.

점수 (사용자 승인 계획): 각인 60, 모양 15, 색 15, 분할선 5, 제형 5.
AI는 분할선·캡슐 종류를 자주 틀려(실측) 분할선·제형은 작게 둔다.
각인이 맞아도 모양·색 후보를 함께 견주고(각인을 한 글자 틀리게 읽어도 정답이 남게, 실측), 각인이 없으면 모양·색으로만 거른다.
사진 밝기 판정(light_plan)도 여기 둔다 (사진을 바꾸는 건 providers/vision).
"""

import re
import unicodedata
from dataclasses import dataclass
from difflib import SequenceMatcher

WEIGHTS = {"각인": 60, "모양": 15, "색": 15, "분할선": 5, "제형": 5}
# 가장 잘 맞는 약이 이 점수보다 낮으면 화면에 '맞는 약을 못 찾았을 수 있어요'
LOW_SCORE = 60
# 마지막으로 받은 지 이만큼 지났으면 낱알식별 데이터를 다시 받는다 (점수와 상관없이, 사용자 결정 2026-12-22)
REFRESH_DAYS = 7
# 각인이 이만큼 닮았으면 '맞음', 이보다 낮으면 '다름'
IMPRINT_MATCH = 0.8
IMPRINT_DIFFERENT = 0.5

# 부분 일치 (사용자 결정 2026-12-28, 약 봉투 이름 찾기의 '잘 읽은 부분이 들어간 약이 3개 이하' 규칙과 같은 생각):
# 사진에서 읽은 각인(2글자 이상)이 식약처 각인에 그대로 들어 있고, 그 글자가 들어간 약이 DB 전체에 3개 이하면
# 각인이 맞은 것으로 본다. 그 글자가 드물수록 높게(1개 0.9 · 2개 0.85 · 3개 0.8, 모두 '각인 맞음' 0.8 이상),
# 글자가 똑같은 약(1.0)보다는 낮게. 흔한 글자('신' 19개, 'R' 3,093개)와 한 글자는 지금처럼 글자 비교만.
# 실측: 쿨넥신캡슐은 식약처 각인이 '쿨넥신 쿨넥신'이라 '쿨넥신'을 완벽히 읽어도 0.67, 뒤 두 글자 '넥신'은 0.5였음
# ('넥신'이 들어간 각인은 DB에 2개)
PART_MIN = 2
PART_MATCH_LIMIT = 3
PART_SCORES = {1: 0.9, 2: 0.85, 3: 0.8}
# 읽은 각인이 어느 약에도 들어 있지 않으면(글자를 틀리게 읽음) 앞·뒤 한 글자를 뺀 글자로 한 번 더 본다
# (약 봉투 name_variants와 같은 생각, 사용자 결정 2026-12-28). 한 글자를 버린 만큼 덜 확실해 점수에서 0.05를 뺀다
# ('풀넥신' → '넥신' 2개 → 0.8). 뺀 글자도 2글자 이상·3개 이하일 때만
VARIANT_PENALTY = 0.05

# 식약처 각인 칸에 섞여 오는 표시 ('V분할선T', '마크분할선C8', 'TONEX-F 마크', 'Λ')
_MARK_WORDS = re.compile(r"마크|분할선")
_NOT_KEY = re.compile(r"[^0-9A-Z가-힣]")
# 색 칸의 꾸밈 말 ('초록, 투명', '파랑, 옅은') — 색 비교에서 뺀다
_COLOR_EXTRA = {"투명", "옅은", "진한", ""}

SHAPES = ("원형", "타원형", "장방형", "반원형", "삼각형", "사각형", "마름모형", "오각형", "육각형", "팔각형", "기타")
COLORS = ("하양", "노랑", "주황", "분홍", "빨강", "갈색", "연두", "초록", "청록", "파랑", "남색", "자주", "보라", "회색", "검정", "투명")
LINES = ("없음", "-", "+")
FORMS = ("정제", "경질캡슐", "연질캡슐")

# AI가 고르는 영어 값 → 식약처 낱알식별 정보의 한국어 이름 (사용자 결정 2026-12-18).
# 실측(알약 3장): 한국어 값에서 고르게 하면 3장 다 '정제'를 고르고 동그란 약에 '오각형'을 골랐고,
# 영어 값에서 고르면 제형·모양·색이 맞았다 (각인은 같음). 한국어로 바꾸는 건 이 표대로 코드가 한다
EN_SHAPES = {
    "round": "원형", "oval": "타원형", "oblong": "장방형", "semicircle": "반원형", "triangle": "삼각형",
    "square": "사각형", "diamond": "마름모형", "pentagon": "오각형", "hexagon": "육각형", "octagon": "팔각형", "other": "기타",
}
EN_COLORS = {
    "white": "하양", "yellow": "노랑", "orange": "주황", "pink": "분홍", "red": "빨강", "brown": "갈색",
    "light green": "연두", "green": "초록", "teal": "청록", "blue": "파랑", "navy": "남색", "magenta": "자주",
    "purple": "보라", "gray": "회색", "black": "검정", "transparent": "투명",
}
EN_FORMS = {"tablet": "정제", "hard capsule": "경질캡슐", "soft capsule": "연질캡슐"}
EN_LINES = {"none": "없음", "single": "-", "cross": "+"}


def imprint_key(text: str) -> str:
    """각인을 비교용으로 다듬는다: 전각 → 반각, 대문자, '마크'·'분할선' 표시와 글자·숫자 아닌 것은 뺀다."""
    s = unicodedata.normalize("NFKC", text or "").upper()
    return _NOT_KEY.sub("", _MARK_WORDS.sub("", s))


def color_set(text: str) -> set[str]:
    """'초록, 투명' → {'초록'}."""
    return {c.strip() for c in re.split(r"[,/·]", text or "")} - _COLOR_EXTRA


def form_kind(form_name: str) -> str:
    """식약처 제형 이름 → 정제·경질캡슐·연질캡슐·캡슐 (모르면 빈 글)."""
    f = form_name or ""
    if "연질캡슐" in f:
        return "연질캡슐"
    if "경질캡슐" in f:
        return "경질캡슐"
    if "캡슐" in f or "스팬슐" in f:
        return "캡슐"
    if "정" in f:
        return "정제"
    return ""


def line_value(text: str) -> str:
    """분할선: '-'·'+'만 남기고 나머지('없음'·빈 글)는 빈 글."""
    t = (text or "").strip()
    return t if t in ("-", "+") else ""


def similarity(a: str, b: str) -> float:
    """다듬은 각인 두 개의 닮은 정도 (0~1). 둘 다 없으면 1, 한쪽만 없으면 0."""
    if not a and not b:
        return 1.0
    if not a or not b:
        return 0.0
    return SequenceMatcher(None, a, b).ratio()


def part_score(count: int) -> float:
    """읽은 각인이 들어간 약 수 → 부분 일치 점수 (없거나 3개 넘으면 0)."""
    return PART_SCORES.get(count, 0.0)


def variants(key: str) -> list[str]:
    """앞·뒤 한 글자를 뺀 각인 ('풀넥신' → '넥신', '풀넥'). 2글자보다 짧으면 뺀다."""
    return [v for v in dict.fromkeys((key[1:], key[:-1])) if len(v) >= PART_MIN]


def imprint_similarity(read: str, side: str, rare: dict[str, list[tuple[str, float]]] | None = None) -> float:
    """다듬은 각인 두 개의 닮은 정도. rare(읽은 각인 → [(드문 부분 글자, 점수)])의 글자가 식약처 각인에 들어 있으면 그 점수까지 올린다."""
    s = similarity(read, side)
    if rare and read and side and read != side:
        for part, score in rare.get(read, []):
            if part in side:
                s = max(s, score)
    return s


@dataclass(frozen=True)
class Look:
    """사진 한 장에서 읽은 생김새 (rules는 schemas를 쓰지 않아 값만 받는다)."""

    imprint: str = ""
    shape: str = ""
    color: str = ""
    line: str = ""
    form: str = ""


@dataclass(frozen=True)
class Pill:
    """견줄 식약처 낱알식별 정보."""

    print_front: str = ""
    print_back: str = ""
    drug_shape: str = ""
    color_front: str = ""
    color_back: str = ""
    line_front: str = ""
    line_back: str = ""
    form_name: str = ""


@dataclass(frozen=True)
class Match:
    score: int
    matched: tuple[str, ...]
    different: tuple[str, ...]


# 캡슐끼리 같은 모양으로 보는 모양들. 식약처 자료(실측): 경질캡슐은 장방형 3,208개, 연질캡슐은 타원형 1,211개·장방형 397개.
# AI는 캡슐 종류(경질·연질)를 자주 틀리고(실측: 연질캡슐 MXD를 경질로) 타원형·장방형도 헷갈려서,
# 사진이 캡슐이고 식약처 약도 캡슐이면 이 둘은 같은 모양으로 본다 (사용자 결정 2026-12-18).
# 예전엔 AI가 경질캡슐이라 하면 모양을 장방형으로 덮어써서, 연질캡슐을 경질로 읽으면 모양·제형이 둘 다 틀렸음
CAPSULE_SHAPES = frozenset({"타원형", "장방형"})


def is_capsule(form: str) -> bool:
    return "캡슐" in (form or "")


def shape_group(shape: str, form: str) -> set[str]:
    """후보를 모양으로 거를 때 같은 모양으로 볼 모양들 (캡슐이면 타원형·장방형 둘 다)."""
    if not shape:
        return set()
    return set(CAPSULE_SHAPES) if is_capsule(form) and shape in CAPSULE_SHAPES else {shape}


def same_shape(shape: str, form: str, pill_shape: str, pill_form_name: str) -> bool:
    if shape == pill_shape:
        return True
    return is_capsule(form) and is_capsule(form_kind(pill_form_name)) and {shape, pill_shape} <= CAPSULE_SHAPES


def near_shape(shape: str, form: str, pill_shape: str, pill_form_name: str) -> bool:
    """정제끼리 타원형·장방형이면 '비슷한 모양'(모양 점수 절반). AI가 길쭉한 정제를 둘 중 아무거나로 읽어서
    (실측: 식약처 '장방형'인 낙센에프정을 '타원형'으로 읽어 85점), 사용자 결정 2026-12-22."""
    return (
        not is_capsule(form) and not is_capsule(form_kind(pill_form_name))
        and shape != pill_shape and {shape, pill_shape} <= CAPSULE_SHAPES
    )


def has_imprint(front: Look, back: Look | None) -> bool:
    return bool(imprint_key(front.imprint) or (back and imprint_key(back.imprint)))


def _imprint_score(
    front: Look, back: Look | None, pill: Pill, rare: dict[str, list[tuple[str, float]]] | None = None,
) -> float:
    """사진은 앞면·뒷면이 바뀌어 찍혔을 수 있어 두 방향 중 더 닮은 쪽을 쓴다."""
    def similarity(a: str, b: str) -> float:
        return imprint_similarity(a, b, rare)

    pf, cf, cb = imprint_key(front.imprint), imprint_key(pill.print_front), imprint_key(pill.print_back)
    if back is None:
        # 한 면만 찍었으면 식약처의 앞면·뒷면 중 더 닮은 쪽 (한쪽 면에만 각인이 있는 약은 빈 면과 견주지 않는다)
        if not pf:
            return 1.0 if not cf and not cb else 0.0
        return max(similarity(pf, cf) if cf else 0.0, similarity(pf, cb) if cb else 0.0)
    pb = imprint_key(back.imprint)
    same = (similarity(pf, cf) + similarity(pb, cb)) / 2
    flipped = (similarity(pf, cb) + similarity(pb, cf)) / 2
    return max(same, flipped)


def score_pill(
    front: Look, back: Look | None, pill: Pill, rare: dict[str, list[tuple[str, float]]] | None = None,
) -> Match:
    """일치도와 맞은 칸·다른 칸. 사진에서 못 읽은 칸(빈 글)은 점수도 주지 않고 '다름'에도 넣지 않는다.

    rare: 읽은 각인 → [(드문 부분 글자, 점수)] (서비스가 DB에서 세어 넘김, 위 PART_*·VARIANT_PENALTY 설명)."""
    total = 0.0
    matched: list[str] = []
    different: list[str] = []

    # 사진에서 각인을 못 읽었으면 각인 점수는 매기지 않는다 — 각인이 있는데 AI가 못 읽었을 수 있다
    # (실측: 한글 각인 캡슐을 빈칸으로 읽자 '각인 없는 약과 맞음'으로 하얀 정제들이 88점이 됨). 그래서 최고 40점
    if has_imprint(front, back):
        imp = _imprint_score(front, back, pill, rare)
        total += WEIGHTS["각인"] * imp
        if imp >= IMPRINT_MATCH:
            matched.append("각인")
        elif imp < IMPRINT_DIFFERENT:
            different.append("각인")

    looks = [front] + ([back] if back else [])
    form = next((lk.form for lk in looks if lk.form), "")
    shape = next((lk.shape for lk in looks if lk.shape), "")
    if shape:
        if same_shape(shape, form, pill.drug_shape, pill.form_name):
            total += WEIGHTS["모양"]
            matched.append("모양")
        elif near_shape(shape, form, pill.drug_shape, pill.form_name):
            total += WEIGHTS["모양"] / 2
        else:
            different.append("모양")

    photo_colors = set().union(*(color_set(lk.color) for lk in looks))
    if photo_colors:
        pill_colors = color_set(pill.color_front) | color_set(pill.color_back)
        hit = photo_colors & pill_colors
        if hit == photo_colors:
            total += WEIGHTS["색"]
            matched.append("색")
        elif hit:
            total += WEIGHTS["색"] / 2
        else:
            different.append("색")

    photo_lines = {line_value(lk.line) for lk in looks if lk.line}
    if photo_lines:
        pill_lines = {line_value(pill.line_front), line_value(pill.line_back)}
        if photo_lines <= pill_lines:
            total += WEIGHTS["분할선"]
            matched.append("분할선")
        else:
            different.append("분할선")

    kind = form_kind(pill.form_name)
    if form and kind:
        # 캡슐끼리는 경질·연질을 가리지 않는다 — AI가 캡슐 종류를 자주 틀림 (실측, 위 CAPSULE_SHAPES 설명)
        if form == kind or (is_capsule(kind) and is_capsule(form)):
            total += WEIGHTS["제형"]
            matched.append("제형")
        else:
            different.append("제형")

    return Match(score=round(total), matched=tuple(matched), different=tuple(different))


def needs_refresh(days_since_refresh: float | None) -> bool:
    """마지막으로 전체를 받은 지 7일이 넘었거나 받은 적이 없으면 다시 받는다 (점수와 상관없이)."""
    return days_since_refresh is None or days_since_refresh > REFRESH_DAYS


# ─── 사진 밝기 (실측 2026-12-21: 일부러 어둡게 만든 알약 7조각) ───
# 자른 사진의 '가장 밝은 부분'(밝기 상위 5% 값, 0~255)으로 판정한다. 알약이 아니라 사진 전체를 보므로 검은 알약도
# 배경 덕에 어둡다고 잘못 보지 않는다. 원본 199~233, 빛 25% 105~124, 8% 63~73, 2.5% 37~43.
# 빛 25%는 밝기를 올려도 차이가 없었고, 8%는 올리면 색·모양이 나아졌고, 2.5%는 올려도 각인을 틀리게 읽었다('125' → 'K251').
LIGHT_OK = 90  # 이 이상이면 그대로
LIGHT_MIN = 50  # 이보다 어두우면 다시 찍기 안내
LIGHT_TARGET = 110  # 밝기를 올릴 때 알약 바깥(배경) 밝기를 이만큼으로
LIGHT_MAX_GAIN = 8.0  # 빛을 최대 몇 배까지 (선형 빛 기준)


def light_plan(bright95: float, edge_median: float) -> tuple[str, float]:
    """('ok' | 'brighten' | 'too_dark', 빛 배수). 대비·회전·키우기·반사광 보정은 하지 않는다 — 각인을 더 틀리게 읽음(실측)."""
    if bright95 >= LIGHT_OK:
        return "ok", 1.0
    if bright95 < LIGHT_MIN:
        return "too_dark", 1.0
    gain = (LIGHT_TARGET / max(edge_median, 1.0)) ** 2.2
    return "brighten", min(LIGHT_MAX_GAIN, max(1.0, gain))

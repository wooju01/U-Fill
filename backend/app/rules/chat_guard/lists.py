"""요약과 긴 나열 줄이기 (요약 요청, 앞 답변 줄이기, 답의 긴 나열)."""

import re

from app.rules.chat_guard.safety import _SENTENCE_GAP
from app.rules.chat_guard.tone import PARAGRAPH_GAP, sentence_topic


# 앞 답변 요약: 4B는 요약을 시켜도 앞 답변을 거의 그대로 옮겨서(실측) 규칙으로 줄인다. 새 내용이 생길 수 없다.
SUMMARY_TOPICS = ("효능", "부작용", "주의", "상호작용")
SUMMARY_LIST_ITEMS = 3
SUMMARY_CONSULT = "자세한 건 의사나 약사와 상담하세요."


# 마지막 항목(세 낱말까지) + 조사 + 나머지. '신장애 분은'처럼 사람을 가리키면 줄이지 않는다 ('A, B, C 등은'이 어색해서)
_LIST_TAIL = re.compile(r"^((?:\S+\s){0,2}?\S+?)(에|을|를|이|가|은|(?<!또)는|과|와|으로|로)(\s.*)$")
# '등'은 받침이 있어서 조사를 맞춘다 ('수유부는' → '등은')
_AFTER_DEUNG = {"는": "은", "가": "이", "를": "을", "와": "과", "로": "으로"}
_PERSON_END = ("분", "환자", "사람")
# 쉼표 앞 조각이 끝맺는 말로 끝남 (그 뒤 쉼표 조각은 나열이 아니다)
_CLAUSE_DONE = re.compile(r"(?:요|다|고|며|면|서|지만|는데|니다|으나|어도|아도)[.!?]?\s*$")


_PAREN_TEXT = re.compile(r"\([^()]*\)")


def _split_outside_parens(sentence: str) -> list[str]:
    """괄호 바깥의 ', '에서만 나눈다."""
    parts, depth, start, i = [], 0, 0, 0
    while i < len(sentence):
        ch = sentence[i]
        depth += ch == "("
        depth -= ch == ")" and depth > 0
        if depth == 0 and sentence.startswith(", ", i):
            parts.append(sentence[start:i])
            i += 2
            start = i
            continue
        i += 1
    parts.append(sentence[start:])
    return parts


def _shorten_list(sentence: str, limit: int = SUMMARY_LIST_ITEMS) -> str:
    """'A, B, C, D, E 등의 부작용…'·'A, B, C, D에 사용돼요'처럼 긴 나열은 앞의 limit개만 남기고 '등'으로 줄인다.

    괄호 바깥 쉼표로 나눠 괄호 하나는 한 항목으로 본다 (실측: 메토트렉세이트 '쇽, 아나필락시스양 증상(냉감, 호흡곤란,
    혈압저하 등), 출혈성장염, …' 23개를 괄호 속 '등'에서 끝으로 보고 자르려다 괄호 짝이 깨져 줄이지 못함).
    바깥 항목이 모자라면 괄호 속 나열('(예, A, …, F)은')로 보고 예전처럼 쉼표마다 나눈다.
    """
    parts = _split_outside_parens(sentence)
    top = len(parts) > limit
    if not top:
        parts = sentence.split(", ")
    if len(parts) <= limit:
        return sentence
    # 나열이 끝나는 조각: ' 등'이 있거나 조사로 다음 말에 이어지는 첫 조각. 그 뒤 쉼표 조각은 나열이 아니라 그대로 둔다
    # (실측: '…베라파밀, 퀴니딘 등 … 기대되지만, 그래도 의사나 약사와 상담하는 것이 좋아요'의 마지막 조각을 나열 끝으로 보고
    #  '…베라파밀 등과 상담하는 것이 좋아요'로 줄임)
    opened = parts[0].count("(") > parts[0].count(")")

    def tail_of(part: str) -> re.Match[str] | None:
        # 괄호 속 말('오한(춥고 떨리는 증상)'의 '는')은 조사가 아니다. 괄호 속 나열이 닫히는 곳(')은')만 예외
        # (실측: 판콜에이내복액 효능 '…(콧물, …, 오한(춥고 떨리는 증상), …)의 완화'를 '…등은 증상), …'으로 줄임)
        if not (m := _LIST_TAIL.match(part)):
            return None
        o, c = m.group(1).count("("), m.group(1).count(")")
        return m if o == c or (opened and o == 0 and c == 1 and m.group(1).endswith(")")) else None

    def has_deung(part: str) -> bool:
        return " 등" in (_PAREN_TEXT.sub("", part) if top else part)

    def ends_list(i: int, part: str) -> bool:
        if has_deung(part):
            return True
        if not (m := tail_of(part)):
            return False
        # 마지막 조각이 아니면 조사 뒤 말이 끝맺는 말('…사용되고', '…기대되지만')일 때만 나열 끝으로 본다
        # (실측: '…어지러움, 추위와 오한을 포함하는 한랭못견딤증, 마비, …'의 '추위와'를 나열 끝으로 보고
        #  '무력증 등과 오한을 포함하는 한랭못견딤증, …'으로 줄여 뒤의 20개가 그대로 남음)
        return i == len(parts) - 1 or bool(_CLAUSE_DONE.search(m.group(3)))

    end = next((i for i, p in enumerate(parts[1:], 1) if ends_list(i, p)), len(parts) - 1)
    if end < limit:
        return sentence
    last = parts[end]
    if has_deung(last):
        start = last.rfind(")") + 1 if top else 0  # 괄호 속 '등'이 아니라 바깥 '등'부터
        tail = last[last.index(" 등", start) :]
    elif (m := tail_of(last)) and not m.group(1).endswith(_PERSON_END):
        # 괄호 속 나열이면 닫는 괄호를 남긴다 ('(예, A, …, F)은' → '(예, A, …, E 등)은')
        close = ")" if m.group(1).endswith(")") else ""
        tail = " 등" + close + _AFTER_DEUNG.get(m.group(2), m.group(2)) + m.group(3)  # '발치후 동통에 사용되는' → ' 등에 사용되는'
    else:
        return sentence
    out = ", ".join([", ".join(parts[:limit]) + tail, *parts[end + 1 :]])
    # 괄호 속 나열을 잘라 괄호 짝이 깨지면 줄이지 않는다 (실측: 아나리바정 효능 '…근육통 등)에 사용해요')
    if out.count("(") - out.count(")") != sentence.count("(") - sentence.count(")"):
        return sentence
    return out


def summarize(reply: str) -> str:
    """앞 답변을 주제(효능·부작용·주의·상호작용)마다 첫 문장 하나로 줄이고, 상담 안내로 끝낸다."""
    sentences = [s.strip() for s in _SENTENCE_GAP.split(reply)[::2] if s.strip()]
    picked: dict[str, str] = {}
    consult = None
    for sentence in sentences:
        topic = sentence_topic(sentence)
        if topic == "상담":
            consult = consult or sentence
        elif topic in SUMMARY_TOPICS:
            picked.setdefault(topic, sentence)
    chosen = [_shorten_list(picked[t]) for t in SUMMARY_TOPICS if t in picked] or sentences[:2]
    # 주제마다 문단을 나눈다 (한 덩어리로 보내면 읽기 힘듦)
    return PARAGRAPH_GAP.join([*chosen, _shorten_list(consult) if consult else SUMMARY_CONSULT])


# 앞 답변 요약: 첫 문장(무슨 약인지)은 앞 답변 그대로, 부작용·조심할 사람은 AI가 고른 항목 중 앞 답변의
# 같은 주제 문장에 실제로 있는 것만 쓴다 (실측: AI가 부작용 '출혈'을 조심할 사람 칸에 넣음, 약 이름만 적어 '프라네어캡슐이에요.').
SUMMARY_SIDE_EFFECTS = 3
SUMMARY_AVOID = 2
_NO_SPACE = re.compile(r"\s+")


def _sentences(reply: str) -> list[str]:
    return [x.strip() for x in _SENTENCE_GAP.split(reply)[::2] if x.strip()]


def _clean_items(items: object, text: str, limit: int) -> list[str]:
    """AI가 고른 항목 중 text에 실제로 있는 것만 (띄어쓰기는 무시)."""
    if not isinstance(items, list):
        return []
    plain = _NO_SPACE.sub("", text)
    kept: list[str] = []
    for item in items:
        item = str(item).strip(" .,'\"")
        if len(item) >= 2 and _NO_SPACE.sub("", item) in plain and item not in kept:
            kept.append(item)
    return kept[:limit]


def compose_summary(fields: dict | None, previous: str) -> str | None:
    """AI가 고른 항목(side_effects, avoid)과 앞 답변의 첫 문장으로 요약을 만든다. 고른 항목이 하나도 없으면 None."""
    if not fields:
        return None
    sentences = _sentences(previous)
    by_topic = lambda *topics: " ".join(x for x in sentences if sentence_topic(x) in topics)  # noqa: E731
    side_effects = _clean_items(fields.get("side_effects"), by_topic("부작용"), SUMMARY_SIDE_EFFECTS)
    avoid = _clean_items(fields.get("avoid"), by_topic("주의", "상담"), SUMMARY_AVOID)
    if not side_effects and not avoid:
        return None
    first = next((x for x in sentences if sentence_topic(x) == "효능"), None)
    out = [_shorten_list(first)] if first else []
    if side_effects:
        out.append(f"대표적인 부작용은 {', '.join(side_effects)} 등이에요.")
    if avoid:
        out.append(f"{', '.join(avoid)}에 해당하는 분은 먹기 전에 꼭 의사나 약사와 상의하세요.")
    # 앞 답변의 상호작용 문장도 하나 남긴다
    interaction = next((x for x in sentences if sentence_topic(x) == "상호작용"), None)
    if interaction:
        out.append(_shorten_list(interaction))
    if not avoid:
        out.append(SUMMARY_CONSULT)
    # 주제마다 문단을 나눈다 (한 덩어리로 보내면 읽기 힘듦)
    return PARAGRAPH_GAP.join(out)


# 답변의 나열은 5개까지 (4B가 '중요한 것 3~5개' 지시를 어기고 설명서의 부작용 29개를 한 문장에 옮김 — 실측)
ANSWER_LIST_ITEMS = 5


def shorten_answer_list(sentence: str) -> str:
    return _shorten_list(sentence, ANSWER_LIST_ITEMS)


def shorten_answer_lists(reply: str) -> str:
    parts = _SENTENCE_GAP.split(reply)
    return "".join(shorten_answer_list(p) if i % 2 == 0 else p for i, p in enumerate(parts))

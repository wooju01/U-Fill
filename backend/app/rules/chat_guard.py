"""채팅 안전 규칙 (F07).

응급으로 보이는 표현이 있으면 AI에게 넘기지 않고 고정 안내 문구를 돌려준다.
판정은 이 규칙이 하고, AI는 판정하지 않는다. 아래 표현 목록은 예시이며 계속 보완한다.
FastAPI·DB에 의존하지 않는 순수 함수만 둔다.
"""

import re
from dataclasses import dataclass

EMERGENCY_PATTERNS: tuple[str, ...] = (
    r"숨\s*(이|을)?\s*(안|못)\s*쉬",
    r"의식\s*(이|을)?\s*(없|잃)",
    r"과다\s*복용",
    r"(한꺼번에|한\s*번에|많이|통째로)\s*(다\s*)?(먹었|삼켰)",
    r"경련",
    r"자살|죽고\s*싶",
)

EMERGENCY_REPLY = (
    "응급 상황일 수 있습니다. 지금 바로 119에 연락하거나 가까운 응급실을 방문하세요. "
    "마음이 힘드시다면 자살예방상담전화 109에서 24시간 상담받을 수 있습니다."
)

NO_SOURCE_REPLY = (
    "질문과 관련된 약 정보를 찾지 못했습니다. 약 이름이나 성분 이름을 넣어 다시 질문해 주세요. "
    "정확한 내용은 의사 또는 약사와 상담하세요."
)


WEB_NUMBER_REPLY = (
    "AI 답변에 백과사전 내용에 없는 숫자(용량·횟수·나이 등)가 들어 있어 보여 드리지 않습니다. "
    "백과사전의 숫자는 복약 기준으로 확인되지 않았으니, 아래 링크를 직접 확인하고 복용량은 의사 또는 약사와 상담하세요."
)

UNGROUNDED_REPLY = (
    "AI 답변에 약 정보에 없는 숫자(용량·횟수·나이 등)가 들어 있어 보여 드리지 않습니다. "
    "아래 근거 약 정보를 직접 확인하고, 복용량은 의사 또는 약사와 상담하세요."
)

SUGGEST_REPLY = "찾으시는 약 이름을 정확히 찾지 못했어요. 혹시 아래 약 중에 찾으시는 약이 있나요? 누르면 그 이름으로 다시 찾아볼게요."

DOSE_NOTE = "※ 복용량·횟수는 처방이나 약 포장의 설명서, 의사·약사의 안내를 따르세요."

SAFETY_NOTE = "※ 등록된 정보에서 경고가 확인되지 않았다고 안전하다는 뜻은 아니에요. 드시기 전에 의사 또는 약사와 상담하세요."

NO_SIDE_EFFECT_NOTE = (
    "※ 찾은 자료에 {topic} 내용이 없었다는 뜻이지, {topic}{particle} 없다는 뜻은 아니에요. "
    "약 포장의 설명서를 확인하거나 의사 또는 약사와 상담하세요."
)

# AI가 "부작용·이상반응이 없다"고 말하는 표현 (자료에 없는 것을 '없다'로 바꿔 말하는 경우)
# 자료에 없는 것을 '없다'고 단정하는 표현 ('부작용이 없어요', '주의해야 할 음식은 없어요'). '부작용 내용이 없다'는 괜찮다
_NO_SIDE_EFFECTS = re.compile(
    r"(부작용|이상\s*반응|음식|주의\s*사항|상호\s*작용)(?!\s*(내용|정보|항목))[^.。\n]{0,15}(없습니다|없어요|없다|없음)"
)

# AI가 "괜찮다·안전하다"고 단정하는 표현 (소형 모델이 지시를 어기고 자주 씀)
_OVERCONFIDENT = re.compile(
    r"괜찮(습니다|아요|다)|안전(합니다|해요|하다)|문제\s*(없습니다|없어요|없다)|복용하셔도\s*됩니다"
    r"|(먹어|드셔|복용해|마셔)도\s*(됩니다|돼요|되요)"
)

# 숫자 하나 (1, 500, 0.5, 1,000)
_NUMBER = re.compile(r"\d+(?:[.,]\d+)*")


@dataclass(frozen=True)
class GuardResult:
    emergency: bool
    matched: tuple[str, ...] = ()


def check_message(text: str, patterns: tuple[str, ...] = EMERGENCY_PATTERNS) -> GuardResult:
    """사용자 메시지에서 응급 표현을 찾는다."""
    matched = tuple(m.group(0) for p in patterns if (m := re.search(p, text)))
    return GuardResult(emergency=bool(matched), matched=matched)


def _number_value(text: str) -> str:
    """숫자 표기를 값으로 맞춘다: "1,000" → "1000", "300.0" → "300", "0.50" → "0.5"."""
    n = text.replace(",", "")
    if "." in n:
        n = n.rstrip("0").rstrip(".")
    return n


def ungrounded_numbers(reply: str, context: str) -> tuple[str, ...]:
    """AI 답변의 숫자 중 근거(context)에 없는 것을 돌려준다.

    소형 모델은 근거에 없는 용량·횟수·나이를 지어내므로, 숫자는 근거에 있는 것만 허용한다.
    표기만 다른 같은 값("300.0"과 "300", "1,000"과 "1000")은 같은 숫자로 본다.
    """
    allowed = {_number_value(n) for n in _NUMBER.findall(context)}
    return tuple(n for n in _NUMBER.findall(reply) if _number_value(n) not in allowed)


def has_overconfident_claim(reply: str) -> bool:
    """AI 답변이 '괜찮다·안전하다'고 단정하는지 확인한다. 이때 서비스가 SAFETY_NOTE를 붙인다."""
    return bool(_OVERCONFIDENT.search(reply))


# 복용량·횟수를 권하는 문장: 숫자+단위와 권하는 말이 함께 있다 ('1일 2회 식후에 복용하는 것을 권장해요')
# 출처를 밝혀 옮기는 문장('설명서에는 1일 2회로 적혀 있어요')은 권하는 말이 없어 걸리지 않는다
_DOSE_AMOUNT = re.compile(r"\d+(?:[.,]\d+)*\s*(회|번|정|알|캡슐|포|병|mg|밀리그램|ml|mL|g|그램|방울|스푼)")
_DOSE_ADVICE_WORDS = re.compile(
    r"권장|권해|권합|드세요|드시면|드시는\s*것이|복용하세요|복용하시면|복용하는\s*것이\s*좋|먹으세요|먹으면\s*(돼|됩)|드시길|복용하시길"
)


def is_dose_advice(sentence: str) -> bool:
    return bool(_DOSE_AMOUNT.search(sentence) and _DOSE_ADVICE_WORDS.search(sentence))


# 문장과 문장 사이 (마침표 등 뒤 공백, 또는 줄바꿈). 나눈 뒤에도 사이 글자를 지키려고 괄호로 묶는다
_SENTENCE_GAP = re.compile(r"((?<=[.!?。])[ \t]+|\n+)")


def _drop_sentences(reply: str, bad) -> tuple[str, bool]:
    parts = _SENTENCE_GAP.split(reply)
    kept: list[str] = []
    dropped = False
    for i in range(0, len(parts), 2):
        sentence, gap = parts[i], parts[i + 1] if i + 1 < len(parts) else ""
        if bad(sentence):
            dropped = True
            continue
        kept.append(sentence + gap)
    return "".join(kept).strip(), dropped


def drop_overconfident(reply: str) -> tuple[str, bool]:
    """'괜찮다·안전하다·먹어도 된다'고 단정하는 문장을 뺀다. (남은 답변, 뺀 문장이 있는지)."""
    return _drop_sentences(reply, has_overconfident_claim)


def drop_dose_advice(reply: str) -> tuple[str, bool]:
    """복용량·횟수를 권하는 문장을 뺀다. (남은 답변, 뺀 문장이 있는지)."""
    return _drop_sentences(reply, is_dose_advice)


def claims_no_side_effects(reply: str) -> bool:
    """AI 답변이 '부작용(음식·주의사항·상호작용)이 없다'고 말하는지 확인한다. 이때 서비스가 no_info_note()를 붙인다."""
    return bool(_NO_SIDE_EFFECTS.search(reply))


def no_info_note(reply: str) -> str:
    """단정한 주제(부작용·음식 등)에 맞춘 바로잡는 안내."""
    m = _NO_SIDE_EFFECTS.search(reply)
    topic = re.sub(r"\s+", "", m.group(1)) if m else "부작용"
    topic = {"이상반응": "부작용", "주의사항": "주의할 내용", "음식": "주의할 음식"}.get(topic, topic)
    particle = "이" if _has_batchim(topic[-1]) else "가"
    return NO_SIDE_EFFECT_NOTE.format(topic=topic, particle=particle)


# 줄 앞의 목록 기호 (*, -, •, 1.) 와 굵은 글씨 표시
_LIST_MARK = re.compile(r"^\s*(?:[*\-•]|\d+[.)])\s+")
_BOLD = re.compile(r"\*\*(.+?)\*\*")


def flatten_markdown(reply: str) -> str:
    """목록·굵은 글씨로 된 답변을 이어진 문장으로 바꾼다. 목록이 없으면 그대로 돌려준다."""
    text = _BOLD.sub(r"\1", reply)
    lines = [line.strip() for line in text.splitlines()]
    if not any(_LIST_MARK.match(line) for line in lines):
        return text
    parts = []
    for line in lines:
        if not line:
            continue
        line = _LIST_MARK.sub("", line).strip()
        # '다음과 같습니다:'처럼 목록을 여는 문장의 콜론은 마침표로
        parts.append(line[:-1] + "." if line.endswith(":") else line)
    return " ".join(parts)


# '~습니다'체 → '~요'체. 흔하고 바꿔도 뜻이 같은 어미만 바꾼다 (다릅니다·높습니다처럼 불규칙한 것은 그대로)
_ENDINGS: tuple[tuple[str, str], ...] = (
    ("하시기 바랍니다", "하세요"),
    ("시기 바랍니다", "세요"),
    ("십시오", "세요"),
    ("있습니다", "있어요"),
    ("없습니다", "없어요"),
    ("않습니다", "않아요"),
    ("좋습니다", "좋아요"),
    ("됩니다", "돼요"),
    ("합니다", "해요"),
    ("줍니다", "줘요"),
    ("납니다", "나요"),
)
_END = r"(?=[\s.,!?)]|$)"
_IPNIDA = re.compile(r"([가-힣])입니다" + _END)


def _has_batchim(char: str) -> bool:
    return (ord(char) - 0xAC00) % 28 != 0


def soften_endings(reply: str) -> str:
    """'~습니다', '~십시오'로 끝난 말을 친근한 '~요'로 바꾼다 (MedGemma가 해요체 지시를 자주 어김)."""
    for old, new in _ENDINGS:
        reply = re.sub(old + _END, new, reply)
    # '입니다'는 앞 글자 받침에 따라 '이에요'/'예요' ('약입니다' → '약이에요', '해열제입니다' → '해열제예요')
    return _IPNIDA.sub(lambda m: m.group(1) + ("이에요" if _has_batchim(m.group(1)) else "예요"), reply)

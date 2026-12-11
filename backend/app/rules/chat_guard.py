"""채팅 안전 규칙 (F07).

응급으로 보이는 표현이 있으면 AI에게 넘기지 않고 고정 안내 문구를 돌려준다.
판정은 이 규칙이 하고, AI는 판정하지 않는다. 아래 표현 목록은 예시이며 계속 보완한다.
FastAPI·DB에 의존하지 않는 순수 함수만 둔다.
"""

import re
from difflib import SequenceMatcher
from dataclasses import dataclass

EMERGENCY_PATTERNS: tuple[str, ...] = (
    r"숨\s*(이|을)?\s*(안|못)\s*쉬",
    r"의식\s*(이|을)?\s*(없|잃)",
    r"과다\s*복용",
    r"(한꺼번에|한\s*번에|많이|통째로)\s*(다\s*)?(먹었|삼켰)",
    r"경련",
    r"자살|죽고\s*싶",
    # 심한 알레르기 반응(아나필락시스)·출혈 증상 — 몇 분 만에 위험해질 수 있어 검색하지 않고 바로 119 안내.
    # 정보를 묻는 말('호흡곤란 부작용 있어?')은 걸리지 않도록 겪고 있는 증상 표현만 쓴다
    r"숨\s*(이|을|쉬기|쉬는\s*게)?\s*(힘들|가쁘|가빠|차요|차서|차고|막혀|막히|답답)",
    r"호흡\s*(이)?\s*(곤란해|곤란하|힘들|가빠|가쁘)",
    r"목\s*(이|안이|구멍이)?\s*(조여|조이|막혀|막히|부어서\s*숨)",
    r"(입술|얼굴|혀|눈두덩이?|눈)\s*(이|가)?\s*(붓|부었|부어|퉁퉁)",
    r"(온몸|전신)\s*(에|이)?\s*(두드러기|발진|붉어)",
    r"피\s*(를)?\s*(토했|토해|토하)|토혈|각혈",
    r"(검은|까만|시커먼)\s*(색\s*)?(변|똥)|혈변|피\s*(가\s*)?(섞인|나오는)\s*(변|똥)",
    r"가슴\s*(이)?\s*(아파|아프|조여|조이|찢어)",
    r"쓰러졌|쓰러질\s*것\s*같|정신\s*(이)?\s*(없|잃|흐려)|의식\s*(이)?\s*(흐려|희미)",
    # 멈추지 않는 출혈 (실측: '피가 안멈춰 어떻게?'가 약 검색으로 넘어가 '약 정보를 찾지 못했어요'로 끝남).
    # '피가 잘 안 멈춰?'(와파린 성질을 묻는 말)는 '잘'이 끼어 걸리지 않는다
    r"(피|출혈|코피)\s*(가|이)?\s*(계속\s*)?(안|못)\s*멈|(피|출혈|코피)\s*(가|이)?\s*(계속\s*)?멈추지\s*(않|안)"
    r"|지혈\s*(이)?\s*(안|못)\s*(돼|되|해)|피\s*(가|이)?\s*(계속|많이)\s*(나|흘러|흐르|쏟아)",
)

EMERGENCY_REPLY = (
    "응급 상황일 수 있어요. 지금 바로 119에 연락하거나 가까운 응급실을 방문하세요. "
    "마음이 힘드시다면 자살예방상담전화 109에서 24시간 상담받을 수 있어요."
)

# 몸의 응급 증상(알레르기 반응·출혈·과다복용 등)에는 119 안내만 (자살예방 안내가 붙으면 어색하다)
BODY_EMERGENCY_REPLY = (
    "응급 상황일 수 있어요. 지금 바로 119에 연락하거나 가까운 응급실을 방문하세요. "
    "먹은 약의 포장이나 이름을 함께 챙기면 도움이 돼요."
)
_MIND_EMERGENCY = re.compile(r"자살|죽고\s*싶")

NO_SOURCE_REPLY = (
    "질문과 관련된 약 정보를 찾지 못했어요. 약 이름이나 성분 이름을 넣어 다시 질문해 주세요. "
    "정확한 내용은 의사 또는 약사와 상담하세요."
)


WEB_NUMBER_REPLY = (
    "AI 답변에 백과사전 내용에 없는 숫자(용량·횟수·나이 등)가 들어 있어 보여 드리지 않아요. "
    "백과사전의 숫자는 복약 기준으로 확인되지 않았으니, 아래 링크를 직접 확인하고 복용량은 의사 또는 약사와 상담하세요."
)

UNGROUNDED_REPLY = (
    "AI 답변에 약 정보에 없는 숫자(용량·횟수·나이 등)가 들어 있어 보여 드리지 않아요. "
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
    r"|(먹어|드셔|복용해|마셔)도\s*(됩니다|돼요|되요|되지만)"
    # '아스피린과 함께 먹을 수 있어요', '같이 복용 가능해요' — 병용을 허락하는 말 (실측: LFM3 2B가 와파린+아스피린에 이렇게 답함)
    # '같이 먹을 수 있는지 약사에게 확인하세요'처럼 묻는 말은 걸리지 않게 끝맺는 말만 본다
    r"|(함께|같이|병용)\s*(먹을|드실|복용할|복용하실|사용할|마실)\s*수\s*있(어요|습니다|다|음|지만)(?![가-힣])"
    r"|(함께|같이)\s*(복용|병용|사용)\s*(이|해도|하셔도)?\s*가능(해요|합니다|하다|함)"
    # '일반적으로 안전하지만…', '안전한 약이에요' ('안전하지 않아요·안전성은'은 걸리지 않음)
    r"|안전(하지만|한\s*(약|편|성분))"
    # '함께 먹어도 되는 약은 …' — 설명서의 '농도를 덜 높이는 약'을 거꾸로 읽어 안전하다고 단정함 (실측: 엘리퀴스 병용 질문)
    r"|(먹어|드셔|복용해|복용하셔|마셔)도\s*되는\s*(약|것|음식|성분)"
)

# 숫자 하나 (1, 500, 0.5, 1,000)
_NUMBER = re.compile(r"\d+(?:[.,]\d+)*")


@dataclass(frozen=True)
class GuardResult:
    emergency: bool
    matched: tuple[str, ...] = ()


def emergency_reply(text: str) -> str:
    """응급 안내 문구. 마음이 힘들다는 표현이 있을 때만 자살예방상담전화를 함께 안내한다."""
    return EMERGENCY_REPLY if _MIND_EMERGENCY.search(text) else BODY_EMERGENCY_REPLY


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


# 앞 문장에 기대는 이음말. 앞 문장이 빠지면 뗀다 (실측: LFM3 '함께 먹을 수 있어요'를 빼자 '다만, 알칼리제제나…'가 남음)
_LEADING_JOIN = re.compile(r"^(?:하지만|그러나|다만|그런데|그래도|대신|또한|게다가)[,\s]+")


def drop_leading_join(sentence: str) -> str:
    """앞 문장이 빠져 붕 뜬 이음말('다만, …')을 뗀다."""
    return _LEADING_JOIN.sub("", sentence, count=1)


def _drop_sentences(reply: str, bad) -> tuple[str, bool]:
    """bad인 문장을 뺀다. 문장을 뺀 바로 다음 문장의 이음말('다만·하지만·또한')도 뗀다. (남은 답변, 뺀 문장이 있는지)."""
    parts = _SENTENCE_GAP.split(reply)
    kept: list[str] = []
    dropped = after_drop = False
    for i in range(0, len(parts), 2):
        sentence, gap = parts[i], parts[i + 1] if i + 1 < len(parts) else ""
        if bad(sentence):
            dropped = after_drop = True
            continue
        if after_drop and sentence.strip():
            sentence = drop_leading_join(sentence)
            after_drop = False
        kept.append(sentence + gap)
    return "".join(kept).strip(), dropped


# 앞에서 그 항목을 말해 놓고 '찾은 자료에는 (위와 같은) 부작용 내용이 없어요'라고 덧붙인 문장 (실측: LFM3 와파린 부작용).
# 찾은 자료에 그 항목이 실제로 있을 때만 뺀다 (자료에 정말 없으면 맞는 말이라 둔다). 음식 안내('우유에 대한 내용이 없어요')는 항목 낱말이 없어 걸리지 않는다
_NO_INFO_TOPIC = re.compile(
    r"(?:자료|설명서|결과)[^.!?\n]{0,20}?(부작용|이상\s*반응|상호\s*작용|주의\s*사항|효능|용법|사용법)[^.!?\n]{0,12}?"
    r"(?:내용|정보)[이가은는]?\s*(?:없|나와\s*있지|적혀\s*있지)"
)
_TOPIC_SECTIONS = {"부작용": ("부작용", "이상반응"), "이상반응": ("부작용", "이상반응"), "상호작용": ("상호작용",),
                   "주의사항": ("주의사항",), "효능": ("효능",), "용법": ("사용법", "용법"), "사용법": ("사용법", "용법")}


def drop_contradicting_no_info(reply: str, context: str) -> str:
    """찾은 자료에 그 항목(부작용 등)이 있는데 '자료에 ○○ 내용이 없어요'라고 한 문장을 뺀다."""
    def contradicts(sentence: str) -> bool:
        m = _NO_INFO_TOPIC.search(sentence)
        if not m:
            return False
        names = _TOPIC_SECTIONS.get(re.sub(r"\s+", "", m.group(1)), ())
        return any(re.search(rf"^-\s*{n}\s*:", context, re.MULTILINE) for n in names)

    return _drop_sentences(reply, contradicts)[0]


# AI가 도구 결과를 그대로 옮겨 적은 것 (실측: E4B '[증상으로 약 찾기] 식약처 e약은요에서 효능에 …이 적힌 약 5개. 사리돈에이정: 이 약은 …').
# 도구 이름표는 떼고, 결과 줄을 옮긴 문장('제품명: 이 약은 …', '…에서 효능에 …이 적힌 약 N개')은 뺀다 — 약 목록과 원문은 규칙이 답 아래에 붙인다
_TOOL_TAG = re.compile(
    r"^\s*\[(?:우리 약 정보 검색|식약처 약 설명서|백과사전 검색|내 복약 목록|같이 먹어도 되는지 확인|증상으로 약 찾기"
    r"|식약처 DUR 병용금기|확인한 약|도구 결과)\]\s*"
)
_COPIED_RESULT = re.compile(
    r"^\s*-?\s*[가-힣A-Za-z0-9().·]{2,40}\s*:\s*[\"“]?이\s*약은|e약은요에서\s*효능에\s*.{0,30}적힌\s*약\s*\d+\s*개"
)


def strip_tool_echo(sentence: str) -> str:
    """도구 이름표('[증상으로 약 찾기] …')를 떼고, 도구 결과를 옮긴 문장이면 빈 문자열."""
    text = _TOOL_TAG.sub("", sentence)
    return "" if _COPIED_RESULT.search(text) else text


# AI가 프롬프트의 지시문(또는 지시문 같은 말)을 답으로 옮겨 적은 문장
# 실측: '…술(알코올)에 대한 주의를 쉬운 해요체로 풀어 쓴다.', '3인칭으로 말하고 쉬운 해요체로 말한다.'
_INSTRUCTION_ECHO = re.compile(
    r"해요체|인칭|존댓말|반말로|말투|풀어\s*쓴|그대로\s*옮기|(?:첫|마지막)\s*문장[은을]|말로\s*끝내"
    r"|\[(?:중요|참고|도구 결과|답하기 전에|이번 답)\]|도구\s*결과|목록\s*없이"
    r"|(?:쓴|말한|답한|끝낸|옮긴|고른|줄인)다[.!]?\s*$"
)


# AI가 대화를 지어내 사용자 말을 이어 쓴 곳 ('사용자: 이 약이 안전하나요? …'). 그 뒤는 묻지도 않은 질문과
# 근거 없는 답이라 통째로 버린다 (실측: LFM3 2B가 '사용자:' 줄을 네 번 지어내고 '와파린은 일반적으로 안전하지만'이라고 답함)
_FABRICATED_TURN = re.compile(
    r"(?:^|\n|(?<=[.!?。])[ \t]+)[ \t]*(?:사용자|질문자|환자|user|human|질문|q)[ \t]*[:：]", re.IGNORECASE
)


# AI가 도구 결과의 설명서 머리('[식약처 e약은요] 제품명 (업체) 상호작용: …')부터 원문을 통째로 붙여 넣기 시작한 곳.
# 그 뒤는 쉬운 말로 바꾸지 않은 설명서 원문이라 버린다 (실측: E4B가 앞 문단을 잘 쓰고 뒤에 상호작용·부작용 전문을 붙이다 출력 한도에서 잘림)
_PASTED_SOURCE = re.compile(r"\[(?:mock\s*)?(?:식약처|농림축산검역본부)[^\]\n]{0,40}\]")


def is_fabricated_turn(sentence: str) -> bool:
    """AI가 지어낸 사용자 말('사용자: …', 'Q: …')로 시작하거나 설명서 원문을 붙여 넣기 시작한 문장인지 (그 뒤는 받지 않는다)."""
    return bool(_FABRICATED_TURN.match(sentence.lstrip()) or _PASTED_SOURCE.search(sentence))


def cut_fabricated_turns(text: str) -> str:
    """AI가 지어낸 사용자 말이나 붙여 넣은 설명서 원문이 시작하는 곳부터 끝까지 뺀다."""
    cuts = [m.start() for m in (_FABRICATED_TURN.search(text), _PASTED_SOURCE.search(text)) if m]
    return text[: min(cuts)].rstrip() if cuts else text


def is_instruction_echo(sentence: str) -> bool:
    """답에 섞인 지시문인지 (문장 쓰는 법·말투를 말하거나 '~쓴다·~말한다'로 끝남)."""
    return bool(_INSTRUCTION_ECHO.search(sentence.strip()))


# AI 자기 지식으로 답한 일반 건강 정보에 붙이는 표시 (근거 자료로 답한 것과 구분)
GENERAL_HEALTH_NOTE = "※ AI가 알려 드리는 일반 건강 정보예요. 공식 약 설명서를 근거로 한 내용이 아니니 참고로만 보시고, 진단·치료는 의사·약사와 상의하세요."


def drop_number_sentences(reply: str) -> tuple[str, bool]:
    """숫자가 든 문장을 뺀다 — 근거 없이 쓴 기간·용량·횟수 (일반 건강 정보 답에서). (남은 답변, 뺀 문장이 있는지)."""
    return _drop_sentences(reply, lambda s: bool(re.search(r"\d", s)))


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
    # 실측: '술을 마시고 머리가 아플 때 먹는 약은 다음과 같습니다.'
    ("같습니다", "같아요"),
    ("겠습니다", "겠어요"),
    ("했습니다", "했어요"),
    ("였습니다", "였어요"),
    ("었습니다", "었어요"),
    ("았습니다", "았어요"),
    ("받습니다", "받아요"),
    ("드립니다", "드려요"),
    ("됩니다", "돼요"),
    ("합니다", "해요"),
    ("줍니다", "줘요"),
    ("납니다", "나요"),
)
_END = r"(?=[\s.,!?)]|$)"
_IPNIDA = re.compile(r"([가-힣])입니다" + _END)


def _has_batchim(char: str) -> bool:
    return (ord(char) - 0xAC00) % 28 != 0


# 반말로 끝난 문장 ('~약이야.', '~있어.') — 반말로 물으면 4B가 따라서 반말로 답한다 (실측: '나프록센 성분의 약이야.')
# 물음표로 끝난 말은 되묻는 말이라 그대로 둔다 ('마셔도 돼?'를 '마셔도 돼요?'로 바꾸면 단정 문장처럼 보인다)
_SENT_END = r"(?=[.!]|\s*$)"
_BANMAL_IYA = re.compile(r"([가-힣])이야" + _SENT_END, re.MULTILINE)
_BANMAL_YA = re.compile(r"([가-힣])야" + _SENT_END, re.MULTILINE)
_BANMAL_EO = re.compile(r"(있어|없어|돼|해|좋아|않아|같아|봐|줘)" + _SENT_END, re.MULTILINE)
# '~다'로 끝난 평서문 (실측: 프롬프트의 '확인된 경고가 없다'를 그대로 베껴 '확인된 경고가 없다.'로 답함)
_PLAIN_DA = re.compile(r"(없|있|된|않|좋|한)다" + _SENT_END, re.MULTILINE)
_PLAIN_DA_TO = {"없": "없어요", "있": "있어요", "된": "돼요", "않": "않아요", "좋": "좋아요", "한": "해요"}
# 설명서 말투 '~었다·~는다' (실측: AI가 허가정보를 그대로 옮겨 '…입증되었다.', '…병용하지 않는다.', '…영향을 미친다.')
_PLAIN_MORE: tuple[tuple[re.Pattern[str], str], ...] = tuple(
    (re.compile(old + _SENT_END, re.MULTILINE), new)
    for old, new in (
        # ㅆ 받침 + 다 ('되었다·했다·갔다·그랬다') → '~어요'
        (r"([가-힣])다", lambda m: m.group(1) + "어요" if (ord(m.group(1)) - 0xAC00) % 28 == 20 else m.group(0)),
        (r"하다", "해요"),
        (r"않는다", "않아요"),
        (r"없는다", "없어요"),
        (r"미친다", "미쳐요"),
        (r"나타난다", "나타나요"),
        (r"생긴다", "생겨요"),
        (r"([높늘줄])인다", lambda m: m.group(1) + "여요"),
        (r"([시걸])킨다", r"\1켜요"),
        (r"걸린다", "걸려요"),
        (r"준다", "줘요"),
        (r"것이다", "거예요"),
        (r"([가-힣])이다", lambda m: m.group(1) + ("이에요" if _has_batchim(m.group(1)) else "예요")),
    )
)
# '해야.', '먹어야.'처럼 '야'가 '~해야'의 끝인 말은 바꾸지 않는다
_NOT_YA = set("해어아워와려")


def _soften_banmal(reply: str) -> str:
    reply = _BANMAL_IYA.sub(lambda m: m.group(1) + "이에요", reply)
    reply = _BANMAL_YA.sub(
        lambda m: m.group(0) if m.group(1) in _NOT_YA or _has_batchim(m.group(1)) else m.group(1) + "예요", reply
    )
    for pattern, new in _PLAIN_MORE:
        reply = pattern.sub(new, reply)
    reply = _PLAIN_DA.sub(lambda m: _PLAIN_DA_TO[m.group(1)], reply)
    return _BANMAL_EO.sub(lambda m: m.group(1) + "요", reply)


def soften_endings(reply: str) -> str:
    """'~습니다', '~십시오'·반말로 끝난 말을 친근한 '~요'로 바꾼다 (MedGemma가 해요체 지시를 자주 어김)."""
    for old, new in _ENDINGS:
        reply = re.sub(old + _END, new, reply)
    # '입니다'는 앞 글자 받침에 따라 '이에요'/'예요' ('약입니다' → '약이에요', '해열제입니다' → '해열제예요')
    reply = _IPNIDA.sub(lambda m: m.group(1) + ("이에요" if _has_batchim(m.group(1)) else "예요"), reply)
    return _soften_banmal(reply)


# 문단 나누기: 4B가 답을 한 덩어리로 붙여 써서 읽기 힘들다. 문장의 주제가 바뀌거나 한 문단이 길어지면 줄을 띄운다.
# 앞에서부터 처음 맞는 주제를 쓴다 (상담 안내가 가장 먼저 — '부작용이 나타나면 의사와 상의하세요'는 상담 문단)
_TOPICS: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("상담", re.compile(r"의사|약사|상담|상의")),
    ("상호작용", re.compile(r"함께|같이|병용|상호작용")),
    ("부작용", re.compile(r"부작용|이상반응|나타날\s*수")),
    ("주의", re.compile(r"(?:투여|복용|사용|드시|먹으)(?:하)?(?:면|해서는)\s*안|금기|신중|주의|피하")),
    ("효능", re.compile(r"효능|효과|치료|완화|사용(?:돼|되|해|합)")),
)
PARAGRAPH_MAX_SENTENCES = 3
PARAGRAPH_GAP = "\n\n"


def sentence_topic(sentence: str) -> str | None:
    return next((name for name, pattern in _TOPICS if pattern.search(sentence)), None)


class ParagraphBreaker:
    """문장을 하나씩 받아 그 문장 앞에 넣을 사이 글자('', ' ', 줄 띄움)를 정한다. 스트리밍과 최종 답변이 같이 쓴다.

    names를 주면(여러 약 질문) 주제 대신 약 이름이 바뀔 때 문단을 나눈다 (약마다 한 문단).
    """

    def __init__(self, names: tuple[str, ...] | list[str] = ()) -> None:
        self.names = tuple(names)
        self.topic: str | None = None
        self.count = 0

    def gap_before(self, sentence: str) -> str:
        if self.names:
            topic = next((n for n in self.names if mentions_name(sentence, n)), None)
        else:
            topic = sentence_topic(sentence)
        if self.count == 0:
            gap = ""
        elif self.count >= PARAGRAPH_MAX_SENTENCES or (topic and self.topic and topic != self.topic):
            gap = PARAGRAPH_GAP
        else:
            gap = " "
        if gap == PARAGRAPH_GAP:
            self.topic, self.count = None, 0
        self.topic = self.topic or topic
        self.count += 1
        return gap


def paragraphize(reply: str, names: tuple[str, ...] | list[str] = ()) -> str:
    """답변을 주제별(여러 약이면 약별) 짧은 문단(최대 3문장)으로 나눈다."""
    breaker = ParagraphBreaker(names)
    sentences = [s.strip() for s in _SENTENCE_GAP.split(reply)[::2] if s.strip()]
    return "".join(breaker.gap_before(s) + s for s in sentences)


# 의사용 문장 → 환자에게 하는 말. 식약처 허가정보는 의사·약사가 읽는 글이라 AI가 '투여해야 해요', '충분히 설명해야 해요'처럼
# 의사가 할 일을 사용자에게 그대로 옮긴다. 뜻이 분명한 표현은 바꾸고, 바꿀 수 없는 의사용 문장은 뺀다.
CLINICIAN_NOTE = "이 약을 쓰는 방법은 처방한 의사나 약사의 안내를 따르세요."
_PATIENT_REWRITES: tuple[tuple[re.Pattern[str], str], ...] = (
    # '~나타나면 투여를 중지하고 적절한 처치를 해요' → 스스로 끊으라고 하지 않고 알리라고 한다
    (re.compile(r"(나타나면|생기면|있으면)\s*,?\s*(?:바로\s*)?투여를\s*중[지단][^.!?]*"), r"\1 바로 의사나 약사에게 알리세요"),
    # '~ 환자에게는 투여하면 안 돼요' → '~ 분은 이 약을 복용하면 안 돼요'
    (
        re.compile(r"\s*환자(?:에게는|에게|는|의\s*경우에는)?\s*투여하(?:면\s*안\s*(?:돼요|됩니다|된다)|지\s*(?:말아야|않아야)\s*(?:해요|합니다|한다)|지\s*마세요)"),
        r" 분은 이 약을 복용하면 안 돼요",
    ),
    # '~ 환자에게는 신중히 투여해야 해요' → '~ 분은 복용 전에 의사나 약사에게 꼭 알리세요'
    (
        re.compile(r"\s*환자(?:에게는|에게|는|의\s*경우에는)?\s*신중(?:히|하게)\s*투여(?:해야\s*(?:해요|합니다|한다)|한다|하세요|해요)"),
        r" 분은 복용 전에 의사나 약사에게 꼭 알리세요",
    ),
    # 병용 표현: '~와 병용투여를 권고하지 않아요' → '~와 함께 복용하지 않는 것이 좋아요', '병용투여하지 말 것' → '함께 복용하면 안 돼요'
    # (실측: 엘리퀴스 병용 질문의 핵심 문장 '…강력한 저해제와 병용투여를 권고하지 않습니다'가 '투여' 때문에 통째로 빠짐)
    (re.compile(r"병용\s*투여(?:를|는)?\s*권(?:고|장)하지\s*않(?:아요|습니다|는다|음)"), "함께 복용하지 않는 것이 좋아요"),
    (re.compile(r"병용\s*투여하(?:지\s*(?:않아야|말아야)\s*(?:해요|합니다|한다)|지\s*말\s*것|면\s*안\s*(?:돼요|됩니다|된다))"), "함께 복용하면 안 돼요"),
    (re.compile(r"병용\s*투여\s*(?:시|할\s*때|하면)"), "함께 복용하면"),
    (re.compile(r"병용\s*투여"), "함께 복용"),
    # '~있으므로 주의깊게 관찰해야 해요' / '~약물이 아니므로 충분히 설명해야 해요' → 앞부분만 남긴다
    (re.compile(r"있(?:으므로|으니까?|기\s*때문에)\s*,?\s*[^.!?]*?(?:관찰|처치|설명해야|설명한다|설명해요|설명할\s*필요)[^.!?]*"), "있어요"),
    (re.compile(r"아니(?:므로|니까?|기\s*때문에)\s*,?\s*[^.!?]*?(?:관찰|처치|설명해야|설명한다|설명해요|설명할\s*필요)[^.!?]*"), "아니에요"),
)
# 바꾸고 나서도 남아 있으면 의사가 할 일을 말하는 문장이다
_CLINICIAN_ONLY = re.compile(r"투여|처치|관찰해|관찰한다|설명해야|설명할\s*필요|감량|관리\s*하에|용량을\s*조절")


def to_patient_voice(sentence: str) -> str | None:
    """의사용 문장을 환자에게 하는 말로 바꾼다. 바꿀 수 없는 의사용 문장이면 None (빼야 함).

    의사용 말이 나열 항목 안에만 있으면 그 항목만 뗀다
    (실측: 메토트렉세이트 부작용 23개 나열의 마지막 '수막강투여 후 급성 폐부종'의 '투여' 때문에 문장째 빠져 답이 안내 두 줄만 남음).
    """
    for pattern, repl in _PATIENT_REWRITES:
        sentence = pattern.sub(repl, sentence)
    if not _CLINICIAN_ONLY.search(sentence):
        return sentence
    items = _list_items(sentence)
    bad = [item for item in items if _CLINICIAN_ONLY.search(item)]
    if bad and len(bad) * 2 <= len(items):
        out = _remove_items(sentence, bad)
        if out and not _CLINICIAN_ONLY.search(out):
            return out
    return None


def patient_voice(reply: str) -> tuple[str, bool]:
    """답변 전체의 의사용 문장을 바꾸거나 뺀다. (바뀐 답변, 뺀 문장이 있는지)."""
    parts = _SENTENCE_GAP.split(reply)
    kept: list[str] = []
    dropped = False
    for i in range(0, len(parts), 2):
        sentence, gap = parts[i], parts[i + 1] if i + 1 < len(parts) else ""
        changed = to_patient_voice(sentence)
        if changed is None:
            dropped = True
            continue
        kept.append(changed + gap)
    return "".join(kept).strip(), dropped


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


# 동물용 약 답변: 상담 대상은 의사·약사가 아니라 수의사다 (사용자 요청)
_VET_PAIRS = re.compile(r"의사\s*(?:나|또는|와|·|,)\s*약사")
_VET_SINGLE = re.compile(r"(?<!수)의사(?!용|결정|소통|표현)")
ANIMAL_WORDS = re.compile(r"강아지|고양이|반려|동물|애완|가축|수의사|댕댕이|멍멍이|냥이")


def plain_shock(text: str) -> str:
    """설명서 표기 '쇽'을 '쇼크'로 (사용자 지적: '쇽'은 쇼크인지 속쓰림인지 헷갈린다). 답에 마지막으로 한 번 적용한다."""
    return text.replace("쇽", "쇼크")


def to_vet_voice(text: str) -> str:
    """'의사나 약사와 상담하세요' → '수의사와 상담하세요', '처방한 의사' → '처방한 수의사'."""
    return _VET_SINGLE.sub("수의사", _VET_PAIRS.sub("의사", text))


# 전문의약품: '복용을 중단하세요'를 처방 의사에게 연락하라는 말로 바꾼다.
# 와파린·혈압약·항경련제처럼 스스로 끊으면 더 위험한 약이 있다 (일반의약품 설명서의 '복용을 중지하고 상의'는 그대로 둔다)
RX_STOP = "약을 임의로 끊지 말고 처방한 의사에게 바로 연락하세요."
# '복용을 중단하세요', '와파린을 끊으세요', '그만 드세요' (RX_STOP의 '끊지 말고'는 걸리지 않는다)
_SELF_STOP = re.compile(r"(중단|중지)\s*(하|해)|끊(으세요|어야|고|으시|는\s*것|어요)|그만\s*(드세요|드시|복용|먹)")
# 앞의 조건 부분 ('두드러기가 나타났다면 ', '속쓰림이 심해지면 ')
_CONDITION = re.compile(r"^(.*?(?:면|경우에는|경우|때는|때))[\s,]")


def no_self_stop(sentence: str) -> str:
    """전문의약품 답변의 '복용을 중단하세요' 문장을 '임의로 끊지 말고 처방한 의사에게 연락하세요'로 바꾼다."""
    if not _SELF_STOP.search(sentence):
        return sentence
    m = _CONDITION.match(sentence)
    if m and not _SELF_STOP.search(m.group(1)):
        return f"{m.group(1)} {RX_STOP}"
    return RX_STOP


def no_self_stop_all(reply: str) -> str:
    parts = _SENTENCE_GAP.split(reply)
    return "".join(no_self_stop(p) if i % 2 == 0 else p for i, p in enumerate(parts))


# 여러 약 질문: 약마다 문단을 나누고, 자료를 못 찾은 약은 AI에게 묻지 않고 안내만 한다
# (실측: 한 번에 답하게 하면 자료가 없는 약을 "염증과 통증을 덜어주는 약"처럼 지어냄 — 숫자가 없어 숫자 검사로 못 막음)
_NAME_WORD = re.compile(r"[가-힣A-Za-z0-9]+")
_NAME_SIMILAR = 0.7


def _plain_name(name: str) -> str:
    return re.sub(r"\s+", "", name)


def mentions_name(sentence: str, name: str) -> bool:
    """문장이 그 약을 말하는지. AI가 오타를 고쳐 적은 이름('소염진퉁정' → '소염진통정')도 같은 약으로 본다."""
    target = _plain_name(name)
    if not target:
        return False
    if target in _plain_name(sentence):
        return True
    for word in _NAME_WORD.findall(sentence):
        head = word[: len(target)]  # 뒤에 붙은 조사는 뗀다
        if len(head) >= 3 and head[0] == target[0] and SequenceMatcher(None, head, target).ratio() >= _NAME_SIMILAR:
            return True
    return False


def _topic_particle(name: str) -> str:
    last = name.rstrip()[-1]
    return "은" if "가" <= last <= "힣" and _has_batchim(last) else "는"


def missing_drug_note(name: str) -> str:
    return f"{name}{_topic_particle(name)} 찾은 자료가 없어요. 약 이름이 맞는지 확인해 주세요."


# 나열 항목 근거 검사: 'A, B, C 등'처럼 3개 이상 나열한 문장은 항목마다 근거에 있어야 한다.
# 실측: 식약처 조회가 실패해 네이버 요약(부작용 없음)만 있을 때 "복통, 구역, 구토, 설사, 어지러움 등"을 지어냄 — 숫자가 없어 숫자 검사로 못 막음
UNVERIFIED_NOTE = "찾은 자료에서 확인되지 않은 내용은 뺐어요. 약 설명서를 보시거나 의사·약사에게 확인해 주세요."
_LIST_MIN_ITEMS = 3
# 항목 끝의 조사·'이에요/입니다' (실측: '…낙센정, 아낙스정이에요'의 '아낙스정이에요'를 근거에 없다고 보고 문장째 뺌)
_ITEM_END = re.compile(r"(?:\s*등.*|이에요|예요|에요|입니다|이고|이며|이나|나|과|와|이|가|을|를|은|는|의|도)$")


# 쉼표 앞이 나열 항목이 아니라 이어지는 말로 끝남 ('기침이 멈추지 않는다면, A, B, C …')
_CLAUSE_END = re.compile(r"(?:면|는데|은데|ㄴ데|지만|니까|라서|어서|아서|해서|하고|이고|으며|에는|때는)$")


def _list_items(sentence: str) -> list[str]:
    parts = [p.strip() for p in re.split(r"[,(]|\)", sentence) if p.strip()]
    if len(parts) < _LIST_MIN_ITEMS:
        return []
    first = parts[0].split()[-1]
    # 실측: '기침이 멈추지 않는다면, 프리비투스현탁액, …'의 '않는다면'을 근거에 없는 항목으로 보고 문장째 뺌
    head = [] if _CLAUSE_END.search(first) else [first]
    # 마지막 항목은 ' 등' 앞까지 ('혈액 응고 장애 등이' — 첫 낱말 '혈액'만 보면 지어낸 항목이 근거 검사를 통과함), 없으면 첫 낱말
    last = parts[-1]
    tail = last[: last.index(" 등")] if " 등" in last and len(last[: last.index(" 등")].split()) <= 5 else last.split()[0]
    items = [*head, *parts[1:-1], tail]
    cleaned = []
    for item in items:
        for _ in range(2):
            item = _ITEM_END.sub("", item).strip(" .")
        if len(item) >= 2:
            cleaned.append(item)
    return cleaned if len(cleaned) >= _LIST_MIN_ITEMS else []


def _grounded_item(item: str, plain: str) -> bool:
    """항목이 근거에 있는지. 띄어쓰기와 '의'는 무시하고('간효소 상승' = '간효소의 상승'),
    3글자 이상이면 끝 글자 하나는 달라도 같은 말로 본다('무력감' = '무력증', '피로감' = '피로').
    실측(와파린): AI가 설명서 말을 살짝 바꿔 적어 근거에 있는 부작용 문장이 통째로 빠짐.
    """
    word = _plain_name(item)
    if word in plain or word.replace("의", "") in plain.replace("의", ""):
        return True
    return len(word) >= 3 and word[:-1] in plain


def ungrounded_list_items(sentence: str, context: str) -> list[str]:
    """나열한 항목 중 근거(context)에 없는 것."""
    plain = _plain_name(context)
    return [item for item in _list_items(sentence) if not _grounded_item(item, plain)]


# 나열 맨 앞 항목 앞의 말이 주어·부사로 끝남 ('와파린은 출혈, …', '드물게 구역, …') — 그때만 맨 앞 항목을 뗄 수 있다
# ('드물게는 알레르기 반응, …'의 '반응'만 떼면 '알레르기 통증'처럼 말이 섞인다)
_BEFORE_HEAD = re.compile(r"(?:^|(?:은|는|이|가|도|로는|에는|에서는|게|으로)\s+)$")


def _item_pattern(item: str) -> re.Pattern[str]:
    return re.compile(r"\s*".join(re.escape(ch) for ch in _plain_name(item)))


def trim_ungrounded_list(sentence: str, context: str) -> str | None:
    """나열에서 근거에 없는 항목만 뗀다. 고칠 게 없으면 그대로, 떼기 어렵거나 절반 넘게 근거에 없으면 None(문장째 뺌).

    실측(와파린): '출혈, 혈액 응고 장애, 백혈구감소증 등'에서 지어낸 '혈액 응고 장애' 하나 때문에 문장째 빠져
    가장 중요한 '출혈'까지 사라짐 → '출혈, 백혈구감소증 등'으로 남긴다.
    """
    items = _list_items(sentence)
    bad = ungrounded_list_items(sentence, context)
    if not bad:
        return sentence
    if len(bad) * 2 > len(items):
        return None  # 대부분 지어냈으면 남은 것도 믿기 어렵다
    out = _remove_items(sentence, bad)
    return out if out and not ungrounded_list_items(out, context) else None


def _remove_items(sentence: str, items: list[str]) -> str | None:
    """나열에서 항목들을 쉼표와 함께 뗀다. 떼기 어려우면 None."""
    out = sentence
    for item in items:
        m = _item_pattern(item).search(out)
        if not m:
            return None
        after = re.match(r"\s*,\s*", out[m.end() :])
        before = re.search(r",\s*$", out[: m.start()])
        if after and (before or _BEFORE_HEAD.search(out[: m.start()])):
            out = out[: m.start()] + out[m.end() + after.end() :]  # 맨 앞·가운데 항목: 'X, ' 를 뗀다
        elif before:
            out = out[: before.start()] + out[m.end() :]  # 맨 끝 항목: ', X'를 뗀다 (뒤의 ' 등의'는 남김)
        else:
            return None
    return out


def drop_ungrounded_lists(reply: str, context: str) -> tuple[str, bool]:
    """근거에 없는 항목은 나열에서 떼고, 떼기 어려우면 문장을 뺀다. (남은 답변, 고친 것이 있는지)."""
    parts = _SENTENCE_GAP.split(reply)
    kept: list[str] = []
    changed = False
    for i in range(0, len(parts), 2):
        sentence, gap = parts[i], parts[i + 1] if i + 1 < len(parts) else ""
        fixed = trim_ungrounded_list(sentence, context)
        if fixed != sentence:
            changed = True
        if fixed:
            kept.append(fixed + gap)
    return "".join(kept).strip(), changed


# 부작용을 물었는데 설명서에 '치명적·쇼크' 같은 말이 붙은 심한 부작용이 있고 AI가 그걸 말하지 않으면 원문을 붙인다
# (실측: MedGemma 2 E4B가 와파린 부작용을 '혈액계에 문제가 생길 수 있어요'로 뭉뚱그려 '출혈'을 말하지 않음.
#  설명서마다 순서가 달라 '맨 앞 = 심한 것'이 아니므로 위치가 아니라 설명서에 적힌 심각도 말로 찾는다)
_SEVERITY = re.compile(r"치명|쇼크|쇽|아나필락시스|중대한|사망")
_SIDE_EFFECT_LINE = re.compile(r"^- 부작용:(.*?)(?=^- |\Z)", re.M | re.S)
_CLAUSE_SPLIT = re.compile(r"[,:;\n]|\(\d+\)|\d+\)|(?<=다)\.")
_SERIOUS_QUOTE_MAX = 45
_DENIED = re.compile(r"(?:않|없)[가-힣]*다$|보고되지|드물지\s*않")


def serious_side_effect_quote(context: str) -> str | None:
    """설명서 부작용 항목에서 심각도 말이 붙은 첫 구절 ('조직 또는 기관으로부터의 치명적이거나 치명적이지 않은 출혈')."""
    for body in _SIDE_EFFECT_LINE.findall(context):
        # 괄호 속 쉼표('쇽 증상(호흡곤란, 온몸이 붉어짐)')에서 나누지 않도록 괄호를 먼저 꺼내 둔다
        parens: list[str] = []
        flat = re.sub(r"\((?!\d+\))([^()]*)\)", lambda m: parens.append(m.group(1)) or f"\x00{len(parens) - 1}\x00", body)
        for clause in _CLAUSE_SPLIT.split(flat):
            inside = [parens[int(i)] for i in re.findall(r"\x00(\d+)\x00", clause)]
            clause = re.sub(r"\s+", " ", re.sub(r"\x00\d+\x00|\(.*", "", clause)).strip(" .·-")
            # '중대한 이상반응은 보고되지 않았다'처럼 심한 부작용이 없다는 구절은 뺀다
            if _SEVERITY.search(clause) and 2 <= len(clause) <= _SERIOUS_QUOTE_MAX and not _DENIED.search(clause):
                # '쇽 증상'만으로는 무슨 증상인지 모르니 괄호 속 증상 두 개를 붙인다 ('쇽 증상(호흡곤란, 온몸이 붉어짐 등)')
                items = [re.sub(r"\s*등$", "", x.strip()) for x in inside[0].split(",") if x.strip()][:2] if inside else []
                return clause + (f"({', '.join(items)} 등)" if items else "")
    return None


def ensure_serious_side_effect(reply: str, context: str) -> str:
    """심한 부작용 구절의 핵심 낱말(마지막 낱말, '증상'이면 심각도 말)이 답에 없으면 원문 한 줄을 붙인다."""
    quote = serious_side_effect_quote(context)
    if not quote:
        return reply
    last = re.sub(r"\(.*", "", quote).split()[-1]
    key = _SEVERITY.search(quote).group(0) if last in ("증상", "반응") else last
    if key in ("쇼크", "쇽"):
        covered = re.search(r"쇼크|쇽|아나필락시스", reply)
    else:
        covered = key in reply
    if covered:
        return reply
    particle = "이" if _has_batchim(quote.rstrip(")")[-1]) else "가"
    note = f"설명서에는 '{quote}'{particle} 적혀 있어요. 이런 증상이 생기면 바로 의사나 약사에게 알리세요."
    return f"{note}\n\n{reply}" if reply else note


# 질문한 항목이 찾은 자료에 아예 없을 때의 답 (AI를 부르지 않는다)
def topics_not_found_reply(topics: list[str], name: str | None = None) -> str:
    words = [{"주의사항": "주의할 내용", "효능": "효능", "사용법": "먹는 법", "보관법": "보관 방법"}.get(t, t) for t in topics]
    joined = "·".join(words)
    particle = "은" if _has_batchim(words[-1][-1]) else "는"
    subject = f"{name}의 {joined}" if name else joined
    return f"{subject}{particle} 찾은 자료에 없어요. 약 포장의 설명서를 보시거나 의사·약사에게 확인해 주세요."


# ---------- 약을 통째로 물은 답변: 항목별 정리 ----------
# '프라네어캡슐'처럼 약 이름만 물으면 효능·용법·먹으면 안 되는 사람·부작용 등을 한 줄씩 보여 준다.
# 4B는 칸만 채우고(JSON), 규칙이 칸마다 근거에 있는지 확인한 뒤 줄을 만든다 (글로 쓰게 하면 두 문장으로 끝남 — 실측).
OVERVIEW_LABELS = {
    "efficacy": "효능",
    "usage": "용법",
    "avoid": "먹으면 안 되는 사람",
    "caution": "조심할 사람",
    "common_side_effects": "흔한 부작용",
    "serious_side_effects": "드물지만 심한 부작용",
    "key_points": "꼭 알아 둘 것",
    "interactions": "같이 먹을 때 주의",
    "special": "임부·어린이·고령자",
}
# 줄 묶음 (묶음 사이는 빈 줄)
_OVERVIEW_GROUPS = (
    ("efficacy", "usage"),
    ("avoid", "caution"),
    ("common_side_effects", "serious_side_effects"),
    ("key_points", "interactions", "special"),
)
OVERVIEW_LINE = re.compile(r"^(" + "|".join(OVERVIEW_LABELS.values()) + r"): (.+)$", re.MULTILINE)
# 심한 부작용 뒤 안내. 전문의약품도 같은 말 (쇼크 옆에 '임의로 끊지 말고'는 어색하고, 알리라는 뜻은 같음)
SERIOUS_NOTE = "이런 증상이 나타나면 바로 의사나 약사에게 알리세요."
USAGE_NOTE = "실제 복용량은 처방이나 의사·약사 안내를 따르세요."
OVERVIEW_MIN_LINES = 2

_PHRASE_WORD = re.compile(r"[가-힣A-Za-z0-9]{2,}")
_WORD_ENDING = re.compile(r"(?:에게는|에게|에서|으로|이나|하는|되는|있는|이|가|은|는|을|를|에|의|과|와|로|나|도|한|된|인)$")
_GENERIC_WORDS = {"사람", "환자", "경우", "있어요", "있는", "있다", "있으니", "같은", "때문", "이약", "약을", "약이"}
_PHRASE_GROUNDED = 0.4


def _plain(text: str) -> str:
    return _NO_SPACE.sub("", text)


def _grounded_term(term: str, plain_context: str) -> bool:
    """짧은 낱말(증상·효능 이름)은 근거에 글자 그대로 있어야 한다 (띄어쓰기는 무시)."""
    return len(term) >= 2 and _plain(term) in plain_context


def _grounded_phrase(phrase: str, plain_context: str) -> bool:
    """AI가 쉽게 바꿔 쓴 문장은 낱말의 40% 이상이 근거에 있어야 한다 (지어낸 내용은 거의 겹치지 않음)."""
    words = [_WORD_ENDING.sub("", w) for w in _PHRASE_WORD.findall(phrase)]
    words = [w for w in words if len(w) >= 2 and w not in _GENERIC_WORDS]
    if not words:
        return False
    return sum(w in plain_context for w in words) >= max(1, round(len(words) * _PHRASE_GROUNDED + 0.49))


# 설명서의 '~다' 끝맺음을 해요체로 ('확립되어 있지 않다' → '확립되어 있지 않아요')
_PLAIN_ENDINGS = (
    (re.compile(r"않다$"), "않아요"),
    (re.compile(r"있다$"), "있어요"),
    (re.compile(r"없다$"), "없어요"),
    (re.compile(r"된다$"), "돼요"),
    (re.compile(r"한다$"), "해요"),
    (re.compile(r"([가-힣])이다$"), r"\1이에요"),
)
# 문장 끝 괄호 덧말 ('(사용경험이 많지 않다.)')
_TAIL_NOTE = re.compile(r"\s*\([^()]*\)\s*$")


def _to_haeyo(text: str) -> str:
    text = _TAIL_NOTE.sub("", text.strip()).rstrip(" .")
    for pattern, repl in _PLAIN_ENDINGS:
        text = pattern.sub(repl, text)
    return soften_endings(text + ".")


def _safe_sentence(text: str, context: str, prescription: bool) -> str | None:
    """사용자에게 보여도 되는 문장으로 바꾼다. 의사용·단정·복용량 권유·근거 없는 숫자, 끝맺지 못한 조각이면 None.

    실측: 칸 길이에 걸려 '…스테로이드제를.'처럼 잘리거나 'CYP3A4를 저해하는 약물.' 같은 조각을 그대로 옮김.
    """
    text = to_patient_voice(_to_haeyo(text))
    if text is None or not text.endswith("요."):
        return None
    if has_overconfident_claim(text) or is_dose_advice(text) or ungrounded_numbers(text, context):
        return None
    return no_self_stop(text) if prescription else text


# 잘린 칸을 이어 붙일 때 멈추는 곳: 줄바꿈·쉼표·마침표(숫자 사이 제외)·말줄임표·세미콜론
_CUT_STOP = re.compile(r"\n|,|;|…|\.(?!\d)")
# 용법은 쉼표에서 멈추면 '…투여하며'처럼 문장 중간에서 끝나서 문장 끝까지 잇는다
_SENTENCE_STOP = re.compile(r"\n|…|\.(?!\d)")


def _complete_cut(
    item: str, context: str, max_len: int, limit: int, stop_at: re.Pattern[str] = _CUT_STOP
) -> tuple[str, bool]:
    """칸 길이(max_len)를 다 채운 칸은 설명서에서 같은 글을 찾아 끊긴 곳부터 쉼표·마침표·줄바꿈까지 이어 붙인다.

    JSON 스키마의 maxLength는 글자 수가 차면 낱말 중간에서도 끊는다 (실측: 자렐토 '…전신 색전증의 위', 원문 '…위험 감소').
    원문에서 못 찾거나 이어 붙인 글이 limit보다 길면 그대로 둔다 (뒤의 잘린 칸 규칙이 뺀다).
    AI가 띄어쓰기를 지우기도 해서('등의임' ← '등의 임상적') 띄어쓰기는 무시하고 찾는다.
    돌려주는 값: (글, 아직 잘린 채인지). 문장 끝(마침표)까지 이었으면 마침표도 붙인다.
    """
    if len(item) < max_len - 1:
        return item, False
    chars = [c for c in item if not c.isspace()]
    m = re.search(r"\s*".join(map(re.escape, chars)), context) if chars else None
    if not m:
        return item, True
    stop = stop_at.search(context, m.end())
    end = stop.start() if stop else len(context)
    full = re.sub(r"\s+", " ", context[m.start() : end]).strip()
    if stop and stop.group(0) == "." and full:
        full += "."
    return (full, False) if len(full) <= limit else (item, True)


def _overview_items(fields: dict, key: str, limit: int) -> list[str]:
    value = fields.get(key)
    items = value if isinstance(value, list) else [value] if isinstance(value, str) else []
    out: list[str] = []
    for item in items:
        item = str(item).strip(" ,.·-*")
        if item and item not in out:
            out.append(item)
    return out[:limit]


# 증상이 아닌 제목 낱말 ('3. 이상반응')
_NOT_SYMPTOM = {"이상반응", "부작용", "이상사례", "기타"}
# 부작용 칸에 들어온 설명서 구성 말 (실측: 자렐토 '국외 시판후 조사 다음 이상') — 증상이 아니다
# 사람을 가리키는 말도 증상이 아니다 (실측: 렉사프로 흔한 부작용에 '소아')
_LABEL_WORDS = re.compile(
    r"시판\s*후|조사|임상|다음|아래|빈도|환자|보고|평가|결과|대상|투여|이상반응"
    r"|^(?:소아|성인|어린이|고령자|노인|임부|수유부|영아|신생아|청소년)$"
)
# 설명서의 '투여하지 말 것' / '신중히 투여할 것' 부분 (다음 '2. ' 같은 큰 번호 앞까지)
_AVOID_PART = re.compile(r"(?:투여|복용|사용)하지\s*말\s*것(.*?)(?=\n\d{1,2}\.\s|\Z)", re.DOTALL)
_CAUTION_PART = re.compile(r"(?:신중히\s*투여|상의할\s*것)(.*?)(?=\n\d{1,2}\.\s|\Z)", re.DOTALL)
# 사람 칸 다듬기: 괄호 속 영어, '~하고 있으므로,' 같은 앞 이유, 끝의 '환자'
_ENGLISH_PAREN = re.compile(r"\s*\([A-Za-z0-9 ,.-]*\)")
_REASON_HEAD = re.compile(r"^.*?(?:므로|때문에)\s*,?\s*")
_PATIENT_TAIL = re.compile(r"\s*환자(?:에게는|에게|에는|는)?$")


# 꾸밈말 끝 ('있는', '받은', '투여 중인', '관련된', '심한')
_ADNOMINAL_END = re.compile(r"(?:는|은|중인|된|한|던)$")


def _person(item: str) -> str:
    """'이 약은 유당을 함유하고 있으므로, 갈락토오스 불내성 환자' → '갈락토오스 불내성이 있는 사람'."""
    item = _REASON_HEAD.sub("", _ENGLISH_PAREN.sub("", item)).strip(" ,.")
    # '출혈 환자(예, 두개내 출혈)'처럼 '환자' 뒤에 괄호가 붙으면 괄호를 떼고 바꾼 뒤 다시 붙인다 (실측: 자렐토)
    tail = re.search(r"\s*\([^()]*\)$", item)
    if tail and _PATIENT_TAIL.search(item[: tail.start()]):
        return _person(item[: tail.start()]) + tail.group(0)
    if _PATIENT_TAIL.search(item):
        item = _PATIENT_TAIL.sub("", item)
        # '과민반응이 있는 환자'처럼 꾸밈말로 끝나면 '사람'만 붙인다 (실측: '과민반응이 있는이 있는 사람')
        if _ADNOMINAL_END.search(item):
            return f"{item} 사람"
        last = item[-1:] if item else ""
        josa = "이" if "가" <= last <= "힣" and _has_batchim(last) else "가"
        item = f"{item}{josa} 있는 사람"
    return item


# 구분 제목이 없는 설명서(e약은요)는 문장으로 가른다: '복용하지 마세요' 문장 / '상의하세요·신중히' 문장
_AVOID_SENTENCE = re.compile(r"(?:복용|투여|사용)하지\s*(?:말|마)")
_CAUTION_SENTENCE = re.compile(r"상의|신중|알리|주의")
# 사람 칸 끝이 이러면 문장이 잘렸거나 사람이 아닌 말 (실측: '…해열진통제를 복용할', '위장출혈을 일으킬 수 있음')
# '…질환, 이러한'처럼 꾸밈말에서 잘린 것('한·된')도 뺀다 (실측)
_NOT_PERSON_END = re.compile(r"(?:할|하는|하고|하여|해서|을|를|에|의|및|또는|음|함|다|요|한|된)$")
# 칸 길이를 다 채워 잘린 칸이 조각 하나뿐이면, 사람을 가리키는 말로 끝날 때만 쓴다 ('…출혈경향이 있는 사람', '고령자', '임부')
_PERSON_WORD_END = re.compile(r"(?:사람|자|부|아|인|여성|남성|어린이)$")
# 사람 칸 최대 글자 수 (services/chat.py의 _OVERVIEW_SCHEMA와 같음)
PERSON_MAX = 40
# 잘린 사람 칸을 원문에서 이어 붙일 때 최대 글자 수 (더 길면 읽기 어려워 이어 붙이지 않는다)
PERSON_LIMIT = 50


def _open_paren_cut(text: str) -> tuple[str, bool]:
    """닫히지 않은 괄호가 있으면 그 앞에서 자른다 ('…출혈경향 환자 (출혈의 위' → '…출혈경향 환자'). (자른 글, 잘랐는지)"""
    i = text.rfind("(")
    if i != -1 and ")" not in text[i:]:
        return text[:i].rstrip(" ,"), True
    return text, False


def _person_pieces(item: str, cut: bool | None = None) -> list[str]:
    """사람 칸 하나를 사람 하나씩으로 나눈다.

    실측: '감정불안, 고령자, …, 위장관궤양 질환, 이러한'처럼 설명서 목록을 한 칸에 넣고 칸 길이에서 잘림.
    칸 길이를 다 채웠으면 마지막 조각은 잘렸다고 보고 뺀다 (닫히지 않은 괄호에서 잘랐으면 그 앞은 온전하다).
    """
    if cut is None:
        cut = len(item) >= PERSON_MAX - 1
    text, paren_cut = _open_paren_cut(item)
    if paren_cut:
        cut = False
    # 괄호 밖 쉼표에서만 나눈다 ('출혈 환자(예, 두개내 출혈, 위장관 출혈)'는 한 사람)
    pieces = [p.strip(" ,.") for p in re.split(r",(?![^()]*\))", text)]
    pieces = [p for p in pieces if p]
    if cut and len(pieces) > 1:
        pieces = pieces[:-1]
    elif cut and pieces and not _PERSON_WORD_END.search(_person(pieces[0])):
        pieces = []
    return pieces


def _part(pattern: re.Pattern[str], context: str, key: str) -> str:
    """설명서의 해당 부분. 구분 제목이 없으면 해당하는 문장들, 그것도 없으면 빈 글 (아무 문장으로나 확인하지 않도록)."""
    parts = [m.group(1) for m in pattern.finditer(context)]
    if parts:
        return " ".join(parts)
    sentence_pattern = _AVOID_SENTENCE if key == "avoid" else _CAUTION_SENTENCE
    sentences = [x for x in _SENTENCE_GAP.split(context)[::2] if sentence_pattern.search(x)]
    if key == "caution":
        # '복용하지 마세요' 문장은 조심할 사람이 아니라 먹으면 안 되는 사람
        sentences = [x for x in sentences if not _AVOID_SENTENCE.search(x)]
    return " ".join(sentences)


def _ungrounded_amounts(text: str, context: str) -> list[str]:
    """'2정', '3회'처럼 숫자+단위가 근거에 같은 단위로 없는 것. 숫자만 따로 보면 다른 곳의 숫자('2)', 'CYP3A4')로 통과된다."""
    plain = re.sub(r"\s+", "", context)
    return [m.group(0) for m in _DOSE_AMOUNT.finditer(text) if re.sub(r"\s+", "", m.group(0)) not in plain]


# 용법 칸 최대 글자 수 (services/chat.py의 _OVERVIEW_SCHEMA와 같음)
USAGE_MAX = 70
# 잘린 용법을 원문에서 이어 붙일 때 최대 글자 수
USAGE_LIMIT = 120
# 끝맺지 못한 괄호 덧말 ('(개인별로 차이가 있으나)')
_DANGLING_PAREN = re.compile(r"\s*\([^()]*(?:나|고|며|서|면|지만|는데)\)\s*$")


def _trim_cut_usage(text: str) -> str:
    """칸 길이에서 잘린 용법은 마지막 복용량(과 바로 뒤 닫힌 괄호)까지만 남긴다.

    실측: '…1일 3~4회(4-6시간 마다) 필요 시 물 없이 혀 위에 놓고 직접'. 복용량이 없으면 빈 글 (줄을 뺀다).
    """
    text, _ = _open_paren_cut(text)
    last = None
    for last in _DOSE_AMOUNT.finditer(text):
        pass
    if last is None:
        return ""
    end = last.end()
    paren = re.match(r"\s*\([^()]*\)", text[end:])
    if paren:
        end += paren.end()
    return text[:end]


def _usage(text: str, cut: bool | None = None) -> str:
    """용법은 첫 문장에서 의사용 말을 뺀 앞부분만 ('성인 : …로서 1회 112.5 mg을 1일 2회 … 경구투여한다. 증상에 따라 …')."""
    first, *rest = re.split(r"\.(?!\d)\s*", text, maxsplit=1)
    # 첫 문장이 끝나지 않은 채 칸 길이를 다 채웠을 때만 잘렸다고 본다 (첫 문장이 끝났으면 뒤쪽이 잘려도 상관없다)
    if cut is None:
        cut = len(text) >= USAGE_MAX - 1
    text = _trim_cut_usage(first) if not rest and cut else first
    text = _DANGLING_PAREN.sub("", text)
    text = re.sub(r"\S+로서\s*", "", text)
    text = re.sub(r"\s*:\s*", " ", text)
    verb = re.search(r"\s*(?:경구)?(?:투여|복용)(?:한다|합니다|해요|하세요|하십시오)?$", text)
    if verb:
        text = text[: verb.start()]
        # '식후 경구투여한다' → '식후'는 되지만, '혀 위에 놓고 직접 복용'에서 '복용'을 빼면 '…직접'으로 끝나 잘린 것처럼 보인다 (실측)
        # '식사와 함께 투여한다' → '…함께'로 끝나도 마찬가지 (실측: 자렐토)
        if re.search(r"(?:고|서|어|여|접|로|게|이|께|히)$", text.rstrip(" ,(")):
            text = text.rstrip(" ,(") + " 복용"
    return text.strip(" ,(")


# 상호작용을 AI가 문장으로 쓰지 못하면 설명서 괄호 속 약 이름으로 만든다 ('저해하는 약물(이트라코나졸, 에리트로마이신 등)')
_DRUG_LIST = re.compile(r"\(([가-힣A-Za-z]+(?:,\s*[가-힣A-Za-z]+)+)(?:\s*등)?\)")
_INTERACTION_PART = re.compile(r"상호작용:?(.*?)(?=\n- |\Z)", re.DOTALL)


def _interaction_fallback(context: str) -> str | None:
    m = _INTERACTION_PART.search(context)
    names = _DRUG_LIST.findall(m.group(1)) if m else []
    if not names:
        return None
    # '(예, 케토코나졸, …)'의 '예'는 약 이름이 아니다 (실측: '설명서에 예, 케토코나졸 …')
    names = [n.strip() for n in names[0].split(",") if n.strip() not in ("예", "등")]
    if len(names) < 2:
        return None
    drugs = ", ".join(names[:4])
    return f"설명서에 {drugs} 등과 함께 쓸 때 주의하라고 적혀 있어요. 다른 약을 먹고 있다면 의사나 약사에게 알리세요."


# 낱말 칸의 최대 글자 수 (services/chat.py의 _OVERVIEW_SCHEMA와 같음). 이 길이를 채운 칸은 잘렸을 수 있다
TERM_MAX = {"efficacy": 30, "common_side_effects": 15, "serious_side_effects": 20}
# 설명서의 분류 제목 ('혈액계 : ', '간장 : ')
_CATEGORY_HEAD = re.compile(r"^[가-힣A-Za-z]+\s*:\s*")
# 조사로 끝난 조각 ('온몸이') — 낱말이 아니라 문장이 잘린 것
# 이어지는 말로 끝난 조각도 문장이 잘린 것 (실측: '조직 또는 기관으로부터의 치명적이거나')
_PIECE_PARTICLE = re.compile(r"(?:이|가|을|를|의|에|은|는|과|와|및|또는|거나|이나|으로|부터|에서|하고|하며|하여|되어|되고|이며)$")
# 심한 부작용으로만 보여 줄 말 (흔한 부작용에 넣지 않는다)
# (실측: 타이레놀 흔한 부작용에 '천식발작'이 나옴)
_SERIOUS_WORDS = re.compile(
    r"쇼크|쇽|아나필락시스|혈소판|과립구|백혈구|폐렴|황달|간기능|간장애|간\s*손상|횡문근|스티븐스|독성표피"
    r"|천식|호흡곤란|혈관부기|혈관부종|청색증|용혈|천공|위장출혈|저혈압|의식|경련|실신"
)
# 쇼크·과민 반응 뒤 괄호 속 증상 ('쇽 증상(호흡곤란, 온몸이 붉어짐, 혈관부기, 두드러기 등)')은 그 반응의 증상이지 흔한 부작용이 아니다
# (실측: AI가 '붉어짐', '혈관부기'를 따로 떼어 흔한 부작용에 넣음). 띄어쓰기를 지운 근거에서 찾는다
_SERIOUS_PAREN = re.compile(r"(?:쇼크|쇽|아나필락시스|과민증상|과민반응)[가-힣]{0,4}\(([^()]*)\)")


# 낱말 칸을 이어 붙일 때 최대 글자 수 (효능은 '…수술을 받은 성인 환자의 정맥혈전색전증 예방'처럼 길 수 있다)
TERM_LIMIT = {"efficacy": 60, "common_side_effects": 25, "serious_side_effects": 25}


def _terms(fields: dict, key: str, plain_context: str, context: str = "") -> list[str]:
    """낱말 칸을 낱말 하나씩으로 다듬는다.

    실측: '쇽 증상(호흡곤란, 온몸이', '혈액계 : 백혈구감소', 'ALT의 상'처럼 설명서 글을 칸 길이까지 잘라 넣음.
    """
    out: list[str] = []
    # 괄호 덧말을 뺀 조각('…수술을 받은 성인 환자의 … 예방')은 원문에서 괄호를 빼야 이어진다
    unparen_context = re.sub(r"\([^()]*\)", "", plain_context)
    for item in _overview_items(fields, key, 6):
        # 칸 길이를 다 채웠으면 끝이 잘렸다고 본다 (원문에서 이어 붙였으면 온전하다)
        item, cut = _complete_cut(item, context, TERM_MAX[key], TERM_LIMIT[key])
        # 괄호 덧말을 먼저 뺀다: '쇽 증상(호흡곤란, 온몸이 붉어짐, 혈관부기)'의 괄호 속은 쇽의 증상이지 따로 된 부작용이 아니다
        # (실측: 쉼표로 먼저 나눠 '붉어짐, 혈관부기'·'느린 맥, 식은땀'이 흔한 부작용으로 나옴). 닫히지 않은 괄호는 그 앞에서 자른다
        text = re.sub(r"\([^()]*\)", "", item)
        if "(" in text:
            text, cut = text[: text.index("(")], False
        pieces = [p.strip() for p in re.split(r"[,ㆍ·]", text)]
        if cut and len(pieces) > 1:
            pieces = pieces[:-1]
        for piece in pieces:
            piece = re.sub(r"\s*등$", "", _CATEGORY_HEAD.sub("", piece).replace(")", "")).strip()
            if (
                2 <= len(piece) <= TERM_LIMIT[key]
                # 'AST'·'ALT' 같은 검사 이름만 있는 조각은 증상이 아니다
                and not re.fullmatch(r"[A-Za-z0-9 ]+", piece)
                and not (key != "efficacy" and _LABEL_WORDS.search(piece))
                and piece not in out
                and piece not in _NOT_SYMPTOM
                and not _PIECE_PARTICLE.search(piece)
                and (_grounded_term(piece, plain_context) or _grounded_term(piece, unparen_context))
            ):
                out.append(piece)
    return out


def _overview_line(key: str, fields: dict, context: str, plain_context: str, prescription: bool) -> str | None:
    if key in ("efficacy", "common_side_effects", "serious_side_effects"):
        terms = _terms(fields, key, plain_context, context)
        if key == "common_side_effects":
            # 심한 부작용 칸에 있거나 심한 증상이면 흔한 부작용에서 뺀다 (실측: 쇼크가 두 칸에 모두 들어감)
            serious = set(_terms(fields, "serious_side_effects", plain_context, context))
            serious_parens = " ".join(_SERIOUS_PAREN.findall(plain_context))
            terms = [
                t for t in terms
                if t not in serious and not _SERIOUS_WORDS.search(t) and _plain(t) not in serious_parens
            ]
        if not terms:
            return None
        if key == "efficacy":
            return f"{', '.join(terms[:4])}에 쓰는 약이에요."
        if key == "common_side_effects":
            return f"{', '.join(terms[:6])} 등"
        return f"{', '.join(terms[:4])} 등. {SERIOUS_NOTE}"
    if key == "usage":
        raw = next(iter(_overview_items(fields, key, 1)), "")
        usage = _usage(*_complete_cut(raw, context, USAGE_MAX, USAGE_LIMIT, _SENTENCE_STOP))
        if not usage or not re.search(r"\d", usage) or ungrounded_numbers(usage, context):
            return None
        # 설명서를 옮긴다고 말하므로 복용량은 설명서와 같아야 한다
        # (테스트: 설명서는 '1회 112.5 mg을 1일 2회'인데 AI가 쓴 '1회 2정, 1일 3회'가 숫자 검사를 통과해 그대로 나감)
        if _ungrounded_amounts(usage, context):
            return None
        if not _grounded_phrase(usage, plain_context):
            return None
        return f'설명서에는 "{usage}"라고 적혀 있어요. {USAGE_NOTE}'
    if key in ("avoid", "caution"):
        # 먹으면 안 되는 사람은 '투여하지 말 것' 부분에, 조심할 사람은 '신중히 투여' 부분에 있어야 한다
        # (실측: '신중히 투여' 쪽의 황색5호를 두 칸 모두에 넣음)
        part = _plain(_part(_AVOID_PART if key == "avoid" else _CAUTION_PART, context, key))
        if not part:
            return None
        people: list[str] = []
        items = [_complete_cut(item, context, PERSON_MAX, PERSON_LIMIT) for item in _overview_items(fields, key, 3)]
        for person in (_person(piece) for item, cut in items for piece in _person_pieces(item, cut)):
            if (
                len(person) >= 2
                and not _NOT_PERSON_END.search(person)
                and person not in people
                and _grounded_phrase(person, part)
                and not ungrounded_numbers(person, context)
                and to_patient_voice(person) is not None
            ):
                people.append(person)
        return ", ".join(people[:6]) if people else None
    limit = {"key_points": 2, "interactions": 2, "special": 3}[key]
    sentences = []
    for item in _overview_items(fields, key, limit):
        if not _grounded_phrase(item, plain_context):
            continue
        safe = _safe_sentence(item, context, prescription)
        if safe and safe not in sentences:
            sentences.append(safe)
    if not sentences and key == "interactions":
        return _interaction_fallback(context)
    return " ".join(sentences) if sentences else None


def compose_overview(
    fields: dict | None,
    context: str,
    prescription: bool = False,
    title: str | None = None,
    consult: bool = True,
) -> str | None:
    """AI가 채운 칸으로 '효능: …' 줄을 만든다. 근거로 확인된 줄이 2개 미만이면 None (글로 답하는 방식으로 돌아간다)."""
    if not fields:
        return None
    plain_context = _plain(context)
    groups: list[str] = []
    count = 0
    for group in _OVERVIEW_GROUPS:
        lines = []
        for key in group:
            line = _overview_line(key, fields, context, plain_context, prescription)
            if line:
                lines.append(f"{OVERVIEW_LABELS[key]}: {line}")
        count += len(lines)
        if lines:
            groups.append("\n".join(lines))
    if count < OVERVIEW_MIN_LINES:
        return None
    parts = ([title] if title else []) + groups + ([SUMMARY_CONSULT] if consult else [])
    return PARAGRAPH_GAP.join(parts)


def is_overview_reply(reply: str) -> bool:
    return len(OVERVIEW_LINE.findall(reply)) >= OVERVIEW_MIN_LINES


# 항목별 정리 답변의 요약: 줄마다 핵심만 한 문장으로, 문단을 나눠 2~8문단
_SUMMARY_FROM_LINE = {
    "효능": lambda v: v,
    "흔한 부작용": lambda v: f"흔한 부작용은 {_first_items(v, 3)} 등이에요.",
    "드물지만 심한 부작용": lambda v: f"드물게 {_first_items(v, 2)} 같은 심한 부작용이 있을 수 있어요.",
    "먹으면 안 되는 사람": lambda v: f"{_first_items(v, 1)}{_topic_josa(_first_items(v, 1))} 먹으면 안 돼요.",
    "꼭 알아 둘 것": lambda v: _first_sentence(v),
    "같이 먹을 때 주의": lambda v: _first_sentence(v),
}


def _first_items(value: str, n: int) -> str:
    value = re.split(r"\s등[.\s]|\s등$", value)[0]
    return ", ".join([x.strip() for x in value.split(",") if x.strip()][:n])


def _first_sentence(value: str) -> str:
    return _SENTENCE_GAP.split(value)[0].strip()


def _topic_josa(word: str) -> str:
    return "은" if word and "가" <= word[-1] <= "힣" and _has_batchim(word[-1]) else "는"


# 여러 약 답변에서 약마다 붙인 머리줄 ('[타이레놀]')
_DRUG_HEAD = re.compile(r"^\[(.+?)\]$", re.MULTILINE)
SUMMARY_MULTI_LINES = 3


def _summary_sentences(block: str) -> list[str]:
    lines = dict(OVERVIEW_LINE.findall(block))
    return [s for label, make in _SUMMARY_FROM_LINE.items() if lines.get(label) and (s := make(lines[label]))]


def summarize_overview(reply: str) -> str | None:
    """항목별 정리 답변을 줄마다 한 문장으로 줄인다 (효능·흔한 부작용·심한 부작용·먹으면 안 되는 사람·꼭 알 것·상호작용).

    문단마다 한 문장, 2~8문단. 여러 약 답변이면 약마다 한 문단(핵심 3문장).
    """
    pieces = _DRUG_HEAD.split(reply)
    if len(pieces) > 1:
        out = []
        for name, block in zip(pieces[1::2], pieces[2::2]):
            sentences = _summary_sentences(block)[:SUMMARY_MULTI_LINES]
            if sentences:
                out.append(f"[{name}]\n" + " ".join(sentences))
    else:
        out = _summary_sentences(reply)[:7]
    if not out:
        return None
    return PARAGRAPH_GAP.join([*out, SUMMARY_CONSULT])


# ---------- 병용 경고는 규칙이 직접 전한다 ----------
# 실측: 근거에 '병용금기: 와파린 + 아스피린 — 출혈 위험'이 있는데 답이 "확인된 경고가 없어요"로 나옴 (temperature 0.2라 가끔).
# 판정은 규칙이 하므로, AI가 경고를 빠뜨리거나 '경고 없음'이라고 하면 규칙이 만든 경고 문장을 앞에 넣는다
_NO_WARNING = re.compile(r"경고가\s*없|확인된\s*경고(?:가|는)\s*없|함께\s*(?:먹어도|드셔도)\s*(?:돼|괜찮)")


def interaction_warning(names: tuple[str, ...], description: str, kind: str) -> str:
    """'와파린과 아스피린은 함께 먹으면 안 되는 조합(병용금기)으로 등록돼 있어요. 출혈 위험이 …'"""
    *front, last = names
    joined = ", ".join(front)
    if joined:
        tail = joined[-1]
        josa = "과" if "가" <= tail <= "힣" and _has_batchim(tail) else "와"
        subject = f"{joined}{josa} {last}"
    else:
        subject = last
    what = "함께 먹으면 안 되는 조합(병용금기)" if kind == "병용금기" else "같은 효능군이라 함께 먹으면 과량이 될 수 있는 조합(효능군 중복)"
    return f"{subject}{_topic_josa(subject)} {what}으로 등록돼 있어요. {soften_endings(description)}"


def ensure_warnings(reply: str, warnings: list[tuple[tuple[tuple[str, ...], ...], str]]) -> str:
    """규칙이 찾은 병용 경고가 답에 없으면 앞에 넣고, '경고가 없어요' 문장은 뺀다.

    warnings: ((약마다 이름 후보들), 경고 문장). 약마다 이름 후보 중 하나라도 답에 있으면 말한 것으로 본다.
    """
    if not warnings:
        return reply
    reply, _ = _drop_sentences(reply, lambda x: bool(_NO_WARNING.search(x)))
    missing = [sentence for names, sentence in warnings if not all(any(n in reply for n in alts) for alts in names)]
    if not missing:
        return reply
    return PARAGRAPH_GAP.join([" ".join(missing), reply]) if reply.strip() else " ".join(missing)


# ---------- 설명서의 '상의'를 '금지'로 바꿔 말한 문장 되돌리기 ----------
# 실측(타이레놀정): 설명서는 '…와파린, 플루클록사실린을 복용하는 환자는 의사 또는 약사와 상의하십시오'인데
# AI가 '와파린, 플루클록사실린도 함께 복용하면 안 돼요'라고 금지로 말함. 같은 성분이라도 제품마다 다르다
# (타이레놀산 설명서는 '바르비탈계 약물, 삼환계 항우울제, 알코올과 함께 복용하지 마십시오').
_REPLY_BAN = re.compile(r"(?:함께|같이)\s*(?:복용|먹|드시|드|사용)\S*\s*안\s*(?:돼|되)\S*|(?:함께|같이)\s*(?:복용하|먹|드시)지\s*마\S*")
_LABEL_BAN = re.compile(r"(?:복용|투여|사용|병용)하지\s*(?:마|말)|먹지\s*마|병용\s*금기|금기")
_LABEL_CONSULT = re.compile(r"상의|상담|주의|신중|알리|모니터")
_LABEL_SENTENCE_END = re.compile(r"(?<=[.!?])\s*|\n+")
_ITEM_SPLIT = re.compile(r",|\s및\s|(?<=[가-힣])(?:과|와|이랑|랑)\s")
_ITEM_JOSA = re.compile(r"(?:이랑|랑|과|와|도|을|를|이|가|은|는|의)$")


def _ban_items(sentence: str) -> list[str]:
    """'X은 A, B, C와 함께 복용하면 안 돼요'의 A·B·C (앞의 'X은'은 그 약 자신이라 뺀다)."""
    m = _REPLY_BAN.search(sentence)
    if not m:
        return []
    head = sentence[: m.start()].strip()
    head = re.sub(r"^\S+(?:은|는)\s+", "", head)  # 'X은 ' — 주어(그 약)
    items = []
    for part in _ITEM_SPLIT.split(head):
        item = _ITEM_JOSA.sub("", part.strip()).strip()
        if len(item) >= 2:
            items.append(item)
    return items


def _label_says(item: str, sentences: list[str]) -> str | None:
    """설명서에서 그 약(성분)이 나온 문장이 금지('ban')인지 상의('consult')인지. 설명서에 없으면 None."""
    key = re.sub(r"\s", "", item)
    hits = [s for s in sentences if key in re.sub(r"\s", "", s)]
    if not hits:
        return None
    if any(_LABEL_BAN.search(s) for s in hits):
        return "ban"
    return "consult" if any(_LABEL_CONSULT.search(s) for s in hits) else None


def _join_items(items: list[str], josa_pair: tuple[str, str]) -> str:
    joined = ", ".join(items)
    last = joined.rstrip()[-1]
    with_batchim, without = josa_pair
    return joined + (with_batchim if "가" <= last <= "힣" and _has_batchim(last) else without)


def soften_ungrounded_bans(reply: str, context: str) -> str:
    """설명서가 '상의하라'고만 한 약을 '함께 먹으면 안 된다'고 말한 문장을 설명서대로 '상의' 문장으로 바꾼다.

    설명서에 금지('복용하지 마십시오')로 적힌 약은 그대로 금지로 두고, 설명서에서 못 찾은 약이 섞이면 건드리지 않는다.
    """
    sentences = [s for s in _LABEL_SENTENCE_END.split(context) if s.strip()]
    parts = _SENTENCE_GAP.split(reply)
    out: list[str] = []
    pending: list[str] = []  # 이어진 문장들의 '상의' 약은 한 문장으로 모은다

    def flush(gap: str) -> None:
        if pending:
            out.append(f"{_join_items(pending, ('을', '를'))} 복용 중이라면 이 약을 먹기 전에 의사나 약사와 상의해야 해요." + gap)
            pending.clear()

    for i in range(0, len(parts), 2):
        sentence, gap = parts[i], parts[i + 1] if i + 1 < len(parts) else ""
        items = _ban_items(sentence)
        says = {item: _label_says(item, sentences) for item in items}
        consult = [x for x, v in says.items() if v == "consult"]
        if items and consult and None not in says.values():
            ban = [x for x, v in says.items() if v == "ban"]
            if ban:
                flush(" ")
                out.append(f"{_join_items(ban, ('과', '와'))} 함께 복용하면 안 돼요. ")
            pending.extend(x for x in consult if x not in pending)
            if "\n" in gap:
                flush(gap)
            continue
        flush(" " if "\n" not in gap else gap)
        out.append(sentence + gap)
    flush("")
    return "".join(out).strip()


# ---------- 질문한 음식이 자료에 없을 때 ----------
# 약이 아닌 음식 낱말 (식약처 약 이름 검색에서도 뺀다)
FOOD_WORDS = frozenset({"자몽", "우유", "커피", "콜라", "주스", "녹차", "맥주", "소주", "술", "음식"})
_ALCOHOL_FOODS = frozenset({"술", "맥주", "소주"})
_CAFFEINE_FOODS = frozenset({"커피", "콜라", "녹차"})
_ALCOHOL_IN_LABEL = re.compile(r"알코올|알콜|음주|(?<![가-힣])술(?=[을이은과와에도\s·,)]|$)")


def _food_in(word: str, text: str) -> bool:
    return bool(re.search(rf"{word}(?=[을를이가은는과와랑도의에\s·,.)]|이랑|$)", text))


def missing_foods(question: str, context: str) -> list[str]:
    """질문에 나온 음식 중 찾은 자료에 없는 것 ('콜라').

    술 종류는 자료에 알코올·음주가, 커피·콜라·녹차는 카페인이 있으면 있는 것으로 본다.
    """
    out = []
    for word in sorted(FOOD_WORDS - {"음식"}):
        if not _food_in(word, question) or word in context:
            continue
        if word in _ALCOHOL_FOODS and _ALCOHOL_IN_LABEL.search(context):
            continue
        # 설명서는 커피·콜라·녹차 대신 '카페인'으로 적는 경우가 많다 ('카페인을 함유하는 음료')
        if word in _CAFFEINE_FOODS and "카페인" in context:
            continue
        out.append(word)
    return out


def label_mentions_alcohol(context: str) -> bool:
    """찾은 자료에 술(알코올·음주) 주의가 있는지."""
    return bool(_ALCOHOL_IN_LABEL.search(context))


# AI가 음식을 말해도 남겨 두는 문장: '자료에 없다'는 말, 약사에게 확인하라는 말
_FOOD_NO_INFO = re.compile(r"(?:내용|정보|이야기|언급)[이은가는]?\s*(?:없|나와\s*있지|적혀\s*있지)|(?:나와|적혀)\s*있지\s*않")
_FOOD_ASK = re.compile(r"(?:약사|의사).*(?:확인|상의|상담|물어)")
_ALCOHOL_IN_REPLY = re.compile(r"알코올|알콜|음주|(?<![가-힣])술(?=[을이은과와에도\s·,(]|$)")


def _josa_wa(word: str) -> str:
    last = word[-1]
    return "과" if "가" <= last <= "힣" and _has_batchim(last) else "와"


def drop_missing_food_claims(reply: str, question: str, context: str) -> str:
    """자료에 없는 음식(콜라 등)을 말한 문장은 빼고, 맨 앞에 '자료에 그 음식 이야기가 없다'를 둔다.

    AI에게는 미리 '없어요 → 대신 설명서의 술 주의' 순서로 쓰라고 알리고(prompts.missing_food_rule), 이건 지키지 않았을 때의 안전망.
    실측: '콜라랑 졸피뎀이랑 같이 먹어도 돼?'에 설명서의 알코올 주의를 보고 '콜라랑 졸피뎀이랑 같이 먹으면 안 돼요'.
    """
    foods = missing_foods(question, context)
    if not foods:
        return reply

    def claims(sentence: str) -> bool:
        if not any(_food_in(f, sentence) for f in foods):
            return False
        return not (_FOOD_NO_INFO.search(sentence) or _FOOD_ASK.search(sentence))

    reply, _ = _drop_sentences(reply, claims)
    joined = "·".join(foods)
    sentences = _SENTENCE_GAP.split(reply)[::2]
    said_none = any(_FOOD_NO_INFO.search(x) and any(_food_in(f, x) for f in foods) for x in sentences)
    said_ask = any(_FOOD_ASK.search(x) and any(_food_in(f, x) for f in foods) for x in sentences)
    head = ""
    if not said_none:
        head = f"찾은 약 설명서에는 {joined}에 대한 내용이 없어요."
        if label_mentions_alcohol(context) and _ALCOHOL_IN_REPLY.search(reply) and not set(foods) & _ALCOHOL_FOODS:
            head += " 대신 설명서에는 술(알코올)에 대한 주의가 있어요."
    tail = "" if said_ask else f"{joined}{_josa_wa(joined)} 같이 먹어도 되는지는 약사에게 확인해 주세요."
    if head:
        # 앞 문장('커피랑 같이 먹어도 괜찮아요')이 빠져 남은 이음말('하지만 알코올은…')을 뗀다
        reply = _LEADING_JOIN.sub("", reply, count=1)
    # '괜찮다' 단정을 빼며 붙은 안내는 음식 안내(약사 확인)와 겹치므로 뺀다
    reply = reply.replace(SAFETY_NOTE, "").strip()
    return "\n\n".join(x for x in [head, reply, tail] if x)

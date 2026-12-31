"""응급 감지, 근거 없는 숫자·복용량 권유, 단정 문장, 지어낸 대화·도구 결과 옮겨 적기, 문장 빼기 공통."""

import re
from dataclasses import dataclass


EMERGENCY_PATTERNS: tuple[str, ...] = (
    r"숨\s*(이|을)?\s*(안|못)\s*쉬",
    r"의식\s*(이|을)?\s*(없|잃)",
    # '과다 복용하면 어떻게 돼?'처럼 정보를 묻는 말은 걸리지 않게 겪은 일만 (2026-12-22, 채팅 응급 사전 거르기)
    r"과다\s*복용\s*(했|해\s*버렸|해서|한\s*것\s*같)",
    r"(한꺼번에|한\s*번에|많이|통째로)\s*(다\s*)?(먹었|삼켰)",
    # 한 번에 많이 먹은 과다복용 — 분량어(한 통·여러 알·N알)가 꼭 있어야 한다 (팀원 dev-agent에서 가져옴).
    # '약을 다 먹었어요'(복약 완료)·'한 번에 몇 알까지 먹어도 돼요?'(용량 질문)와 구분된다
    r"(한\s?(통|병|갑|줌|움큼)|여러\s?알|수십\s?알).{0,12}(다\s?먹|먹었|삼켰|삼키|비웠|비우)",
    r"(\d+|열|스무|서른|마흔|쉰|많은)\s?알.{0,12}(한\s?번에|한꺼번에|한꺼번|다\s?먹|먹었|삼켰)",
    # '경련 부작용 있어?'는 걸리지 않게 겪고 있는 표현만
    r"경련\s*(을|이)?\s*(해|하고|하며|하는\s*중|일으켰|일으키고|났|나요|나고)",
    r"자살|자해|목숨.*끊|죽고\s*싶",
    # 뇌졸중 징후 (팀원 dev-agent에서 가져옴)
    r"말이 어눌|팔다리.*힘.*빠|입이 돌아가|안면.*(마비|처짐)",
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
    # 깨워도 안 깨는 의식 저하 (2026-12-28) — 사람들이 '의식이 없어' 대신 쓰는 말. 깨우거나 불렀다는 말이 있을 때만 건다.
    # '약 먹고 12시간째 안 일어나요'(지금 상황)와 '수면제 먹고 못 일어나면 어떡해?'(부작용 질문)는 글자로 못 갈라 AI 질문 정리가 맡는다
    r"(깨워도|흔들어도)\s*(안|못)\s*(일어나|일어|깨어나|깨)|(깨워도|흔들어도)\s*(일어나지|깨어나지|깨지)\s*(않|못)",
    r"(깨워도|흔들어도|불러도)\s*(반응|대답)\s*(이|도|을)?\s*(없|안\s*해|못\s*해)",
    r"깨워도\s*(계속\s*)?(축\s*)?(처져|늘어져)",
    # '코피가 한 시간째 안 멈추고'처럼 말이 끼는 경우 (코피만, 팀원 dev-agent에서 가져옴)
    r"코피.*(안\s*멈|계속)",
    # 멈추지 않는 출혈 (실측: '피가 안멈춰 어떻게?'가 약 검색으로 넘어가 '약 정보를 찾지 못했어요'로 끝남).
    # '피가 잘 안 멈춰?'(와파린 성질을 묻는 말)는 '잘'이 끼어 걸리지 않는다
    r"(피|출혈|코피)\s*(가|이)?\s*(계속\s*)?(안|못)\s*멈|(피|출혈|코피)\s*(가|이)?\s*(계속\s*)?멈추지\s*(않|안)"
    r"|지혈\s*(이)?\s*(안|못)\s*(돼|되|해)|피\s*(가|이)?\s*(계속|많이)\s*(나|흘러|흐르|쏟아)",
)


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


# 응급 전화번호는 자료에 없어도 허용한다 (2026-12-22 실측: AI가 쓴 '119에 연락하세요'가 근거 없는 숫자로 빠짐).
# 정해진 번호만 — '3자리면 허용'으로 하면 500mg 같은 복용량도 통과한다
_EMERGENCY_NUMBERS = frozenset({"119", "112", "109"})


def ungrounded_numbers(reply: str, context: str) -> tuple[str, ...]:
    """AI 답변의 숫자 중 근거(context)에 없는 것을 돌려준다.

    소형 모델은 근거에 없는 용량·횟수·나이를 지어내므로, 숫자는 근거에 있는 것만 허용한다.
    표기만 다른 같은 값("300.0"과 "300", "1,000"과 "1000")은 같은 숫자로 본다.
    """
    allowed = {_number_value(n) for n in _NUMBER.findall(context)} | _EMERGENCY_NUMBERS
    reply = _drop_grounded_dates(reply, context)
    return tuple(n for n in _NUMBER.findall(reply) if _number_value(n) not in allowed)


# 답의 날짜 표현 ('26년 6월 13일', '6월 13일'). 근거에 같은 날(YYYYMMDD)이 있으면 숫자 검사에서 뺀다
# (실측: 내 기록 근거는 '2026년 6월 13일 (20260613)'인데 사용자를 따라 '26년 6월 13일'로 쓰자 '26'이 근거 없는 숫자로 막힘).
# 날짜는 복용량·횟수가 아니고, 근거에 그 날이 있을 때만 빼므로 지어낸 날짜는 그대로 걸린다
_REPLY_DATE = re.compile(r"(?<!\d)(?:(\d{4}|\d{2})\s*년\s*)?(\d{1,2})\s*월\s*(\d{1,2})\s*일")


def _drop_grounded_dates(reply: str, context: str) -> str:
    days = set(re.findall(r"(?<!\d)(20\d{6})(?!\d)", context))
    if not days:
        return reply

    def check(match: re.Match[str]) -> str:
        year, month, day = match.group(1), int(match.group(2)), int(match.group(3))
        tail = f"{month:02d}{day:02d}"
        if year:
            full = int(year) + (2000 if len(year) == 2 else 0)
            hit = f"{full:04d}{tail}" in days
        else:
            hit = any(d.endswith(tail) for d in days)
        return " " if hit else match.group(0)

    return _REPLY_DATE.sub(check, reply)


# '…상담해서 확인하는 것이 안전해요'처럼 상담·확인하라는 조언 — 약이 안전하다는 단정이 아니다
# (실측 E4B: '출혈 위험을 증가시킬 수 있으므로, 반드시 의사 또는 약사와 상담하여 … 확인하시는 것이 안전합니다'가
#  통째로 빠져 출혈 경고가 사라짐)
# '같이 먹는 것이 안전해요'는 단정이라 그대로 걸리게, 상담·확인하라는 말 뒤에 올 때만 조언으로 본다
_SAFE_ADVICE = re.compile(
    r"(?:상담|상의|확인|문의|물어|여쭤)[^.!?\n]{0,20}(?:것이|게|편이)\s*(?:더\s*)?안전(?:합니다|해요|하다)"
)


def has_overconfident_claim(reply: str) -> bool:
    """AI 답변이 '괜찮다·안전하다'고 단정하는지 확인한다. 이때 서비스가 SAFETY_NOTE를 붙인다."""
    return bool(_OVERCONFIDENT.search(_SAFE_ADVICE.sub(" ", reply)))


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


def is_thought_leak(sentence: str) -> bool:
    """한글이 하나도 없는 영어 문장인지 — 생각 예산에 잘린 모델이 답 칸에 이어 쓴 영어 생각
    (2026-12-22 실측: 마른기침 답 뒤에 'Did I use bolding? Yes.' 같은 자기 점검과 '*Wait, the prompt says …').
    영어 낱말이 3개 이상일 때만 — 'NSAIDs' 같은 약 분류 낱말 하나는 걸리지 않는다."""
    text = sentence.strip()
    return not re.search(r"[가-힣]", text) and len(re.findall(r"[A-Za-z]{2,}", text)) >= 3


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


# 도구가 AI에게 넘긴 사실 줄의 머리표 ('[오늘] 2026년 12월 29일', '[질문 분류: 음식·생활] 약 자료는 찾지 않았음…').
# 사용자에게 하는 말이 아니라서 AI가 옮겨 적으면 그 줄은 보내지 않는다 (2026-12-29, 실측 chat-1250 a30-17: 답 전체가 이 두 줄)
_FACT_TAG = re.compile(
    r"^\s*\[(?:오늘|질문 분류[^\]\n]*|찾은 결과|찾은 자료 없음|식약처 조회 실패|이름 고침|비슷한 이름|내 약에서 찾음"
    r"|우리 약 후보|읽는 법|확인한 약|앞 답(?:변|의 약 설명서 요점|에서 보여 준[^\]\n]*)|검색어 중[^\]\n]*)\]"
)


def is_fact_echo(sentence: str) -> bool:
    """도구 사실 줄('[오늘] …', '[질문 분류: …] …')을 옮겨 적은 문장인지 (그 줄은 끝까지 보내지 않는다)."""
    return bool(_FACT_TAG.match(sentence))


_FACT_TAG_ANY = re.compile(_FACT_TAG.pattern.replace(r"^\s*", "", 1))


def cut_fact_echo(text: str) -> str:
    """글 중간에 옮겨 적은 사실 줄 표시가 있으면 거기서부터 끝까지 버린다 (줄을 합친 짧은 답 — 약마다 쓰는 증상 답).
    실측(2026-12-30): 끝맺음에 대화 기록의 '[앞 답에서 보여 준 약: …]'을 그대로 옮겨 화면에 보였음."""
    found = _FACT_TAG_ANY.search(text)
    return text[: found.start()].rstrip() if found else text


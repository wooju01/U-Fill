"""근거 확인: 근거에 없는 나열 항목 떼기, 심한 부작용 원문 붙이기, 물은 항목이 자료에 없을 때."""

import re

from app.rules.chat_guard.text import _has_batchim, _plain_name
from app.rules.chat_guard.safety import _SENTENCE_GAP, _drop_sentences


# 나열 항목 근거 검사: 'A, B, C 등'처럼 3개 이상 나열한 문장은 항목마다 근거에 있어야 한다.
# 실측: 식약처 조회가 실패해 네이버 요약(부작용 없음)만 있을 때 "복통, 구역, 구토, 설사, 어지러움 등"을 지어냄 — 숫자가 없어 숫자 검사로 못 막음
UNVERIFIED_NOTE = "찾은 자료에서 확인되지 않은 내용은 뺐어요. 약 설명서를 보시거나 의사·약사에게 확인해 주세요."
_LIST_MIN_ITEMS = 3
# 항목 끝의 조사·'이에요/입니다' (실측: '…낙센정, 아낙스정이에요'의 '아낙스정이에요'를 근거에 없다고 보고 문장째 뺌)
_ITEM_END = re.compile(r"(?:\s*등.*|이에요|예요|에요|입니다|이고|이며|이나|나|과|와|이|가|을|를|은|는|의|도)$")


# 쉼표 앞이 나열 항목이 아니라 이어지는 말로 끝남 ('기침이 멈추지 않는다면, A, B, C …')
_CLAUSE_END = re.compile(r"(?:면|는데|은데|ㄴ데|지만|니까|라서|어서|아서|해서|하고|이고|으며|에는|때는)$")


# 내 약·내 기록 도구가 약 이름 뒤에 붙이는 효능 괄호 ('타론캡슐 (효능: 위장운동조절에 사용합니다.)') — 나열 항목이 아니다
# (실측 LFM3: 해요체로 바뀐 효능 괄호를 근거에 없는 항목으로 보고 날짜별 약 목록 문장이 통째로 빠짐)
_EFFICACY_NOTE = re.compile(r"\s*\(효능\s*:[^()]*\)")


def _list_items(sentence: str) -> list[str]:
    sentence = _EFFICACY_NOTE.sub("", sentence)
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
    # (2026-12-16 느슨하게) 앞·뒤 한 글자가 달라도 같은 말로 본다 ('저혈압증' = '저혈압', '중증 출혈' = '출혈')
    return len(word) >= 3 and (word[:-1] in plain or word[1:] in plain)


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
    if len(bad) >= len(items):
        return None  # 모두 지어냈으면 남길 것이 없다
    # (2026-12-16 느슨하게) 절반 넘게 근거에 없어도 문장째 빼지 않고 근거에 없는 항목만 뗀다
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


# 내 정보(내 약·내 기록)만으로 답할 때, 자료에 없는 주제를 말한 문장은 뺀다.
# 내 약 결과에는 이름·날짜·일수·효능 한 줄뿐이라 부작용·임신·상호작용·'설명서' 이야기는 근거가 없다.
# 실측(MedGemma 2 E4B): '내가 먹고 있는 약'에 '주요 부작용으로는 소화기 관련 증상이나 피부 발진…', '임신 중이거나 특정 질환이 있는 분들은…'을
# 지어냄(나열이 둘뿐이고 숫자가 없어 다른 검사에 안 걸림). LFM3는 '설명서에는 [약 이름]로 적혀 있어요'.
_RECORD_CONTEXT = re.compile(r"\[(?:지금 먹는 약|지난 약|내 기록 날짜)|\[\d{4}년 \d{1,2}월 \d{1,2}일 \(\d{8}\)\]|날짜를 말하지 않아")
# (문장에 나오는 주제, 근거에 있으면 그 주제를 말해도 되는 말)
_RECORD_TOPICS: tuple[tuple[re.Pattern[str], re.Pattern[str]], ...] = (
    (re.compile(r"부작용|이상\s*반응"), re.compile(r"부작용|이상반응")),
    (re.compile(r"임신|임부|수유"), re.compile(r"임신|임부|수유")),
    (re.compile(r"상호\s*작용|병용"), re.compile(r"상호작용|병용")),
    (re.compile(r"설명서"), re.compile(r"설명서|식약처")),
)


def record_topic_claim(sentence: str, context: str) -> bool:
    """내 정보 자료로 답하는데 자료에 없는 주제(부작용·임신·상호작용·설명서)를 말한 문장인지."""
    if not _RECORD_CONTEXT.search(context):
        return False
    return any(said.search(sentence) and not grounded.search(context) for said, grounded in _RECORD_TOPICS)


def drop_record_topic_claims(reply: str, context: str) -> tuple[str, bool]:
    """record_topic_claim인 문장을 뺀다. (남은 답변, 뺀 것이 있는지)."""
    if not _RECORD_CONTEXT.search(context):
        return reply, False
    return _drop_sentences(reply, lambda sentence: record_topic_claim(sentence, context))

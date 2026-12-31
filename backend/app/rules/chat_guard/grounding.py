"""근거 확인: 근거에 없는 나열 항목 떼기, 심한 부작용 원문 붙이기, 물은 항목이 자료에 없을 때."""

import re

from app.rules.chat_guard.text import _has_batchim, _plain_name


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


# 나열 맨 앞 항목 앞의 말이 주어·부사로 끝남 ('와파린은 출혈, …', '드물게 구역, …') — 그때만 맨 앞 항목을 뗄 수 있다
# ('드물게는 알레르기 반응, …'의 '반응'만 떼면 '알레르기 통증'처럼 말이 섞인다)
_BEFORE_HEAD = re.compile(r"(?:^|(?:은|는|이|가|도|로는|에는|에서는|게|으로)\s+)$")


def _item_pattern(item: str) -> re.Pattern[str]:
    return re.compile(r"\s*".join(re.escape(ch) for ch in _plain_name(item)))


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


# 질문한 항목이 찾은 자료에 아예 없을 때의 답 (AI를 부르지 않는다)
def topics_not_found_reply(topics: list[str], name: str | None = None) -> str:
    words = [{"주의사항": "주의할 내용", "효능": "효능", "사용법": "먹는 법", "보관법": "보관 방법"}.get(t, t) for t in topics]
    joined = "·".join(words)
    particle = "은" if _has_batchim(words[-1][-1]) else "는"
    subject = f"{name}의 {joined}" if name else joined
    return f"{subject}{particle} 찾은 자료에 없어요. 약 포장의 설명서를 보시거나 의사·약사에게 확인해 주세요."



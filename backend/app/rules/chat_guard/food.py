"""질문한 음식이 찾은 자료에 없을 때 (음식 데이터는 넣지 않기로 함)."""

import re

from app.rules.chat_guard.safety import _drop_sentences


# ---------- 질문한 음식이 자료에 없을 때 ----------
# 약이 아닌 음식 낱말 (식약처 약 이름 검색에서도 뺀다)
FOOD_WORDS = frozenset({"자몽", "우유", "커피", "콜라", "주스", "녹차", "맥주", "소주", "술", "음식"})
_ALCOHOL_FOODS = frozenset({"술", "맥주", "소주"})
_CAFFEINE_FOODS = frozenset({"커피", "콜라", "녹차"})
_ALCOHOL_IN_LABEL = re.compile(r"알코올|알콜|음주|(?<![가-힣])술(?=[을이은과와에도\s·,)]|$)")


def _food_in(word: str, text: str) -> bool:
    # '술'은 한 글자라 낱말 속 음절과 겹친다 (수술·기술·예술). 앞이 한글이면 낱말 속이므로 제외한다.
    # ('캔커피'처럼 앞 음절이 붙는 두 글자 이상 음식은 그대로 둔다 — 술만 한 글자다)
    # 실측: '외상 또는 수술 후의 부종'에 술이 있다고 보고 '찾은 약 설명서에는 술에 대한 내용이 없어요'가
    # 붙고, 다음 답이 그 술을 이어받아 '술과 같이 먹어도 되는지는 약사에게 확인해 주세요'가 됨
    head = r"(?<![가-힣])" if len(word) < 2 else ""
    return bool(re.search(rf"{head}{word}(?=[을를이가은는과와랑도의에\s·,.)]|이랑|$)", text))


def missing_foods(question: str, context: str) -> list[str]:
    """질문에 나온 음식 중 찾은 자료에 없는 것 ('콜라').

    술 종류는 자료에 알코올·음주가, 커피·콜라·녹차는 카페인이 있으면 있는 것으로 본다.
    """
    out = []
    for word in sorted(FOOD_WORDS - {"음식"}):
        # 자료 쪽도 경계 검사로 본다 ('수술'뿐인 설명서를 술 자료로 보지 않게)
        if not _food_in(word, question) or _food_in(word, context):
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




# AI가 음식을 말해도 남겨 두는 문장: '자료에 없다'는 말 (drop_unasked_food_advice가 씀)
_FOOD_NO_INFO = re.compile(r"(?:내용|정보|이야기|언급)[이은가는]?\s*(?:없|나와\s*있지|적혀\s*있지)|(?:나와|적혀)\s*있지\s*않")
_ALCOHOL_IN_REPLY = re.compile(r"알코올|알콜|음주|(?<![가-힣])술(?=[을이은과와에도\s·,(]|$)")
_ALCOHOL_EXTRA = re.compile(r"와인|막걸리")


def _mentions_alcohol_or_food(text: str) -> bool:
    return (
        any(_food_in(w, text) for w in FOOD_WORDS)
        or bool(_ALCOHOL_IN_REPLY.search(text))
        or bool(_ALCOHOL_EXTRA.search(text))
    )


def drop_unasked_food_advice(reply: str, question: str) -> str:
    """질문에 음식이 없는데 답이 음식·술 조언을 하면 그 문장을 뺀다 (내 기록 답용).

    내 기록의 근거(복약 목록·효능)에는 음식 정보가 있을 수 없으니, 모델이 꺼낸 음식 이야기는
    앞 대화에서 옮겨 왔거나 지어낸 것이다. 실측: '이 약들 리스트업 해서 자세하게'에
    '술과 같이 먹어도 되는지는 약사에게 확인해 주세요'가 붙음. 와인 대화 뒤 같은 질문에는
    '와인은 간 손상을 일으킬 수 있으니 주의해야 해요'가 붙음 (실서버 재현).
    질문에 음식·술이 있으면 그대로 둔다.
    """
    if _mentions_alcohol_or_food(question):
        return reply

    def advises(sentence: str) -> bool:
        if not _mentions_alcohol_or_food(sentence):
            return False
        if _FOOD_NO_INFO.search(sentence):
            return False
        return bool(re.search(r"같이|함께|먹어도|마셔도|드셔도|주의|조심|피하세요|금주|음주", sentence))

    dropped, _ = _drop_sentences(reply, advises)
    return dropped.strip()

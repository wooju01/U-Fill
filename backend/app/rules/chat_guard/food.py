"""질문한 음식이 찾은 자료에 없을 때 (음식 데이터는 넣지 않기로 함)."""

import re

from app.rules.chat_guard.text import _has_batchim
from app.rules.chat_guard.safety import SAFETY_NOTE, _LEADING_JOIN, _SENTENCE_GAP, _drop_sentences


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

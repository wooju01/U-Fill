"""병용 경고는 규칙이 직접 전하고, 설명서의 '상의'를 '금지'로 바꿔 말한 문장을 되돌린다."""

import re

from app.rules.chat_guard.text import _has_batchim
from app.rules.chat_guard.safety import _SENTENCE_GAP, _drop_sentences
from app.rules.chat_guard.tone import PARAGRAPH_GAP, soften_endings
from app.rules.chat_guard.overview import _topic_josa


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

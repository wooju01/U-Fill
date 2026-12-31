"""병용 경고는 규칙이 직접 전하고, 설명서의 '상의'를 '금지'로 바꿔 말한 문장을 되돌린다."""

import re

from app.rules.chat_guard.text import _has_batchim
from app.rules.chat_guard.safety import _drop_sentences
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



"""약을 통째로 물을 때 항목별 정리, 자료가 없을 때 MedGemma 일반 건강 정보 답."""

import logging

from app.core.exceptions import error_stage
from app.providers.llm.base import ChatTurn, LLMProvider
from app.prompts.base import ChatPrompts
from app.rules.chat_guard import (
    GENERAL_HEALTH_NOTE,
    drop_number_sentences,
    flatten_markdown,
    soften_endings,
    drop_dose_advice,
    drop_overconfident,
    paragraphize,
)
from app.rules.symptoms import drop_unlisted_drugs
from app.services.chat.reply import tidy_reply

logger = logging.getLogger(__name__)


def _general_health_reply(llm: LLMProvider, prompts: ChatPrompts, turns: list[ChatTurn]) -> str | None:
    """자료 없이 MedGemma 자신의 지식으로 쓴 일반 건강 정보. 안전 검사를 거쳐 남는 문장이 없으면 None.

    약 정보(이름·용량·효능·병용)는 여전히 근거가 있어야 한다 — 그래서 약 이름·숫자가 든 문장, 단정·복용 권유 문장은 뺀다.
    """
    with error_stage("일반 건강 정보 답변"):
        raw = llm.chat(prompts.general_health, turns)
    reply = soften_endings(flatten_markdown(raw))
    reply, _ = drop_number_sentences(reply)
    reply = drop_unlisted_drugs(reply, [])  # 제품명처럼 보이는 낱말이 든 문장
    reply, _ = drop_overconfident(reply)
    reply, _ = drop_dose_advice(reply)
    reply = tidy_reply(reply)
    if len(reply) < 20:
        return None
    return paragraphize(reply) + "\n\n" + GENERAL_HEALTH_NOTE

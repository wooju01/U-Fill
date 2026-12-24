"""증상(효능) 질문의 답을 약마다 따로 쓴다 (2026-12-24 시험, 사용자 결정).

카드 3장을 한 번에 주면 작은 모델(E4B)이 약끼리 견주다 지시를 놓치고, 옆 약의 부작용·주의를 다른 약에 붙였음
(chat-0928: 위스타산에 파모콤푸츄정 부작용, 베루본에스정의 '상의'를 '금지'로). 그래서
① 첫머리·끝맺음은 AI가 증상만 보고 한 번 쓰고(약 카드는 주지 않음)
② 약마다 그 약 카드 한 장만 주고 목록 줄·주의 줄을 한 번에 받고(같은 약을 두 번 부르지 않음)
③ 코드는 순서대로 붙이기만 한다: 첫머리 → 목록 줄 → '주의사항 및 부작용' → 주의 줄 → 끝맺음.
무엇을 말할지(맞는 약인지 포함)는 AI가 정한다. 코드가 하는 검사는 다른 답과 같은 최소한(근거 없는 숫자·단정).
"""

import logging
import re
from collections.abc import Generator, Sequence

from app.core.exceptions import AppError, error_stage
from app.providers.llm.base import ChatTurn, LLMProvider
from app.prompts.base import ChatPrompts
from app.rules.chat_guard import _drop_sentences, has_overconfident_claim, ungrounded_numbers
from app.schemas.chat import ChatEvent
from app.services.chat.reply import NUMBER_DROPPED_NOTE

logger = logging.getLogger(__name__)

# 약마다·첫머리 JSON 전에 생각할 토큰 (질문 정리와 같은 128부터, 시험값). 생각하지 않는 모델은 바로 JSON
SYMPTOM_ANSWER_THINK = 128
SYMPTOM_ANSWER_TOKENS = 320

INTRO_SCHEMA = {
    "type": "object",
    "properties": {"opening": {"type": "string"}, "closing": {"type": "string"}},
    "required": ["opening", "closing"],
}
DRUG_SCHEMA = {
    "type": "object",
    "properties": {"fits": {"type": "boolean"}, "line": {"type": "string"}, "caution": {"type": "string"}},
    "required": ["fits", "line", "caution"],
}
CAUTION_TITLE = "**주의사항 및 부작용**"
# 약을 하나도 정리하지 못했을 때 (AI 형식 오류·시간 초과)
NO_DRUG_LINES = "찾은 약을 정리하지 못했어요. 아래 근거 카드를 누르면 약 정보를 볼 수 있어요."


def _clean(text: str, name: str) -> str:
    """AI가 덧붙인 목록 기호·약 이름 머리를 뗀다 (이름은 코드가 붙인다)."""
    text = re.sub(r"\s+", " ", str(text or "")).strip()
    text = re.sub(r"^(?:[-*•]\s+)+", "", text)  # 목록 기호만 (굵은 글씨 ** 는 남김)
    for head in (f"**{name}**", name):
        if text.startswith(head):
            text = re.sub(r"^\s*(?:은|는|이|가)?\s*[—:\-]?\s*", "", text[len(head):])
    return text.strip()


def _checked(text: str, context: str, flags: set[str]) -> str:
    """근거 없는 숫자·'괜찮다' 단정이 든 문장만 뺀다 (스트리밍 답의 정식 방식 검사와 같음)."""
    text, dropped = _drop_sentences(text, lambda s: bool(ungrounded_numbers(s, context)))
    if dropped:
        flags.add("number")
    text, _ = _drop_sentences(text, has_overconfident_claim)
    return text


def symptom_card_reply(
    llm: LLMProvider,
    prompts: ChatPrompts,
    question: str,
    turns: list[ChatTurn],
    cards: Sequence[tuple[str, str]],
) -> Generator[ChatEvent, None, str | None]:
    """약마다 따로 쓴 증상 답. 첫머리를 받지 못하면(형식 오류·지원 안 함) None — 예전처럼 한 번에 쓴다."""
    if not prompts.symptom_intro or not prompts.symptom_drug or not cards:
        return None
    names = ", ".join(name for name, _ in cards)
    context = "\n".join(card for _, card in cards)
    yield ChatEvent(type="answering", message="답변 첫머리를 쓰는 중")
    with error_stage("증상 답 첫머리"):
        intro = llm.chat_json_think(
            prompts.symptom_intro.format(names=names), turns, INTRO_SCHEMA, SYMPTOM_ANSWER_THINK, SYMPTOM_ANSWER_TOKENS
        )
    if not intro:
        logger.info("증상 답 약마다 쓰기: 첫머리 형식 오류 → 한 번에 쓰기")
        return None
    flags: set[str] = set()
    out: list[str] = []
    opening = _checked(str(intro.get("opening", "")).strip(), context, flags)
    if opening:
        out.append(opening)
        yield ChatEvent(type="delta", text=opening)

    cautions: list[str] = []
    listed = 0
    for i, (name, card) in enumerate(cards, 1):
        yield ChatEvent(type="answering", message=f"'{name}' 정리하는 중 ({i}/{len(cards)})")
        try:
            with error_stage(f"'{name}' 증상 답"):
                got = llm.chat_json_think(
                    prompts.symptom_drug.format(card=card),
                    [ChatTurn("user", question)], DRUG_SCHEMA, SYMPTOM_ANSWER_THINK, SYMPTOM_ANSWER_TOKENS,
                )
        except AppError as exc:
            # 한 약이 늦거나 실패해도 나머지 약은 그대로 (다른 약 답을 막지 않는다)
            logger.warning("증상 답 약마다 쓰기: '%s' 실패 (%s)", name, exc.code)
            continue
        if not got or got.get("fits") is False:
            continue  # 형식 오류, 또는 AI가 질문에 맞지 않는 약이라고 봄
        line = _checked(_clean(got.get("line", ""), name), card, flags)
        if not line:
            continue
        delta = ("\n\n" if not listed else "\n") + f"- **{name}** — {line}"
        if not out:
            delta = delta.lstrip("\n")
        listed += 1
        out.append(delta)
        yield ChatEvent(type="delta", text=delta)
        if caution := _checked(_clean(got.get("caution", ""), name), card, flags):
            cautions.append(f"- **{name}** — {caution}")

    tail: list[str] = []
    if not listed:
        tail.append(NO_DRUG_LINES)
    if cautions:
        tail.append(CAUTION_TITLE + "\n" + "\n".join(cautions))
    if closing := _checked(str(intro.get("closing", "")).strip(), context, flags):
        tail.append(closing)
    if "number" in flags:
        tail.append(NUMBER_DROPPED_NOTE)
    for part in tail:
        delta = ("\n\n" if out else "") + part
        out.append(delta)
        yield ChatEvent(type="delta", text=delta)
    return "".join(out).strip()

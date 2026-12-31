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
from app.rules.chat_guard import _drop_sentences, cut_fact_echo, has_overconfident_claim, ungrounded_numbers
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
# (2026-12-31) 누가 먹을지 질문('7살 아이가 먹을 건데'): 약마다 AI가 카드를 보고 그 사람이 먹을 수 있는지 칸을 고르고,
# 코드는 칸별로 나눠 붙인다. 'can'은 AI가 옮긴 카드 문장이 카드에 실제로 있을 때만 (없으면 not_stated로)
PERSON_KINDS = ("can", "ask_first", "must_not", "not_stated")
PERSON_DRUG_SCHEMA = {
    "type": "object",
    "properties": {
        "fits": {"type": "boolean"}, "line": {"type": "string"}, "caution": {"type": "string"},
        "person": {"type": "string", "enum": list(PERSON_KINDS)}, "quote": {"type": "string"},
    },
    "required": ["fits", "line", "person", "quote", "caution"],
}
PERSON_TITLES = {
    "can": "**말씀하신 분이 먹을 수 있다고 적힌 약**",
    "ask_first": "**먹기 전에 의사·약사와 상의하라고 적힌 약**",
    "must_not": "**먹으면 안 된다고 적힌 약**",
    "not_stated": "**설명서에 말씀하신 분 이야기가 없는 약**",
}
NO_PERSON_FIT = "찾은 약 중에는 말씀하신 분이 먹을 수 있다고 설명서에 적힌 약이 없어요."
NOT_STATED_NOTE = "설명서에 적혀 있지 않다고 먹어도 된다는 뜻은 아니에요. 약사나 의사에게 꼭 확인하세요."
# (2026-12-24) 목록 줄('언제 먹는 약')에 임신·수유를 쓰면 임부에게 권하는 말이 된다 — 비타민 효능의 '임신·수유기 비타민 보급'을
# 옮겨 '육체 피로가 느껴지거나 임신·수유 중일 때 복용하는 약이에요'라고 했음(chat-1226, 주의 줄에는 '임신 중이면 상의').
# 이 낱말이 있으면 그 약만 한 번 다시 묻고, 그래도 있으면 그 약은 뺀다 (사람은 주의 줄에서만)
PREGNANCY_WORDS = re.compile(r"임신|임부|임산부|수유")
PREGNANCY_RETRY = "\n[Again] Your line mentioned pregnancy or breastfeeding. Write the line again without them."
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


def _without_drug_lines(text: str, names: Sequence[str]) -> str:
    """첫머리·끝맺음에서 카드 약 이름으로 시작하는 줄을 뺀다 — 그 약 줄은 코드가 카드를 보고 쓴 것으로 이미 붙였다.
    실측(2026-12-30): 끝맺음 칸에 약 목록을 또 쓰며 카드를 못 본 채 작용을 지어냄('파모콤푸츄정 — 위장 운동을 돕고…')."""
    heads = {h for name in names for h in (name, re.sub(r"\(.*?\)", "", name).strip()) if h}
    kept = []
    for line in str(text or "").splitlines():
        # 괄호 안이 카드 약 이름뿐인 줄('[에스코판정, 싸이베린정]') — 대화 기록의 '[앞 답에서 보여 준 약: …]'을 흉내 냄
        inner = re.fullmatch(r"\s*\[([^\[\]]+)\]\s*", line)
        if inner and all(item.strip().replace("**", "") in heads for item in re.split(r"[,·/]", inner.group(1)) if item.strip()):
            continue
        listed = bool(re.match(r"^\s*(?:[-*•]\s|\*\*)", line))  # 목록 기호나 굵은 이름으로 시작
        bare = re.sub(r"^[\s\-*•]+", "", line).replace("**", "").strip()
        hit = next((h for h in heads if bare.startswith(h)), None)
        # 목록 줄이거나 '이름 — …'·'이름: …' 모양일 때만 뺀다 (약 이름으로 시작하는 보통 문장은 남김)
        if hit and (listed or re.match(r"^(?:\([^)]*\))?\s*[—:\-]", bare[len(hit):])):
            continue
        kept.append(line)
    return "\n".join(kept).strip()


def _checked(text: str, context: str, flags: set[str]) -> str:
    """근거 없는 숫자·'괜찮다' 단정이 든 문장만 뺀다 (스트리밍 답의 정식 방식 검사와 같음).
    옮겨 적은 사실 줄('[앞 답에서 보여 준 약: …]' 등)은 거기서부터 버린다 (보통 답의 is_fact_echo와 같은 표시)."""
    text = cut_fact_echo(text)
    text, dropped = _drop_sentences(text, lambda s: bool(ungrounded_numbers(s, context)))
    if dropped:
        flags.add("number")
    text, _ = _drop_sentences(text, has_overconfident_claim)
    return text


def _squash(text: str) -> str:
    return re.sub(r"[\s.,·]+", "", str(text or ""))


def _person_kind(got: dict, card: str, name: str) -> str:
    """AI가 고른 칸. 'can'인데 옮긴 문장이 카드에 없으면(4글자 미만 포함) 믿지 않고 not_stated로 본다."""
    kind = got.get("person") if got.get("person") in PERSON_KINDS else "not_stated"
    quote = _squash(got.get("quote", ""))
    if kind == "can" and (len(quote) < 4 or quote not in _squash(card)):
        logger.info("누가 먹을지: '%s' can인데 카드에 없는 문장 → not_stated", name)
        return "not_stated"
    return kind


def symptom_card_reply(
    llm: LLMProvider,
    prompts: ChatPrompts,
    question: str,
    turns: list[ChatTurn],
    cards: Sequence[tuple[str, str]],
    focus: str = "",
) -> Generator[ChatEvent, None, str | None]:
    """약마다 따로 쓴 증상 답. 첫머리를 받지 못하면(형식 오류·지원 안 함) None — 예전처럼 한 번에 쓴다."""
    if not prompts.symptom_intro or not prompts.symptom_drug or not cards:
        return None
    names = ", ".join(name for name, _ in cards)
    # 약 종류의 부작용·주의 질문이면 두 지시에 같은 한 줄을 붙인다 (증상 질문용 첫머리·끝맺음이 맞지 않음)
    # focus는 '종류:낱말' (side_effect:감기 · caution:통증) — 질문 종류마다 붙일 한 줄이 다르다
    kind, _, word = focus.partition(":")
    person = kind == "person"
    template = {"caution": prompts.symptom_caution_note, "person": prompts.symptom_person_note}.get(kind, prompts.symptom_type_note)
    schema = PERSON_DRUG_SCHEMA if person else DRUG_SCHEMA
    note = template.format(drug_type=word) if focus and template else ""
    drug_prompt = prompts.symptom_drug.replace("\n[Label card]", note + "\n[Label card]") if note else prompts.symptom_drug
    context = "\n".join(card for _, card in cards)
    yield ChatEvent(type="answering", message="답변 첫머리를 쓰는 중")
    with error_stage("증상 답 첫머리"):
        intro = llm.chat_json_think(
            prompts.symptom_intro.format(names=names) + note, turns, INTRO_SCHEMA, SYMPTOM_ANSWER_THINK, SYMPTOM_ANSWER_TOKENS
        )
    if not intro:
        logger.info("증상 답 약마다 쓰기: 첫머리 형식 오류 → 한 번에 쓰기")
        return None
    flags: set[str] = set()
    out: list[str] = []
    drug_names = [name for name, _ in cards]
    opening = _checked(_without_drug_lines(intro.get("opening", ""), drug_names), context, flags)
    if opening:
        out.append(opening)
        yield ChatEvent(type="delta", text=opening)

    cautions: list[str] = []
    listed = 0
    groups: dict[str, list[str]] = {k: [] for k in PERSON_KINDS}  # 누가 먹을지 질문: 칸별 줄 (다 모은 뒤 붙인다)
    for i, (name, card) in enumerate(cards, 1):
        yield ChatEvent(type="answering", message=f"'{name}' 정리하는 중 ({i}/{len(cards)})")
        got = None
        try:
            with error_stage(f"'{name}' 증상 답"):
                extra = ""
                for attempt in range(2):
                    got = llm.chat_json_think(
                        drug_prompt.format(card=card) + extra,
                        [ChatTurn("user", question)], schema, SYMPTOM_ANSWER_THINK, SYMPTOM_ANSWER_TOKENS,
                    )
                    if not got:
                        break
                    if not PREGNANCY_WORDS.search(str(got.get("line", ""))):
                        break
                    logger.info("증상 답 약마다 쓰기: '%s' 목록 줄에 임신·수유 — %s", name, "다시 묻기" if not attempt else "뺌")
                    if attempt:
                        got = None  # 다시 물어도 목록 줄에 임신·수유면 그 약은 뺀다 (임부에게 권하는 말)
                        break
                    extra = PREGNANCY_RETRY
        except AppError as exc:
            # 한 약이 늦거나 실패해도 나머지 약은 그대로 (다른 약 답을 막지 않는다)
            logger.warning("증상 답 약마다 쓰기: '%s' 실패 (%s)", name, exc.code)
            continue
        if not got or got.get("fits") is False:
            continue  # 형식 오류, AI가 질문에 맞지 않는 약이라고 봄, 다시 물어도 목록 줄에 임신·수유
        line = _checked(_clean(got.get("line", ""), name), card, flags)
        if person:
            pk = _person_kind(got, card, name)
            about = _checked(_clean(got.get("caution", ""), name), card, flags)
            text = " ".join(t for t in ((line if pk == "can" else ""), about) if t)
            # 문장이 검사(근거 없는 숫자 등)로 다 빠져도 약은 그 칸에 이름만 남긴다 — 빼면 그 약을 본 사실이 사라짐
            # (예: AI가 '7살도 먹을 수 있어요'라며 카드에 없는 문장을 대면 not_stated로 옮기고, 그 문장은 숫자 검사로 빠짐)
            groups[pk].append(f"- **{name}** — {text}" if text else f"- **{name}**")
            listed += 1
            continue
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
    if person and listed:
        if not groups["can"]:
            tail.append(NO_PERSON_FIT)
        for pk in PERSON_KINDS:
            if groups[pk]:
                note = "\n" + NOT_STATED_NOTE if pk == "not_stated" else ""
                tail.append(PERSON_TITLES[pk] + "\n" + "\n".join(groups[pk]) + note)
    if not listed:
        tail.append(NO_DRUG_LINES)
    if cautions:
        tail.append(CAUTION_TITLE + "\n" + "\n".join(cautions))
    if closing := _checked(_without_drug_lines(intro.get("closing", ""), drug_names), context, flags):
        tail.append(closing)
    if "number" in flags:
        tail.append(NUMBER_DROPPED_NOTE)
    for part in tail:
        delta = ("\n\n" if out else "") + part
        out.append(delta)
        yield ChatEvent(type="delta", text=delta)
    return "".join(out).strip()

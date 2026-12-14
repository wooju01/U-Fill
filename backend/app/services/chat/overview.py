"""약을 통째로 물을 때 항목별 정리, 자료가 없을 때 MedGemma 일반 건강 정보 답."""

import re
from collections.abc import Generator

from app.core.exceptions import error_stage
from app.providers.llm.base import ChatTurn, LLMProvider
from app.prompts.base import ChatPrompts
from app.rules.chat_guard import (
    drug_link,
    GENERAL_HEALTH_NOTE,
    drop_number_sentences,
    flatten_markdown,
    soften_endings,
    drop_dose_advice,
    drop_overconfident,
    paragraphize,
    compose_overview,
)
from app.rules.symptoms import drop_unlisted_drugs
from app.schemas.chat import ChatEvent
from app.services.chat.plan import _plan_json, _staged
from app.services.chat.reply import tidy_reply

# ---------- 약을 통째로 물은 답변: 항목별 정리 ----------
# AI는 칸만 채우고(JSON), 규칙(compose_overview)이 칸마다 근거를 확인해 '효능: …' 줄로 만든다
_OVERVIEW_SCHEMA = {
    "type": "object",
    "properties": {
        "efficacy": {"type": "array", "items": {"type": "string", "maxLength": 30}, "maxItems": 4},
        "usage": {"type": "string", "maxLength": 70},
        "avoid": {"type": "array", "items": {"type": "string", "maxLength": 40}, "maxItems": 3},
        "caution": {"type": "array", "items": {"type": "string", "maxLength": 40}, "maxItems": 2},
        "common_side_effects": {"type": "array", "items": {"type": "string", "maxLength": 15}, "maxItems": 6},
        "serious_side_effects": {"type": "array", "items": {"type": "string", "maxLength": 20}, "maxItems": 4},
        "key_points": {"type": "array", "items": {"type": "string", "maxLength": 120}, "maxItems": 2},
        "interactions": {"type": "array", "items": {"type": "string", "maxLength": 120}, "maxItems": 2},
        "special": {"type": "array", "items": {"type": "string", "maxLength": 100}, "maxItems": 3},
    },
    "required": [
        "efficacy", "usage", "avoid", "caution", "common_side_effects",
        "serious_side_effects", "key_points", "interactions", "special",
    ],
}
_OVERVIEW_TOKENS = 800
# 식약처 결과 첫 줄 '[식약처 의약품 제품 허가정보] 프라네어캡슐(프란루카스트수화물) (에스케이케미칼(주))'
_LABEL_HEAD = re.compile(r"^\[(식약처[^\]]*)\] (.+?) \(.*\)$", re.MULTILINE)


def _overview_title(context: str, ids: dict[str, int] | None = None) -> str | None:
    """항목별 정리 머리줄. 우리 약 데이터의 약이면 이름을 링크로 (화면이 누르면 약 상세 창)."""
    m = _LABEL_HEAD.search(context)
    if not m:
        return None
    return f"**{drug_link(m.group(2), (ids or {}).get(m.group(2)))}** — {m.group(1)}에 적힌 내용을 정리했어요."


# 항목별 정리 중 화면에 보여 줄 칸 이름 (칸 내용은 규칙이 근거를 확인한 뒤에만 보인다)
_OVERVIEW_LABELS = {
    "efficacy": "효능", "usage": "용법", "avoid": "먹으면 안 되는 사람", "caution": "조심할 사람",
    "common_side_effects": "흔한 부작용", "serious_side_effects": "심한 부작용", "key_points": "꼭 알아 둘 것",
    "interactions": "같이 먹을 때 주의", "special": "임부·어린이·고령자",
}
_JSON_KEY = re.compile(r'"(\w+)"\s*:')


def _overview_reply(
    llm: LLMProvider,
    prompts: ChatPrompts,
    context: str,
    prescription: bool,
    title: str | None = None,
    consult: bool = True,
    prefix: str = "",
) -> Generator[ChatEvent, None, str | None]:
    """항목별 정리 답변. 근거로 확인된 줄이 모자라면 None (글로 답하는 방식으로 돌아간다).

    칸 JSON을 스트리밍으로 받으며 지금 채우는 칸 이름만 알린다. 칸 내용은 검사 전이라 보내지 않는다
    (스트리밍은 조각마다 타임아웃이 걸려 긴 출력도 한 번에 80초를 기다리지 않는다).
    """
    turn = ChatTurn("user", "[도구 결과]의 약 설명서로 칸을 채워 줘.")
    raw, seen = "", 0
    pieces = llm.chat_json_stream(prompts.overview.format(context=context), [turn], _OVERVIEW_SCHEMA, max_tokens=_OVERVIEW_TOKENS)
    for piece in _staged(pieces, f"{prefix}항목별 정리"):
        raw += piece
        keys = [k for k in _JSON_KEY.findall(raw) if k in _OVERVIEW_LABELS]
        if len(keys) > seen:
            seen = len(keys)
            yield ChatEvent(type="answering", message=f"{prefix}{_OVERVIEW_LABELS[keys[-1]]} 정리하는 중 ({seen}/{len(_OVERVIEW_LABELS)})")
    return compose_overview(_plan_json(raw) or None, context, prescription, title, consult)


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

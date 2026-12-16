"""약을 통째로 물을 때 항목별 정리, 자료가 없을 때 MedGemma 일반 건강 정보 답."""

import json
import logging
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
    PARAGRAPH_GAP,
    compose_overview,
    OVERVIEW_LABELS,
)
from app.rules.symptoms import drop_unlisted_drugs
from app.schemas.chat import ChatEvent
from app.services.chat.plan import _plan_json, _staged
from app.services.chat.reply import tidy_reply

logger = logging.getLogger(__name__)

# ---------- 약을 통째로 물은 답변: 항목별 정리 ----------
# AI는 칸만 채우고(JSON), 규칙(compose_overview)이 칸마다 근거를 확인해 '효능: …' 줄로 만든다
# 칸마다 글자 수 제한. (2026-12-16) 처음 값(효능 30·용법 70·사람 40·흔한 부작용 15·심한 부작용 20)은 너무 빠듯해
# 서버가 낱말 중간에서 끊었고('스트렙토콕쿠스 피' / '오게네스'), 아예 빼니 E4B가 설명서를 통째로 옮겨 출력 한도에서 끊김 →
# 2~2.7배로 넉넉하게. 문장 칸(꼭 알아 둘 것·같이 먹을 때·임부 등)은 그대로. 규칙도 같은 값으로 잘림을 판단한다
OVERVIEW_MAX = {
    "efficacy": 60, "usage": 150, "avoid": 80, "caution": 80,
    "common_side_effects": 40, "serious_side_effects": 40,
    "key_points": 120, "interactions": 120, "special": 100,
}
_OVERVIEW_SCHEMA = {
    "type": "object",
    "properties": {
        "efficacy": {"type": "array", "items": {"type": "string", "maxLength": OVERVIEW_MAX["efficacy"]}, "maxItems": 4},
        "usage": {"type": "string", "maxLength": OVERVIEW_MAX["usage"]},
        "avoid": {"type": "array", "items": {"type": "string", "maxLength": OVERVIEW_MAX["avoid"]}, "maxItems": 3},
        "caution": {"type": "array", "items": {"type": "string", "maxLength": OVERVIEW_MAX["caution"]}, "maxItems": 2},
        "common_side_effects": {"type": "array", "items": {"type": "string", "maxLength": OVERVIEW_MAX["common_side_effects"]}, "maxItems": 6},
        "serious_side_effects": {"type": "array", "items": {"type": "string", "maxLength": OVERVIEW_MAX["serious_side_effects"]}, "maxItems": 4},
        "key_points": {"type": "array", "items": {"type": "string", "maxLength": OVERVIEW_MAX["key_points"]}, "maxItems": 2},
        "interactions": {"type": "array", "items": {"type": "string", "maxLength": OVERVIEW_MAX["interactions"]}, "maxItems": 2},
        "special": {"type": "array", "items": {"type": "string", "maxLength": OVERVIEW_MAX["special"]}, "maxItems": 3},
    },
    "required": [
        "efficacy", "usage", "avoid", "caution", "common_side_effects",
        "serious_side_effects", "key_points", "interactions", "special",
    ],
}
# 칸 JSON 한도. (2026-12-16) 1600으로 올려 봤지만 E4B는 1,600을 다 몰래 생각에 쓰고 칸은 0자였음(클래신정) →
# 한도는 800으로 되돌리고 생각은 따로 상한(overview_think_budget)을 준다 (생각 상한은 이 한도에 더해진다)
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
    # 모델에 칸 채우기 생각 예산(overview_think_budget)이 있으면 생각부터 하고, 생각 글은 화면에 'N초 동안 생각함'으로 보인다
    parts = llm.chat_json_stream_parts(prompts.overview.format(context=context), [turn], _OVERVIEW_SCHEMA, max_tokens=_OVERVIEW_TOKENS)
    for kind, piece in _staged(parts, f"{prefix}항목별 정리"):
        if kind == "reasoning":
            yield ChatEvent(type="reasoning", text=piece)
            continue
        raw += piece
        keys = [k for k in _JSON_KEY.findall(raw) if k in _OVERVIEW_LABELS]
        if len(keys) > seen:
            seen = len(keys)
            yield ChatEvent(type="answering", message=f"{prefix}{_OVERVIEW_LABELS[keys[-1]]} 정리하는 중 ({seen}/{len(_OVERVIEW_LABELS)})")
    fields, partial = _plan_json(raw) or None, False
    if fields is None:
        # 출력 한도에서 끊겼으면 끝까지 다 쓴 칸만 살린다 (쓰다 만 칸은 통째로 버린다 — 잘린 글이 보이지 않게)
        fields = _finished_fields(raw)
        partial = fields is not None
    reply = compose_overview(fields, context, prescription, title, consult, limits=OVERVIEW_MAX)
    if reply and partial:
        # 빠진 칸이 있다고 알린다 (부작용 칸이 없는 걸 부작용이 없는 걸로 읽지 않게)
        reply = f"{reply}{PARAGRAPH_GAP}{PARTIAL_OVERVIEW_NOTE}" if consult is False else _note_before_consult(reply)
    _log_overview(prefix, raw, fields, reply, partial)
    return reply


# 칸 채우기가 출력 한도에서 끊겨 앞 칸만 정리했을 때 붙이는 안내
PARTIAL_OVERVIEW_NOTE = "설명서가 길어 일부 항목만 정리했어요. 나머지는 약 설명서를 보시거나 의사·약사에게 확인해 주세요."


def _note_before_consult(reply: str) -> str:
    """상담 안내(맨 끝 문단) 앞에 빠진 칸 안내를 넣는다."""
    head, sep, last = reply.rpartition(PARAGRAPH_GAP)
    return f"{head}{sep}{PARTIAL_OVERVIEW_NOTE}{PARAGRAPH_GAP}{last}" if sep else f"{reply}{PARAGRAPH_GAP}{PARTIAL_OVERVIEW_NOTE}"


def _finished_fields(raw: str) -> dict | None:
    """끊긴 칸 JSON에서 끝까지 다 쓴 칸(최상위 "키": 값 짝)만 읽는다. 하나도 없으면 None.

    실측(E4B 클래신정, 2026-12-16): 효능·용법을 쓰고 '먹으면 안 되는 사람'을 쓰다 출력 한도에서 끊겨 칸 전체를 못 읽었음.
    문자열 안의 괄호·쉼표는 세지 않고, 최상위에서 값 하나가 끝난 쉼표 자리까지만 잘라 닫는다.
    """
    depth, in_str, escaped, last_end = 0, False, False, -1
    for i, ch in enumerate(raw):
        if in_str:
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                in_str = False
            continue
        if ch == '"':
            in_str = True
        elif ch in "{[":
            depth += 1
        elif ch in "}]":
            depth -= 1
        elif ch == "," and depth == 1:
            last_end = i
    if last_end < 0:
        return None
    try:
        parsed = json.loads(raw[:last_end] + "}")
    except ValueError:
        return None
    return parsed if isinstance(parsed, dict) and parsed else None


_SHOWN_LABEL = re.compile(r"^- \*\*(.+?)\*\*:", re.MULTILINE)


def _log_overview(prefix: str, raw: str, fields: dict | None, reply: str | None, partial: bool = False) -> None:
    """(2026-12-16 시험) 항목별 정리에서 AI가 칸마다 쓴 원문과, 규칙이 남긴 칸·뺀 칸을 백엔드 로그에 남긴다.

    화면에는 남은 칸만 보여서 얼마나 잘렸는지 알 수 없어 비교용으로 둔다. 비교가 끝나면 지운다.
    """
    tag = f"[항목별 정리 시험] {prefix}".rstrip()
    if not fields:
        # JSON을 못 읽음 — 출력 한도에서 잘렸거나(몰래 생각했으면 글자가 거의 없음) 형식이 깨짐
        logger.info("%s 실패: 칸을 읽지 못함 (받은 글자 %d자) 앞부분: %r", tag, len(raw), raw[:500])
        return
    shown = set(_SHOWN_LABEL.findall(reply or ""))
    for key, label in OVERVIEW_LABELS.items():
        value = fields.get(key)
        if not value:
            logger.info("%s %s: (AI가 비움)", tag, label)
            continue
        logger.info("%s %s: %s | AI 원문: %r", tag, label, "남음" if label in shown else "뺌", value)
    if partial:
        logger.info("%s 출력 한도에서 끊겨 다 쓴 칸만 씀: %s", tag, ", ".join(OVERVIEW_LABELS.get(k, k) for k in fields))
    logger.info("%s 결과: %s (받은 글자 %d자)", tag, "목록으로 답함" if reply else "확인된 칸이 2개 미만 → 글로 답함", len(raw))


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

"""항목별 정리: 칸을 줄로 만들고(compose_overview), 항목별 정리 답을 요약한다."""

import re

from app.rules.chat_guard.text import _has_batchim
from app.rules.chat_guard.safety import _SENTENCE_GAP, ungrounded_numbers
from app.rules.chat_guard.tone import PARAGRAPH_GAP
from app.rules.chat_guard.lists import SUMMARY_CONSULT
from app.rules.chat_guard.patient import to_patient_voice
from app.rules.chat_guard.overview_cells import (
    OVERVIEW_LABELS,
    OVERVIEW_LINE,
    OVERVIEW_MIN_LINES,
    PERSON_LIMIT,
    PERSON_MAX,
    SERIOUS_NOTE,
    USAGE_LIMIT,
    USAGE_MAX,
    USAGE_NOTE,
    _AVOID_PART,
    _CAUTION_PART,
    _NOT_PERSON_END,
    _OVERVIEW_GROUPS,
    _SENTENCE_STOP,
    _SERIOUS_PAREN,
    _SERIOUS_WORDS,
    _complete_cut,
    cell_limits,
    _grounded_phrase,
    _interaction_fallback,
    _overview_items,
    _part,
    _person,
    _person_pieces,
    _plain,
    _safe_sentence,
    _terms,
    _ungrounded_amounts,
    _usage,
)


def _overview_line(
    key: str, fields: dict, context: str, plain_context: str, prescription: bool, limits: dict[str, int] | None = None
) -> str | None:
    if key in ("efficacy", "common_side_effects", "serious_side_effects"):
        terms = _terms(fields, key, plain_context, context, limits)
        if key == "common_side_effects":
            # 심한 부작용 칸에 있거나 심한 증상이면 흔한 부작용에서 뺀다 (실측: 쇼크가 두 칸에 모두 들어감)
            serious = set(_terms(fields, "serious_side_effects", plain_context, context, limits))
            serious_parens = " ".join(_SERIOUS_PAREN.findall(plain_context))
            terms = [
                t for t in terms
                if t not in serious and not _SERIOUS_WORDS.search(t) and _plain(t) not in serious_parens
            ]
        if not terms:
            return None
        if key == "efficacy":
            return f"{', '.join(terms[:4])}에 쓰는 약이에요."
        if key == "common_side_effects":
            return f"{', '.join(terms[:6])} 등"
        return f"{', '.join(terms[:4])} 등. {SERIOUS_NOTE}"
    if key == "usage":
        raw = next(iter(_overview_items(fields, key, 1)), "")
        max_len, limit = cell_limits(key, USAGE_MAX, USAGE_LIMIT, limits)
        text, cut = _complete_cut(raw, context, max_len, limit, _SENTENCE_STOP)
        usage = _usage(text, cut)
        if not usage or not re.search(r"\d", usage) or ungrounded_numbers(usage, context):
            return None
        # 설명서를 옮긴다고 말하므로 복용량은 설명서와 같아야 한다
        # (테스트: 설명서는 '1회 112.5 mg을 1일 2회'인데 AI가 쓴 '1회 2정, 1일 3회'가 숫자 검사를 통과해 그대로 나감)
        if _ungrounded_amounts(usage, context):
            return None
        if not _grounded_phrase(usage, plain_context):
            return None
        return f'설명서에는 "{usage}"라고 적혀 있어요. {USAGE_NOTE}'
    if key in ("avoid", "caution"):
        # 먹으면 안 되는 사람은 '투여하지 말 것' 부분에, 조심할 사람은 '신중히 투여' 부분에 있어야 한다
        # (실측: '신중히 투여' 쪽의 황색5호를 두 칸 모두에 넣음)
        part = _plain(_part(_AVOID_PART if key == "avoid" else _CAUTION_PART, context, key))
        if not part:
            return None
        people: list[str] = []
        max_len, limit = cell_limits(key, PERSON_MAX, PERSON_LIMIT, limits)
        items = [_complete_cut(item, context, max_len, limit) for item in _overview_items(fields, key, 3, context)]
        for person in (_person(piece) for item, cut in items for piece in _person_pieces(item, cut)):
            if (
                len(person) >= 2
                and not _NOT_PERSON_END.search(person)
                and person not in people
                and _grounded_phrase(person, part)
                and not ungrounded_numbers(person, context)
                and to_patient_voice(person) is not None
            ):
                people.append(person)
        return ", ".join(people[:6]) if people else None
    limit = {"key_points": 2, "interactions": 2, "special": 3}[key]
    sentences = []
    for item in _overview_items(fields, key, limit, context):
        if not _grounded_phrase(item, plain_context):
            continue
        safe = _safe_sentence(item, context, prescription)
        if safe and safe not in sentences:
            sentences.append(safe)
    if not sentences and key == "interactions":
        return _interaction_fallback(context)
    return " ".join(sentences) if sentences else None


def compose_overview(
    fields: dict | None,
    context: str,
    prescription: bool = False,
    title: str | None = None,
    consult: bool = True,
    limits: dict[str, int] | None = None,
) -> str | None:
    """AI가 채운 칸으로 '- **효능**: …' 목록 줄(markdown)을 만든다. 근거로 확인된 줄이 2개 미만이면 None (글로 답하는 방식으로 돌아간다).

    limits: 칸마다 실제로 건 글자 수 제한(maxLength). 길이를 다 채운 칸은 잘렸다고 보고 원문에서 잇거나 끝 조각을 뺀다.
    비우면 예전 값(TERM_MAX·PERSON_MAX·USAGE_MAX)으로 본다.
    """
    if not fields:
        return None
    plain_context = _plain(context)
    groups: list[str] = []
    count = 0
    for group in _OVERVIEW_GROUPS:
        lines = []
        for key in group:
            line = _overview_line(key, fields, context, plain_context, prescription, limits)
            if line:
                lines.append(f"- **{OVERVIEW_LABELS[key]}**: {line}")
        count += len(lines)
        if lines:
            groups.append("\n".join(lines))
    if count < OVERVIEW_MIN_LINES:
        return None
    parts = ([title] if title else []) + groups + ([SUMMARY_CONSULT] if consult else [])
    return PARAGRAPH_GAP.join(parts)


def is_overview_reply(reply: str) -> bool:
    return len(OVERVIEW_LINE.findall(reply)) >= OVERVIEW_MIN_LINES


# 항목별 정리 답변의 요약: 줄마다 핵심만 한 문장으로, 문단을 나눠 2~8문단
_SUMMARY_FROM_LINE = {
    "효능": lambda v: v,
    "흔한 부작용": lambda v: f"흔한 부작용은 {_first_items(v, 3)} 등이에요.",
    "드물지만 심한 부작용": lambda v: f"드물게 {_first_items(v, 2)} 같은 심한 부작용이 있을 수 있어요.",
    "먹으면 안 되는 사람": lambda v: f"{_first_items(v, 1)}{_topic_josa(_first_items(v, 1))} 먹으면 안 돼요.",
    "꼭 알아 둘 것": lambda v: _first_sentence(v),
    "같이 먹을 때 주의": lambda v: _first_sentence(v),
}


def _first_items(value: str, n: int) -> str:
    value = re.split(r"\s등[.\s]|\s등$", value)[0]
    return ", ".join([x.strip() for x in value.split(",") if x.strip()][:n])


def _first_sentence(value: str) -> str:
    return _SENTENCE_GAP.split(value)[0].strip()


def _topic_josa(word: str) -> str:
    return "은" if word and "가" <= word[-1] <= "힣" and _has_batchim(word[-1]) else "는"


# 여러 약 답변에서 약마다 붙인 머리줄 ('[타이레놀]')
_DRUG_HEAD = re.compile(r"^\[(.+?)\]$", re.MULTILINE)
SUMMARY_MULTI_LINES = 3


def _summary_sentences(block: str) -> list[str]:
    lines = dict(OVERVIEW_LINE.findall(block))
    return [s for label, make in _SUMMARY_FROM_LINE.items() if lines.get(label) and (s := make(lines[label]))]


def summarize_overview(reply: str) -> str | None:
    """항목별 정리 답변을 줄마다 한 문장으로 줄인다 (효능·흔한 부작용·심한 부작용·먹으면 안 되는 사람·꼭 알 것·상호작용).

    문단마다 한 문장, 2~8문단. 여러 약 답변이면 약마다 한 문단(핵심 3문장).
    """
    pieces = _DRUG_HEAD.split(reply)
    if len(pieces) > 1:
        out = []
        for name, block in zip(pieces[1::2], pieces[2::2]):
            sentences = _summary_sentences(block)[:SUMMARY_MULTI_LINES]
            if sentences:
                out.append(f"[{name}]\n" + " ".join(sentences))
    else:
        out = _summary_sentences(reply)[:7]
    if not out:
        return None
    return PARAGRAPH_GAP.join([*out, SUMMARY_CONSULT])

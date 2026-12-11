"""AI 답을 받아 문장 단위로 검사해 흘려 보내고(스트리밍), 최종 답을 다듬고 안전 검사한다."""

import re
from itertools import chain
from collections.abc import Generator, Iterator, Sequence

from app.providers.llm.base import ChatTurn, LLMProvider
from app.rules.chat_guard import (
    cut_fabricated_turns,
    drop_contradicting_no_info,
    drop_leading_join,
    is_fabricated_turn,
    strip_tool_echo,
    is_instruction_echo,
    soften_ungrounded_bans,
    SAFETY_NOTE,
    claims_no_side_effects,
    no_info_note,
    flatten_markdown,
    soften_endings,
    DOSE_NOTE,
    drop_dose_advice,
    drop_overconfident,
    is_dose_advice,
    has_overconfident_claim,
    CLINICIAN_NOTE,
    ParagraphBreaker,
    paragraphize,
    patient_voice,
    no_self_stop,
    no_self_stop_all,
    shorten_answer_list,
    shorten_answer_lists,
    to_patient_voice,
    ungrounded_numbers,
    UNVERIFIED_NOTE,
    drop_ungrounded_lists,
    trim_ungrounded_list,
)
from app.schemas.chat import ChatEvent, ChatResponse
from app.services.chat_tools import TOOLS
from app.services.chat.plan import _Step, _staged

def _deltas(text: str) -> Iterator[ChatEvent]:
    """완성된 답변을 문단마다 delta로 보낸다 (화면은 받은 글을 타자 효과로 보여 줌)."""
    for i, paragraph in enumerate(text.split("\n\n")):
        yield ChatEvent(type="delta", text=("\n\n" if i else "") + paragraph)


def _answer_context(done: list[_Step]) -> str:
    return "\n\n".join(f"[{TOOLS[s.action].label}]\n{s.result.observation}" for s in done if s.result.observation)


# 문장 끝: 마침표·물음표·느낌표 뒤 공백, 또는 줄바꿈 ('300.0mg'처럼 마침표 뒤에 숫자가 오면 문장 끝이 아니다)
_SENTENCE_END = re.compile(r"(?<=[.!?。])[ \t]+|\n+")
# 목록 기호만 남은 조각 ('1.', '*')
_BARE_MARK = re.compile(r"^\s*(?:[*\-•]|\d+[.)])?\s*$")
# AI가 같은 문장을 이만큼 되풀이하면 출력을 그만 받는다 (실측: MedGemma가 같은 문장을 출력 한도까지 반복)
_REPEAT_STOP = 2
# 끝맺은 문장 끝 ('…요.', '…다.', '…요?' 또는 마침표·물음표·느낌표)
_FINISHED = re.compile(r"[.!?。)）\"'”’]\s*$|[요다]\s*$")
# 목록 항목('- 두통', '1. 출혈')은 마침표 없이 끝나도 잘린 조각이 아니다
_LIST_ITEM = re.compile(r"^\s*(?:[*\-•]|\d+[.)])\s")


# 약 이름 없이 프롬프트 문구만 베낀 문장 — 어느 약 이야기인지 없고 앞의 경고와 모순된다
# (실측: '…강력한 저해제와 함께 복용하면 안 돼요. 확인된 경고가 없어요.')
_BARE_NO_WARNING = re.compile(r"^확인된\s*경고가\s*없(?:다|어요|습니다)[.!]?$")


def _filler(part: str) -> bool:
    # 프롬프트 예시 문구만 남은 문장, 지시문을 답으로 옮겨 적은 문장 (스트리밍·최종 답 모두 뺀다)
    return bool(_BARE_NO_WARNING.match(part.strip())) or is_instruction_echo(part)


def _unfinished(part: str) -> bool:
    return not _FINISHED.search(part) and not _LIST_ITEM.match(part)


def tidy_reply(raw: str) -> str:
    """AI 답 원문에서 지어낸 사용자 말 이후, 되풀이된 문장, 출력 한도에서 잘린 마지막 조각을 뺀다 (최종 답 검사 전에)."""
    parts = [x.strip() for x in _SENTENCE_END.split(cut_fabricated_turns(raw)) if x and x.strip()]
    out: list[str] = []
    seen: set[str] = set()
    for i, part in enumerate(parts):
        part = strip_tool_echo(part)
        key = re.sub(r"\s+", "", part)
        if not part or key in seen or _filler(part):
            continue
        if i == len(parts) - 1 and out and _unfinished(part):
            continue  # 끝맺지 못한 마지막 조각 ('…와 같은 전신')
        seen.add(key)
        out.append(part)
    return "\n".join(out)


def _stream_reply(
    llm: LLMProvider,
    system: str,
    turns: list[ChatTurn],
    context: str,
    prescription: bool = False,
    names: Sequence[str] = (),
) -> Generator[ChatEvent, None, tuple[str, bool]]:
    """AI 답변을 만들어지는 대로 받아 문장 단위로 검사하고, 통과한 문장만 delta로 내보낸다.

    근거에 없는 숫자가 든 문장이 나오면 그 문장부터는 보내지 않고 멈춘다 (지어낸 용량이 화면에 잠깐이라도 보이지 않도록).
    돌려주는 값: (AI 답변 원문, 숫자 검사로 막혔는지). 최종 답변은 done이 원문 전체를 다시 검사해 확정한다.
    """
    raw = buffer = ""
    seen: set[str] = set()
    repeats = 0
    skipped = False  # 바로 앞 문장을 보내지 않았는지 (그러면 이번 문장 앞의 '다만·하지만'을 뗀다)
    # 문단은 AI의 줄바꿈 대신 규칙이 나눈다 (최종 답변의 paragraphize와 같은 규칙이라 화면이 튀지 않는다)
    breaker = ParagraphBreaker(names)

    def sentences(final: bool) -> Iterator[str]:
        nonlocal buffer
        while m := _SENTENCE_END.search(buffer):
            sentence, buffer = buffer[: m.start()], buffer[m.end() :]
            yield sentence
        if final and buffer.strip():
            sentence, buffer = buffer, ""
            yield sentence

    stream = _staged(llm.chat_stream(system, turns), f"'{names[0]}' 답변 쓰기" if len(names) == 1 else "답변 쓰기")
    try:
        # chain으로 이어 붙인다 (목록으로 만들면 스트림을 끝까지 다 받은 뒤에야 돌게 된다). None = 스트림 끝
        for piece in chain(stream, [None]):
            if piece is not None:
                raw += piece
                buffer += piece
            for sentence in sentences(final=piece is None):
                if is_fabricated_turn(sentence):
                    # AI가 사용자 말을 지어내거나 설명서 원문을 붙여 넣기 시작함 — 그 뒤는 받지 않는다
                    # (같은 문장 안에서 붙여 넣기 앞에 쓴 말은 최종 답(tidy_reply)에 남는다)
                    return tidy_reply(raw), False
                key = re.sub(r"\s+", "", sentence)
                if key in seen:
                    # 되풀이된 문장은 보내지 않고, 계속 되풀이하면 그만 받는다
                    repeats += 1
                    if repeats >= _REPEAT_STOP:
                        return tidy_reply(raw), False
                    continue
                seen.add(key)
                sentence = strip_tool_echo(sentence)  # 도구 이름표는 떼고, 도구 결과를 옮긴 문장은 보내지 않는다
                if not sentence or _filler(sentence) or (piece is None and len(seen) > 1 and _unfinished(sentence)):
                    skipped = True
                    continue  # 출력 한도에서 잘린 마지막 조각
                text = to_patient_voice(shorten_answer_list(soften_endings(flatten_markdown(sentence.strip())))) or ""
                if prescription:
                    text = no_self_stop(text)
                # 의사용 문장(바꿀 수 없는 것), 목록 기호만 남은 조각, '괜찮다·먹어도 된다' 단정 문장, 복용량·횟수를 권하는 문장은 보내지 않는다
                # (최종 답변에서도 빠지고 안내 문장이 붙는다)
                if not text or _BARE_MARK.match(text) or has_overconfident_claim(text) or is_dose_advice(text):
                    skipped = True
                    continue
                if ungrounded_numbers(text, context):
                    return raw, True
                # 근거에 없는 항목은 나열에서 떼고, 떼기 어려우면 문장을 보내지 않는다 (최종 답변에도 같은 규칙, 안내 문장이 붙는다)
                if context:
                    text = trim_ungrounded_list(text, context)
                    if not text:
                        skipped = True
                        continue
                if skipped:
                    text, skipped = drop_leading_join(text), False
                yield ChatEvent(type="delta", text=breaker.gap_before(text) + text)
    finally:
        close = getattr(stream, "close", None)
        if close:
            close()  # 막혀서 일찍 멈추면 AI 서버 스트림도 닫는다
    return tidy_reply(raw), False


def _guard_reply(
    raw: str,
    blocked: bool,
    context: str,
    number_reply: str,
    prescription: bool = False,
    names: Sequence[str] = (),
) -> str:
    """AI 답변을 규칙으로 확정한다 (스트리밍 중 문장 검사와 같은 규칙을 답변 전체에 다시 적용)."""
    # 목록·굵은 글씨로 답하면 이어진 글로, '~습니다'는 '~요'로 바꾼다 (4B가 형식·말투 지시를 자주 어김)
    reply = shorten_answer_lists(soften_endings(flatten_markdown(raw)))
    # 설명서가 '상의하라'고만 한 약을 '함께 먹으면 안 된다'고 말하면 설명서대로 되돌린다 (판정은 규칙)
    reply = soften_ungrounded_bans(reply, context)
    if prescription:
        reply = no_self_stop_all(reply)

    # 숫자 검사 (판정은 규칙이 한다). 근거에 있는 숫자만 허용한다
    if blocked or ungrounded_numbers(reply, context):
        return paragraphize(number_reply)

    notes: list[str] = []
    # 의사용 문장('투여해야 해요')은 사용자에게 하는 말로 바꾸고, 바꿀 수 없으면 뺀다
    reply, dropped_clinician = patient_voice(reply)
    # "괜찮다·안전하다·먹어도 된다" 단정 문장은 빼고 주의 문장을 붙인다
    reply, dropped = drop_overconfident(reply)
    if dropped:
        notes.append(SAFETY_NOTE)
    # 복용량·횟수를 권하는 문장도 뺀다 (출처에 있는 숫자여도 권하지 않는다)
    reply, dropped_dose = drop_dose_advice(reply)
    # 근거에 없는 증상·약을 나열한 문장도 뺀다
    reply, dropped_list = drop_ungrounded_lists(reply, context)
    if dropped_list:
        notes.append(UNVERIFIED_NOTE)
    if dropped_dose:
        notes.append(DOSE_NOTE)
    # 자료에 그 항목이 있는데 '자료에 ○○ 내용이 없어요'라고 덧붙인 문장은 뺀다 (앞에서 말한 내용과 모순)
    reply = drop_contradicting_no_info(reply, context)
    # "부작용이 없습니다"처럼 자료에 없는 것을 '없다'고 말하면 바로잡는 문장을 붙인다
    if claims_no_side_effects(reply):
        notes.append(no_info_note(reply))
    # 의사용 문장을 뺐는데 상담 안내가 하나도 없으면 붙인다
    if dropped_clinician and not notes and not re.search(r"의사|약사", reply):
        notes.append(CLINICIAN_NOTE)
    # 뺄 문장을 다 뺀 뒤 주제별 짧은 문단으로 나누고, 안내 문장은 따로 붙인다
    return "\n\n".join(x for x in [paragraphize(reply, names), *notes] if x)


def _done(response: ChatResponse) -> ChatEvent:
    return ChatEvent(type="done", message="완료", response=response)

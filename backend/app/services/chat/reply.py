"""AI 답을 받아 문장 단위로 검사해 흘려 보내고(스트리밍), 최종 답을 다듬고 안전 검사한다."""

import re
from itertools import chain
from collections.abc import Generator, Iterator, Sequence

from app.providers.llm.base import ChatTurn, LLMProvider
from app.rules.chat_guard import (
    LOOKUP_FAILED_NOTE,
    cut_fabricated_turns,
    drop_leading_join,
    is_fabricated_turn,
    is_fact_echo,
    is_thought_leak,
    SAFETY_NOTE,
    soften_endings,
    DOSE_NOTE,
    has_overconfident_claim,
    CLINICIAN_NOTE,
    ParagraphBreaker,
    paragraphize,
    no_self_stop,
    to_patient_voice,
    ungrounded_numbers,
    UNVERIFIED_NOTE,
    trim_ungrounded_list,
)
from app.schemas.chat import ChatEvent, ChatResponse, NameSuggestion
from app.services.chat_tools import TOOLS
from app.services.chat.plan import loose_rules, _Step, _staged

def _deltas(text: str) -> Iterator[ChatEvent]:
    """완성된 답변을 문단마다 delta로 보낸다 (화면은 받은 글을 타자 효과로 보여 줌)."""
    for i, paragraph in enumerate(text.split("\n\n")):
        yield ChatEvent(type="delta", text=("\n\n" if i else "") + paragraph)


def _answer_context(done: list[_Step]) -> str:
    return "\n\n".join(f"[{TOOLS[s.action].label}]\n{s.result.observation}" for s in done if s.result.observation)


def permit_notice(done: list[_Step]) -> str:
    """답 맨 앞에 규칙이 붙일 안내: 허가가 끝난 약, 또는 식약처가 답하지 않아 공식 자료를 하나도 못 본 경우. 없으면 빈 글."""
    notes = list(dict.fromkeys(n for s in done for n in s.result.notices))
    if not notes and any(s.result.lookup_failed for s in done):
        if not any(s.result.sources or s.result.label_sources for s in done):
            notes = [LOOKUP_FAILED_NOTE]
    return "\n\n".join(notes)


def unsure_suggestions(unsure: Sequence[tuple[str, str]]) -> list[NameSuggestion]:
    """질문한 이름과 비슷하지만 단정할 수 없는 약을 '혹시 이 약?' 버튼으로 (3개까지)."""
    return [NameSuggestion(original=word, name=name) for word, name in unsure[:3]]


def with_notice(notice: str, reply: str) -> str:
    return "\n\n".join(x for x in (notice, reply) if x)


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


def _plain_keys(names: Sequence[str]) -> list[str]:
    return [re.sub(r"\s+", "", n) for n in names if len(re.sub(r"\s+", "", n)) >= 2]


def _own_note(part: str) -> bool:
    """규칙이 붙이는 안내 문장을 AI가 옮겨 적은 것 (대화 기록의 앞 답에서 베낌 — 끝에서 같은 안내가 또 붙는다).

    실측 LFM3: 앞 답의 '찾은 자료에서 확인되지 않은 내용은 뺐어요.'를 답 첫 문단에 쓰고 끝에 같은 안내가 또 붙음.
    """
    text = re.sub(r"[\s※]+", " ", part).strip()
    notes = (SAFETY_NOTE, DOSE_NOTE, CLINICIAN_NOTE, UNVERIFIED_NOTE)
    return len(text) >= 12 and any(text in re.sub(r"[\s※]+", " ", n) for n in notes)


# 목록 항목 기호 ('- ', '* ', '• ', '1. ', '2) ') — 기호를 떼고 항목인지 알려 준다
_ITEM_MARK = re.compile(r"^(?:[*\-•]|\d+[.)])\s+(?=\S)")


def _list_item(sentence: str) -> tuple[str, bool]:
    m = _ITEM_MARK.match(sentence)
    return (sentence[m.end() :], True) if m else (sentence, False)


def _filler(part: str) -> bool:
    # 프롬프트 예시 문구만 남은 문장, 지시문을 답으로 옮겨 적은 문장, 규칙 안내를 베낀 문장 (스트리밍·최종 답 모두 뺀다)
    # (2026-12-16) 지시문을 옮겨 적은 문장(is_instruction_echo)은 더 빼지 않는다 — 규칙 줄이기
    return bool(_BARE_NO_WARNING.match(part.strip())) or _own_note(part)


def _unfinished(part: str) -> bool:
    return not _FINISHED.search(part) and not _LIST_ITEM.match(part)


def tidy_reply(raw: str) -> str:
    """AI 답 원문에서 지어낸 사용자 말 이후, 되풀이된 문장, 출력 한도에서 잘린 마지막 조각을 뺀다 (최종 답 검사 전에)."""
    parts = [x.strip() for x in _SENTENCE_END.split(raw if loose_rules() else cut_fabricated_turns(raw)) if x and x.strip()]
    out: list[str] = []
    seen: set[str] = set()
    for i, part in enumerate(parts):
        key = re.sub(r"\s+", "", part)
        if not part or key in seen or _filler(part):
            continue
        if i == len(parts) - 1 and out and _unfinished(part):
            continue  # 끝맺지 못한 마지막 조각 ('…와 같은 전신')
        seen.add(key)
        out.append(part)
    return "\n".join(out)


def _efficacy_keys(efficacies: Sequence[str]) -> list[str]:
    """내 약 목록 효능에서 옮겨 적었는지 볼 조각 (쉼표·쌍점으로 나눈 4글자 이상 조각의 앞 6글자, 띄어쓰기 무시)."""
    keys = []
    for eff in efficacies:
        for part in re.split(r"[,:·ㆍ\-]|및", eff):
            part = re.sub(r"\s+|…", "", part)
            if len(part) >= 4:
                keys.append(part[:6])
    return list(dict.fromkeys(keys))


# 근거 없는 숫자가 든 문장을 뺐을 때 답 끝에 붙이는 안내 (정식 방식)
NUMBER_DROPPED_NOTE = "확인되지 않은 숫자가 든 문장은 뺐어요. 복용량은 설명서나 약사에게 확인하세요."

def _stream_reply(
    llm: LLMProvider,
    system: str,
    turns: list[ChatTurn],
    context: str,
    prescription: bool = False,
    names: Sequence[str] = (),
    records: bool = False,
    record_names: Sequence[str] = (),
    record_efficacies: Sequence[str] = (),
    think: bool = True,
    check_numbers: bool = True,
) -> Generator[ChatEvent, None, tuple[str, bool]]:
    """AI 답변을 만들어지는 대로 받아 문장 단위로 검사하고, 통과한 문장만 delta로 내보낸다.

    모델에 생각 예산(models.jsonc think_budget)이 있고 think면 답 앞의 생각 조각을 reasoning으로 그대로 내보낸다
    (화면은 'N초 동안 생각함'으로 접어 보여 줌). 생각 글은 답이 아니라 안전 검사·최종 답에 넣지 않는다.

    근거에 없는 숫자가 든 문장이 나오면 그 문장부터는 보내지 않고 멈춘다 (지어낸 용량이 화면에 잠깐이라도 보이지 않도록).
    돌려주는 값: (화면에 보낸 글, 숫자 검사로 막혔는지, 보내지 않은 문장의 이유). 보낸 글이 그대로 최종 답이 된다 —
    예전엔 끝난 뒤 원문 전체를 다시 검사했는데, 문장을 다르게 나눠 검사하면 화면에 보인 문장이 끝에서 사라졌다
    (실측: 목록 줄은 하나씩 통과했는데 끝에서 한 문장으로 붙어 나열 검사에 통째로 빠짐 — '말하다가 잘림').
    숫자 검사에 막히면 첫 값은 AI 원문이다. check_numbers=False면 숫자 검사를 하지 않는다(잡담 답, 2026-12-16).
    """
    efficacy_keys = _efficacy_keys(record_efficacies)
    raw = buffer = ""
    # 화면에 보낸 글(사이 글자 포함) — 이것이 그대로 최종 답이 된다 (보인 문장이 끝에서 사라지지 않게)
    sent: list[str] = []
    # 보내지 않은 문장의 이유 — 최종 답 아래 안내 문장을 정한다 (safety·dose·list·clinician)
    flags: set[str] = set()
    seen: set[str] = set()
    repeats = 0
    pending_item = prev_item = False  # 번호만 따로 온 목록 항목 / 바로 앞에 보낸 것이 목록 항목인지
    skipped = False  # 바로 앞 문장을 보내지 않았는지 (그러면 이번 문장 앞의 '다만·하지만'을 뗀다)
    in_fact = False  # 도구 사실 줄('[질문 분류: …] …')을 옮겨 적는 중인지 — 그 줄이 끝날 때까지 보내지 않는다
    # 문단은 AI의 줄바꿈 대신 규칙이 나눈다 (최종 답변의 paragraphize와 같은 규칙이라 화면이 튀지 않는다)
    breaker = ParagraphBreaker(names)

    new_line = True  # 다음 문장 앞에 줄바꿈이 있었는지 (같은 줄이면 목록 항목에 이어 붙인다)

    def sentences(final: bool) -> Iterator[tuple[str, bool]]:
        nonlocal buffer, new_line
        while m := _SENTENCE_END.search(buffer):
            sentence, buffer = buffer[: m.start()], buffer[m.end() :]
            before, new_line = new_line, "\n" in m.group()
            yield sentence, before
        if final and buffer.strip():
            sentence, buffer = buffer, ""
            yield sentence, new_line

    stream = _staged(llm.chat_stream_parts(system, turns, think), f"'{names[0]}' 답변 쓰기" if len(names) == 1 else "답변 쓰기")
    try:
        # chain으로 이어 붙인다 (목록으로 만들면 스트림을 끝까지 다 받은 뒤에야 돌게 된다). None = 스트림 끝
        for part in chain(stream, [None]):
            if part is not None and part[0] == "reasoning":
                yield ChatEvent(type="reasoning", text=part[1])
                continue
            piece = part[1] if part is not None else None
            if piece is not None:
                raw += piece
                buffer += piece
            for sentence, on_new_line in sentences(final=piece is None):
                if not loose_rules() and is_fabricated_turn(sentence):
                    # AI가 사용자 말을 지어내거나 설명서 원문을 붙여 넣기 시작함 — 그 뒤는 받지 않는다
                    return "".join(sent), False, flags
                if sent and is_thought_leak(sentence):
                    # 한국어 답 뒤에 영어 생각이 새어 나옴 — 그 뒤는 받지 않는다 (안전망, 두 모드 모두)
                    return "".join(sent), False, flags
                # 도구 사실 줄을 옮겨 적은 것은 보내지 않는다 (두 모드 모두, 2026-12-29)
                # (실측 chat-1250: 음식 질문 답이 '[오늘] …'·'[질문 분류: 음식·생활] …' 두 줄뿐)
                if is_fact_echo(sentence) or (in_fact and not on_new_line):
                    in_fact = skipped = True
                    continue
                in_fact = False
                key = re.sub(r"\s+", "", sentence)
                # (실험 브랜치) 겉모양은 AI에게 맡긴다 — 되풀이 문장도 빼지 않는다 (출력 한도가 끝을 정한다)
                if key in seen and not loose_rules():
                    # 되풀이된 문장은 보내지 않고, 계속 되풀이하면 그만 받는다
                    repeats += 1
                    if repeats >= _REPEAT_STOP:
                        return "".join(sent), False, flags
                    continue
                seen.add(key)
                # 내 약 목록(이름·효능)은 답 아래에 규칙이 붙이므로 AI가 약 이름을 옮겨 적은 문장은 보내지 않는다 (목록이 두 번 보임)
                # (실측 4B: '옮겨 적지 않는다'를 어기고 '타론캡슐: 급성 경련성 동통.'처럼 약마다 한 문장씩 다시 씀)
                # (실험 브랜치, 2026-12-17) 지우지 않는다 — 이름·효능을 지우면 '[날짜] 위궤양'·'특히,'처럼 깨진 조각이 남아 오히려 틀린 정보가 됨
                if not loose_rules() and record_names and any(n in re.sub(r"\s+", "", sentence) for n in _plain_keys(record_names)):
                    continue
                # 효능을 옮겨 적은 문장도 같은 이유로 보내지 않는다
                # (실측: 4B·E4B·LFM3 모두 '6월 13일에는 급성 경련성 동통, 위궤양 … 약을 드셨어요'처럼 목록의 효능을 그대로 나열)
                if not loose_rules() and efficacy_keys and any(k in re.sub(r"\s+", "", sentence) for k in efficacy_keys):
                    continue
                if not sentence or _filler(sentence) or (piece is None and len(seen) > 1 and _unfinished(sentence)):
                    skipped = True
                    continue  # 출력 한도에서 잘린 마지막 조각
                # (2026-12-16 규칙 줄이기) 목록·굵은 글씨는 그대로 두고(화면이 그려 줌), 나열을 5개로 자르지 않고,
                # 의사용 말은 바꿀 수 있으면 바꾸되 못 바꿔도 문장을 지우지 않는다
                # (실험 브랜치) 말투(해요체)도 AI가 쓴 그대로 둔다
                plain, item = _list_item(sentence.strip() if loose_rules() else soften_endings(sentence.strip()))
                text = to_patient_voice(plain) or plain
                # (2026-12-18) 실험 모드는 지시문(answer_head 9번)에 맡긴다 — 조건이 붙은 중단 문장이 어색하게 바뀌었음
                if prescription and not loose_rules():
                    text = no_self_stop(text)
                # 의사용 문장(바꿀 수 없는 것), 목록 기호만 남은 조각, '괜찮다·먹어도 된다' 단정 문장, 복용량·횟수를 권하는 문장은 보내지 않는다
                # (최종 답 아래에 안내 문장이 붙는다)
                if not text or _BARE_MARK.match(text):
                    # '1. 출혈'은 '1.' 뒤에서 문장이 나뉘어 번호만 따로 온다 — 다음 조각을 목록 항목으로 본다
                    pending_item = bool(text and re.match(r"^\s*\d+[.)]\s*$", text))
                    skipped = True
                    continue
                item, pending_item = item or pending_item, False
                # 근거에 없는 숫자가 있으면 그 문장부터 멈추고 답 전체를 막는다 (권유 문장이어도 먼저 본다)
                # (2026-12-22, 정식 방식) 답 전체를 막지 않고 그 문장만 빼고 이어 간다 — 끝에 안내 한 줄
                # (실측: '팔에 빨간 게 올라왔어'의 답이 숫자 한 문장 때문에 통째로 사라졌음)
                if check_numbers and ungrounded_numbers(text, context):
                    if not loose_rules():
                        return raw, True, flags
                    flags.add("number")
                    skipped = True
                    continue
                # (2026-12-16 규칙 줄이기) 복용량 권유 문장 빼기(is_dose_advice)는 부르지 않는다 —
                # 설명서에 적힌 복용량('성인 1일 권장량은 10mg')은 그대로 보여 준다. 근거에 없는 숫자는 위에서 막힌다
                if has_overconfident_claim(text):
                    flags.add("safety")
                    skipped = True
                    continue
                # 근거에 없는 항목은 나열에서 떼고, 떼기 어려우면 문장을 보내지 않는다 (안내 문장이 붙는다)
                if context and not loose_rules():
                    trimmed = trim_ungrounded_list(text, context)
                    if trimmed != text:
                        flags.add("list")
                    text = trimmed
                    if not text:
                        skipped = True
                        continue
                if skipped:
                    text, skipped = drop_leading_join(text), False
                # 목록 항목은 줄을 바꿔 '- '로, 제목('## ')과 목록 다음 문장은 문단을 띄운다 (그 밖은 문단 나누기 규칙)
                joined = False
                if item:
                    delta = ("\n- " if sent else "- ") + text
                elif loose_rules() and sent and prev_item and not on_new_line:
                    # (실험 브랜치) 목록 항목과 같은 줄에 이어 쓴 문장은 그 항목 끝에 붙인다
                    # (실측 4B: '- **용법**: …복용해요. 1일 최대 8정…'의 둘째 문장이 문단으로 떨어져 목록이 끊김)
                    delta, joined = " " + text, True
                elif sent and (prev_item or text.startswith("#")):
                    delta = "\n\n" + text
                elif loose_rules():
                    # (실험 브랜치) 문단은 규칙이 나누지 않고 AI가 줄을 바꾼 자리에서만 나눈다
                    delta = (("\n\n" if on_new_line else " ") if sent else "") + text
                else:
                    delta = breaker.gap_before(text) + text
                prev_item = item or joined
                sent.append(delta)
                yield ChatEvent(type="delta", text=delta)
    finally:
        close = getattr(stream, "close", None)
        if close:
            close()  # 막혀서 일찍 멈추면 AI 서버 스트림도 닫는다
    if "number" in flags:
        if not sent:
            # 보낸 문장이 하나도 없으면 예전처럼 막는다 (호출하는 쪽이 정해진 안내로 바꾼다)
            return raw, True, flags
        sent.append("\n\n" + NUMBER_DROPPED_NOTE)
        yield ChatEvent(type="delta", text="\n\n" + NUMBER_DROPPED_NOTE)
    return "".join(sent), False, flags


def _guard_reply(
    text: str,
    blocked: bool,
    context: str,
    number_reply: str,
    prescription: bool = False,
    names: Sequence[str] = (),
    flags: set[str] | frozenset[str] = frozenset(),
) -> str:
    """스트리밍에서 보낸 글로 최종 답을 확정한다. 문장은 빼지 않고 안내 문장만 덧붙인다.

    문장마다의 안전 검사(숫자·단정·복용량 권유·의사용 문장·근거 없는 나열 등)는 _stream_reply가 이미 했다.
    숫자 검사에 막혔으면 답 전체를 정해진 안내로 바꾼다 (근거 없는 복용량은 보이면 안 된다).
    """
    if blocked:
        return paragraphize(number_reply)
    if loose_rules():
        return text.strip()  # (실험) ※ 고정 안내는 붙이지 않는다
    notes: list[str] = []
    if "safety" in flags:
        notes.append(SAFETY_NOTE)
    if "list" in flags:
        notes.append(UNVERIFIED_NOTE)
    if "dose" in flags:
        notes.append(DOSE_NOTE)
    # 의사용 문장을 뺐는데 상담 안내가 하나도 없으면 붙인다
    if "clinician" in flags and not notes and not re.search(r"의사|약사", text):
        notes.append(CLINICIAN_NOTE)
    return "\n\n".join(x for x in [text.strip(), *notes] if x)


def _done(response: ChatResponse) -> ChatEvent:
    return ChatEvent(type="done", message="완료", response=response)

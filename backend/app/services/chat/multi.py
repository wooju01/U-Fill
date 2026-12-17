"""여러 약 질문: 질문에서 약 이름 뽑기, 약마다 따로 찾고 따로 쓰기."""

import re
from collections.abc import Iterator
from dataclasses import replace

from app.core.exceptions import error_stage
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import ChatTurn, LLMProvider
from app.prompts.base import ChatPrompts
from app.rules.chat_guard import (
    NO_SOURCE_REPLY,
    UNGROUNDED_REPLY,
    WEB_NUMBER_REPLY,
    SUGGEST_REPLY,
    CLINICIAN_NOTE,
    DOSE_NOTE,
    SAFETY_NOTE,
    UNVERIFIED_NOTE,
    missing_drug_note,
    topics_not_found_reply,
)
from app.schemas.chat import AgentStep, ChatEvent, ChatResponse, ChatSource, LabelSource, NameSuggestion, WebSource
from app.services.chat_tools import ANSWER, TOOLS, ToolContext, missing_topics, run_tool
from app.services.chat_tools.labels import NARCOTIC_MARK
from app.services.chat.plan import loose_rules, OFF_TOPIC, _Step, _answer_length, decide, is_overview
from app.services.chat.reply import _deltas, _done, _guard_reply, _stream_reply, permit_notice, unsure_suggestions, with_notice
from app.services.chat.overview import _overview_reply, _overview_title

# ---------- 글자로 친 여러 약 질문에서 약 이름 뽑기 ----------

_EXTRACT_SCHEMA = {
    "type": "object",
    "properties": {"drugs": {"type": "array", "items": {"type": "string", "maxLength": 40}, "maxItems": 6}},
    "required": ["drugs"],
}
# 병용·음식·내 약·날짜별 기록 질문은 여러 약이 나와도 그 도구가 맡는다 ('타이레놀이랑 와파린 같이 먹어도 돼?' → 병용 확인)
_SEVERAL_SKIP_HINTS = {"check_interactions", "get_my_records", "find_drugs_by_symptom"}
_JOINER_END = re.compile(r"(이랑|랑|하고|이나)$")


def _may_ask_several(own_words: list[str], hints: list[str]) -> bool:
    """여러 약을 물었을 수 있는 질문인지 (AI에게 약 이름을 뽑게 할지). 약 이름 같은 낱말이 하나면 묻지 않는다."""
    return len(own_words) >= 2 and not (_SEVERAL_SKIP_HINTS & set(hints))


def extract_drug_names(llm: LLMProvider, prompts: ChatPrompts, question: str) -> list[str]:
    """AI가 질문에서 뽑은 약 이름 중 질문에 실제로 적힌 것만 (AI가 지어낸 이름은 버린다)."""
    with error_stage("약 이름 뽑기"):
        fields = llm.chat_json(prompts.extract, [ChatTurn("user", question)], _EXTRACT_SCHEMA) or {}
    drugs = fields.get("drugs")
    if not isinstance(drugs, list):
        return []
    plain_question = re.sub(r"\s+", "", question)
    names: list[str] = []
    for drug in drugs:
        name = _JOINER_END.sub("", str(drug).strip(" ,.'\""))
        if len(name) >= 2 and re.sub(r"\s+", "", name) in plain_question and name not in names:
            names.append(name)
    # '타이레놀'과 '타이레놀정'처럼 겹치면 긴 이름만 남긴다
    return [n for n in names if not any(n != m and n in m for m in names)]


# ---------- 여러 약 질문 (사진에서 고른 약 이름들) ----------

MULTI_CONSULT = "자세한 건 의사나 약사와 상담하세요."
# 약마다 답할 때 붙은 상담 안내는 빼고 맨 끝에 한 번만 붙인다.
# AI가 앞에 말을 덧붙여도 ('약을 복용하기 전에는 반드시 …') 잡히게, 의사·약사 + 상담·상의·문의가 든
# 권유 문장(…주세요/…하세요)은 위치와 상관없이 뺀다. '…에게 알리세요'처럼 알리라는 말은 남긴다
_CONSULT_ONLY = re.compile(r"^(?=[^.]*?(?:의사|약사))(?=[^.]*?(?:상담|상의|문의)).*?(?:주세요|하세요|드립니다|바랍니다|따르세요)\.?$")


def _without_consult(part: str) -> str:
    paragraphs = [p for p in part.split("\n\n") if p.strip() and p.strip() != CLINICIAN_NOTE]
    out = []
    for p in paragraphs:
        sentences = [x for x in re.split(r"(?<=[.!?])\s+", p.strip()) if not _CONSULT_ONLY.match(x)]
        if sentences:
            out.append(" ".join(sentences))
    return "\n\n".join(out)


# 약마다 _guard_reply가 붙이는 안내 (SAFETY·복용량·확인 문구). 약마다 붙이면 같은 말이 되풀이되니
# 빼 두었다가 맨 끝에 한 번만 붙인다. 순서는 한 약 답과 같다
_PART_NOTES = (SAFETY_NOTE, UNVERIFIED_NOTE, DOSE_NOTE)


def _without_part_notes(part: str) -> tuple[str, list[str]]:
    """안내 문구를 뺀 본문과 뺀 안내 목록. 안내가 문단 전체가 아니어도 지운다."""
    found = []
    for note in _PART_NOTES:
        if note in part:
            part = part.replace(note, "")
            found.append(note)
    part = "\n\n".join(p.strip() for p in part.split("\n\n") if p.strip())
    return part, found

# 약 하나를 찾을 때 AI가 내는 최대 계획 수 (고정 순서가 아니라 AI가 다음 행동을 정한다)
_DRUG_MAX_STEPS = 3


def _drug_turns(turns: list[ChatTurn], question: str, name: str) -> list[ChatTurn]:
    """이 약에만 대한 질문으로 바꿔 AI가 다른 약으로 새지 않게 한다."""
    return [*turns[:-1], ChatTurn("user", f"{question}\n(이 중 '{name}'에 대해서만 답해 줘)")]


def _search_one_drug(
    llm: LLMProvider,
    prompts: ChatPrompts,
    base_ctx: ToolContext,
    turns: list[ChatTurn],
    question: str,
    name: str,
    vector: list[float],
    hints: list[str],
) -> Iterator[ChatEvent]:
    """약 하나 찾기: AI가 매 단계 다음 행동을 정한다 (찾으면 바로 답해도 되고, 더 찾아도 된다).

    고정 순서(우리 약 → 식약처 → 백과사전)가 아니라 AI가 고르고, 규칙은 AI가 막혔을 때만 나선다
    (decide 안의 rule_next — 한 약 질문과 같은 방식). 끝난 약의 단계 목록을 돌려준다.
    """
    ctx = replace(base_ctx, search_text=name, query_vector=vector, question=name, last_question=question)
    drug_turns = _drug_turns(turns, question, name)
    done: list[_Step] = []
    for _ in range(_DRUG_MAX_STEPS):
        yield ChatEvent(type="thinking", message="다음에 할 일을 생각하는 중")
        action, query, thought, by_rule = yield from decide(llm, prompts, drug_turns, done, hints, name)
        if action == ANSWER or action == OFF_TOPIC:
            break
        label = TOOLS[action].label
        step = AgentStep(thought=thought, tool=label, query=query, found=False, by_rule=by_rule, anchor=name)
        yield ChatEvent(type="tool", message=f"{label} 찾는 중", step=step)
        result = run_tool(action, replace(ctx, search_text=query))
        done.append(_Step(action, query, query, thought, by_rule, result))
        found = bool(result.observation)
        yield ChatEvent(
            type="tool_done",
            message=f"{label}: {'찾음' if found else '결과 없음'}",
            step=step.model_copy(update={"query": query, "found": found}),
        )
    return done


def _multi_drug_events(
    embedder: EmbeddingProvider,
    llm: LLMProvider,
    prompts: ChatPrompts,
    base_ctx: ToolContext,
    turns: list[ChatTurn],
    question: str,
    names: list[str],
    hints: list[str],
) -> Iterator[ChatEvent]:
    # 약마다 하나씩 찾고 바로 그 약 답을 쓴다. 찾기는 AI가 매 단계 정한다 (묶음 한꺼번에 찾기는 없앰).
    # 답은 약마다 따로 쓴다 (한 번에 쓰면 짧아지거나 다른 약 자료가 섞임 — 실측).
    # 약 이름이 아닌 질문(잡담·증상·내 정보 등)은 여기 오기 전에 걸러진다
    yield ChatEvent(type="status", message=f"약 {len(names)}개를 하나씩 찾는 중")
    with error_stage("약 이름 이해(임베딩)"):
        vectors = embedder.embed(names)
    steps: list[AgentStep] = []
    tools_used: list[str] = []
    sources: list[ChatSource] = []
    label_sources: list[LabelSource] = []
    web_sources: list[WebSource] = []
    parts: list[str] = []
    shared_notes: list[str] = []
    any_found = False
    unsure: list[tuple[str, str]] = []  # 못 찾은 약과 이름이 비슷한 약
    for i, name in enumerate(names):
        if i:
            yield ChatEvent(type="delta", text="\n\n")
        yield ChatEvent(type="status", message=f"'{name}' 찾는 중 ({i + 1}/{len(names)})")
        seen = len(base_ctx.unsure)
        done: list[_Step] = yield from _search_one_drug(llm, prompts, base_ctx, turns, question, name, vectors[i], hints)
        for s in done:
            steps.append(AgentStep(thought=s.thought, tool=TOOLS[s.action].label, query=s.query, found=bool(s.result.observation), by_rule=s.by_rule, anchor=name))
            tools_used.append(TOOLS[s.action].label)
            sources.extend(s.result.sources)
            label_sources.extend(s.result.label_sources)
            web_sources.extend(s.result.web_sources)
        steps_n = [s for s in done if s.result.observation]
        # 허가가 끝난 약이면(또는 식약처가 답하지 않았으면) 그 약 답 앞에 규칙이 알린다
        notice = permit_notice(done)
        if notice:
            yield ChatEvent(type="delta", text=notice + "\n\n")
        if steps_n:
            any_found = True
        else:
            # 자료가 없는 약은 AI를 부르지 않는다
            unsure += base_ctx.unsure[seen:]
            note = missing_drug_note(name)
            yield ChatEvent(type="delta", text=note)
            parts.append(with_notice(notice, note))
            continue
        context = "\n\n".join(f"[{TOOLS[s.action].label}]\n{s.result.observation}" for s in steps_n)
        # 물은 항목(부작용 등)이 그 약 자료에 아예 없으면 AI를 부르지 않는다 (지어내지 않도록)
        lacking = [] if loose_rules() else missing_topics(question, context)
        if lacking:
            note = topics_not_found_reply(lacking, name)
            yield ChatEvent(type="delta", text=note)
            parts.append(with_notice(notice, note))
            continue
        yield ChatEvent(type="answering", message=f"'{name}' 답변을 쓰는 중 ({i + 1}/{len(names)})")
        from_web = any(s.result.from_web for s in steps_n)
        prescription = any(s.result.prescription for s in steps_n)
        # 글로 쓰는 답은 머리줄을 붙이지 않는다 — 이름은 AI가 알아서 쓴다.
        # 항목별 정리는 칸만 나와 어느 약인지 안 보여서 혼자 물을 때처럼 '**이름** — 출처에 적힌 내용을 정리했어요.'를 붙인다 (2026-12-16)
        if not loose_rules() and is_overview(question) and not from_web:
            ids = {src.product_name: src.drug_id for s in steps_n for src in s.result.sources if getattr(src, "kind", "") == "human"}
            title = _overview_title(context, ids) or f"**{name}** — 찾은 자료에 적힌 내용을 정리했어요."
            part = yield from _overview_reply(
                llm, prompts, context, prescription, title=title, consult=False, prefix=f"'{name}' "
            )
            if part:
                yield from _deltas(part)
                parts.append(with_notice(notice, part))
                continue
        system = prompts.answer(context, _answer_length(prompts, question, one_of_many=True), from_web, narcotic=NARCOTIC_MARK in context)
        system += prompts.multi_one.format(name=name)
        turn = ChatTurn("user", f"{question}\n(이 중 '{name}'에 대해서만 답해 줘)")
        text, blocked, flags = yield from _stream_reply(
            llm, system, [*turns[:-1], turn], context, prescription, (name,),
        )
        part = _guard_reply(text, blocked, context, WEB_NUMBER_REPLY if from_web else UNGROUNDED_REPLY, prescription, (name,), flags)
        part, notes = _without_part_notes(part)
        for note in notes:
            if note not in shared_notes:
                shared_notes.append(note)
        cleaned = _without_consult(part)
        parts.append(with_notice(notice, cleaned))
    if not any_found:
        # 어느 약도 못 찾으면 비슷한 이름을 제안한다 (약마다 missing 안내 뒤에 붙는다)
        yield ChatEvent(type="status", message="비슷한 약 이름을 찾는 중")
        suggestions = unsure_suggestions(unsure) or [
            NameSuggestion(original=x.original, name=x.name) for n in names for x in base_ctx.web.suggest(n, 1)
        ]
        reply = SUGGEST_REPLY if suggestions else NO_SOURCE_REPLY
        yield ChatEvent(type="delta", text="\n\n" + reply)
        parts.append(reply)
        yield _done(ChatResponse(
            reply="\n\n".join(parts), sources=[], emergency=False,
            tools_used=tools_used, steps=steps, suggestions=suggestions,
        ))
        return
    # 안내·상담 권유는 맨 끝에 한 번만
    tail = "\n\n".join([*shared_notes, MULTI_CONSULT])
    yield ChatEvent(type="delta", text="\n\n" + tail)
    reply = "\n\n".join([*parts, tail])
    yield _done(
        ChatResponse(
            reply=reply,
            sources=sources,
            label_sources=label_sources,
            web_sources=web_sources,
            emergency=False,
            tools_used=tools_used,
            steps=steps,
            suggestions=unsure_suggestions(unsure),
        )
    )

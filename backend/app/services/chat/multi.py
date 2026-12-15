"""여러 약 질문: 질문에서 약 이름 뽑기, 약마다 따로 찾고 따로 쓰기."""

import re
from collections.abc import Iterator
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import replace

from app.core.exceptions import error_stage
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import ChatTurn, LLMProvider
from app.prompts.base import ChatPrompts
from app.rules.chat_guard import (
    drug_link,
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
from app.schemas.chat import AgentStep, ChatEvent, ChatResponse, NameSuggestion
from app.services.chat_tools import SEARCH_CHAIN, TOOLS, ToolContext, missing_topics, run_tool
from app.services.chat.plan import _Step, _answer_length, is_overview
from app.services.chat.reply import _deltas, _done, _guard_reply, _stream_reply
from app.services.chat.overview import _overview_reply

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

# 동시에 찾을 약 수 (식약처 조회가 느려서 동시에 찾는다)
_MULTI_WORKERS = 4


def _search_one_drug(base_ctx: ToolContext, name: str, vector: list[float], question: str) -> list[_Step]:
    """약 하나를 정해진 순서(우리 약 → 식약처 → 백과사전)로 찾는다. 찾으면 멈춘다 (약마다 AI에게 계획을 묻지 않는다 — 느려서)."""
    steps: list[_Step] = []
    ctx = replace(base_ctx, search_text=name, query_vector=vector, question=name, last_question=question)
    for action in SEARCH_CHAIN:
        # 약마다 스레드에서 돈다 — 우리 DB 검색은 잠금으로 하나씩, 식약처·백과사전 조회는 동시에
        result = run_tool(action, ctx)
        steps.append(_Step(action, name, name, f"'{name}' 정보를 찾아요", True, result))
        if result.observation:
            break
    return steps


def _multi_drug_events(
    embedder: EmbeddingProvider,
    llm: LLMProvider,
    prompts: ChatPrompts,
    base_ctx: ToolContext,
    turns: list[ChatTurn],
    question: str,
    names: list[str],
) -> Iterator[ChatEvent]:
    yield ChatEvent(type="status", message=f"약 {len(names)}개를 하나씩 찾는 중")
    with error_stage("약 이름 이해(임베딩)"):
        vectors = embedder.embed(names)
    by_name: dict[str, list[_Step]] = {}
    with ThreadPoolExecutor(max_workers=min(_MULTI_WORKERS, len(names))) as pool:
        futures = {pool.submit(_search_one_drug, base_ctx, n, v, question): n for n, v in zip(names, vectors)}
        # 먼저 끝난 약부터 화면에 단계로 보여 준다
        for future in as_completed(futures):
            name = futures[future]
            by_name[name] = future.result()
            for s in by_name[name]:
                step = AgentStep(thought=s.thought, tool=TOOLS[s.action].label, query=name, found=bool(s.result.observation), by_rule=True)
                yield ChatEvent(type="tool", message=f"{step.tool}: {name}", step=step.model_copy(update={"found": False}))
                yield ChatEvent(type="tool_done", message=f"{step.tool}: {name} {'찾음' if step.found else '결과 없음'}", step=step)

    done = [s for n in names for s in by_name[n]]
    steps = [AgentStep(thought=s.thought, tool=TOOLS[s.action].label, query=s.query, found=bool(s.result.observation), by_rule=True) for s in done]
    tools_used = [TOOLS[s.action].label for s in done]
    found = {n: [s for s in by_name[n] if s.result.observation] for n in names}
    missing = [n for n in names if not found[n]]

    if len(missing) == len(names):
        yield ChatEvent(type="status", message="비슷한 약 이름을 찾는 중")
        suggestions = [NameSuggestion(original=x.original, name=x.name) for n in names for x in base_ctx.web.suggest(n, 1)]
        reply = SUGGEST_REPLY if suggestions else NO_SOURCE_REPLY
        yield _done(ChatResponse(reply=reply, sources=[], emergency=False, tools_used=tools_used, steps=steps, suggestions=suggestions))
        return

    # 답변도 약마다 따로 쓴다: 그 약의 자료만 주고 한 번씩 묻는다.
    # 실측: 여러 약을 한 번에 쓰게 하면 4B가 지시('약마다 2~3문장')를 어기고 약마다 한 문장으로 줄였다.
    # 따로 물으면 약 하나 질문처럼 충분히 쓰고, 다른 약의 자료가 보이지 않아 섞이지도 않는다
    used = [s for n in names for s in found[n]]
    parts: list[str] = []
    shared_notes: list[str] = []
    for i, name in enumerate(names):
        if i:
            yield ChatEvent(type="delta", text="\n\n")
        if name in missing:
            # 자료가 없는 약은 AI를 부르지 않는다
            note = missing_drug_note(name)
            yield ChatEvent(type="delta", text=note)
            parts.append(note)
            continue
        steps_n = found[name]
        context = "\n\n".join(f"[{TOOLS[s.action].label}]\n{s.result.observation}" for s in steps_n)
        # 물은 항목(부작용 등)이 그 약 자료에 아예 없으면 AI를 부르지 않는다 (지어내지 않도록)
        lacking = missing_topics(question, context)
        if lacking:
            note = topics_not_found_reply(lacking, name)
            yield ChatEvent(type="delta", text=note)
            parts.append(note)
            continue
        yield ChatEvent(type="answering", message=f"'{name}' 답변을 쓰는 중 ({i + 1}/{len(names)})")
        from_web = any(s.result.from_web for s in steps_n)
        prescription = any(s.result.prescription for s in steps_n)
        # 머리줄 약 이름: 우리 약 데이터에서 찾은 약이면 번호 링크 (화면이 누르면 약 상세 창)
        drug_id = next((src.drug_id for s in steps_n for src in s.result.sources if getattr(src, "kind", "") == "human"), None)
        title = f"[{drug_link(name, drug_id)}]"
        if is_overview(question) and not from_web:
            part = yield from _overview_reply(
                llm, prompts, context, prescription, title=title, consult=False, prefix=f"'{name}' "
            )
            if part:
                yield from _deltas(part)
                parts.append(part)
                continue
        # 글로 답하는 경우도 어느 약 이야기인지 머리줄을 붙인다 (AI가 이름으로 시작하지 않을 때가 있어서)
        yield ChatEvent(type="delta", text=f"{title}\n\n")
        system = prompts.answer(context, _answer_length(prompts, question, one_of_many=True), from_web)
        system += prompts.multi_one.format(name=name)
        turn = ChatTurn("user", f"{question}\n(이 중 '{name}'에 대해서만 답해 줘)")
        text, blocked, flags = yield from _stream_reply(llm, system, [*turns[:-1], turn], context, prescription, (name,))
        part = _guard_reply(text, blocked, context, WEB_NUMBER_REPLY if from_web else UNGROUNDED_REPLY, prescription, (name,), flags)
        part, notes = _without_part_notes(part)
        for note in notes:
            if note not in shared_notes:
                shared_notes.append(note)
        cleaned = _without_consult(part)
        parts.append(f"{title}\n\n{cleaned}" if cleaned else cleaned)
    # 안내·상담 권유는 맨 끝에 한 번만
    tail = "\n\n".join([*shared_notes, MULTI_CONSULT])
    yield ChatEvent(type="delta", text="\n\n" + tail)
    reply = "\n\n".join([*parts, tail])
    yield _done(
        ChatResponse(
            reply=reply,
            sources=[src for s in used for src in s.result.sources],
            label_sources=[src for s in used for src in s.result.label_sources],
            web_sources=[src for s in used for src in s.result.web_sources],
            emergency=False,
            tools_used=tools_used,
            steps=steps,
        )
    )

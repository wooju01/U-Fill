"""채팅 전체 흐름: 응급·요약·증상 되묻기 → 반복(계획·도구) → 답. chat_events가 입구."""

import logging
import re
import time
from datetime import datetime
from collections.abc import Callable, Iterator, Sequence
from dataclasses import replace
from typing import Literal

from app.core.exceptions import error_stage
from app.core.uuid7 import uuid7hex
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import ChatTurn, LLMProvider
from app.prompts.base import ChatPrompts
from app.rules.chat_guard import (
    SUMMARY_CONSULT,
    check_message,
    strip_drug_links,
    compact_code_lists,
    ANIMAL_WORDS,
    to_vet_voice,
    NO_SOURCE_REPLY,
    SAFETY_NOTE,
    UNGROUNDED_REPLY,
    WEB_NUMBER_REPLY,
    flatten_markdown,
    soften_endings,
    SUGGEST_REPLY,
    paragraphize,
    compose_summary,
    ensure_warnings,
    is_overview_reply,
    summarize,
    summarize_overview,
    ungrounded_numbers,
    ensure_serious_side_effect,
    plain_shock,
    topics_not_found_reply,
)
from app.providers.web_search.text import keywords
from app.rules.drug_classes import ensure_interaction_caution
from app.rules.place_request import find_place_request, place_reply
from app.rules.symptoms import (
    CAPABILITY_REPLY,
    CLARIFY_REPLY,
    OFF_TOPIC_REPLY,
    capability_question,
    usage_question,
    RECORD_IMPORT_REPLY,
    drop_unlisted_drugs,
    mentions_medicine,
    general_health_question,
    symptom_request,
    to_introduction,
    wants_record_import,
)
from app.schemas.chat import AgentStep, ChatBlock, ChatEvent, ChatLink, ChatMessage, ChatPlaceMap, ChatResponse, NameSuggestion
from app.services.chat_tools import (
    ANSWER,
    NO_TOOL,
    TOOLS,
    ToolContext,
    asked_topics,
    has_our_drug,
    missing_topics,
    run_tool,
)
from app.services.chat_tools.labels import NARCOTIC_MARK
from app.services.chat_tools.our_drugs import previous_drugs_result
from app.services.chat_tools.symptom import emergency_result, question_kind
from app.services.chat_tools.records import _pretty_day
from app.services.chat.correct import (
    LOOSE_CANDIDATES,
    candidates_fact,
    corrected_name,
    correction_attempts,
    correction_candidates,
    correction_due,
    correction_fact,
    correction_note,
    loose_correction_fact,
)
from app.services.chat.plan import (
    loose_rules,
    _RECORD_TOOLS,
    FOOD_HINT,
    MAX_STEPS,
    MAX_STEPS_LOOSE,
    OFF_TOPIC,
    REWRITE_ACTION,
    REWRITE_TOOL,
    SYMPTOM_ACTION,
    _NOT_DRUG_WORDS,
    _REWRITE_REQUEST,
    _SEARCH_TURNS,
    _SUMMARY_SCHEMA,
    _Step,
    _answer_length,
    _has_result,
    _search_key,
    decide,
    is_overview,
    keyword_hints,
    record_follow_up_hints,
    rewrite_target,
)
from app.services.chat.reply import _answer_context, _deltas, _done, _guard_reply, _stream_reply, permit_notice, unsure_suggestions, with_notice
from app.services.chat.overview import _general_health_reply, _overview_reply, _overview_title
from app.services.chat.symptom_answer import symptom_card_reply
from app.services.chat.multi import _may_ask_several, _multi_drug_events, extract_drug_names


logger = logging.getLogger(__name__)

# '등록·내 약·추가' 같은 말이 있으면 '내 정보' 화면 버튼을 붙인다 (답은 AI가, 버튼만 코드가)
_MED_LINK_WORDS = re.compile(r"등록|내 약|추가|넣|올리|add|register|save|upload|enroll", re.IGNORECASE)


def _wants_med_link(question: str) -> bool:
    return usage_question(question) and bool(_MED_LINK_WORDS.search(question))


def _without_repeated_question(turns: list[ChatTurn]) -> list[ChatTurn]:
    """같은 질문을 다시 하면 그 앞의 같은 질문과 답 짝은 AI에게 넘기지 않는다.

    다시 묻는 건 앞 답이 마음에 안 들었다는 뜻인데, 앞 답이 대화에 있으면 작은 모델이 그대로 베낀다
    (실측 4B: '내가 복용했던 약좀'을 다시 물어도 앞 답 '…위장 관련 약이나 감기약…'을 글자 그대로 되풀이.
    같은 자료를 새로 주면 날짜별 약 이름을 모두 적음).
    """
    if not turns:
        return turns
    key = re.sub(r"\s+", "", turns[-1].content)
    kept: list[ChatTurn] = []
    skip_answer = False
    for turn in turns[:-1]:
        if turn.role == "user" and re.sub(r"\s+", "", turn.content) == key:
            skip_answer = True
            continue
        if skip_answer and turn.role == "assistant":
            skip_answer = False
            continue
        skip_answer = False
        kept.append(turn)
    return [*kept, turns[-1]]

# 내 약 목록 줄의 효능 ('- **타론캡슐** — 급성 경련성 동통…')
_LISTED_EFFICACY = re.compile(r"^- \*\*.+?\*\* — (.+)$", re.MULTILINE)
RECORD_LIST_INTRO = "내 정보에 저장된 약을 받은 날짜별로 정리했어요."
# 증상 도구가 약을 찾지 않는 질문 종류의 화면 이름 (예전엔 늘 '증상으로 약 찾기'로 보여 약을 찾은 것처럼 보였음)
NOT_DRUG_LABEL = {"food": "질문 분류: 음식·생활", "emergency": "질문 분류: 응급"}


def _hide_record_names(context: str, names: Sequence[str], question: str) -> str:
    """내 약 목록을 코드가 붙일 때 AI에게 넘기는 자료에서는 약 이름을 가린다 (효능·날짜만 남김).

    실측(4B·LFM3 둘 다): '약 이름을 옮겨 적지 않는다'를 어기고 이름을 줄줄이 써서, 이름이 든 문장을 빼는 규칙에
    모두 걸려 요약 문장이 하나도 남지 않음. 이름이 없으면 효능을 보고 '위장 약·통증 약'처럼 묶어 말한다.
    질문에 그 약 이름이 있으면('타론캡슐 언제 받았어?') 가리지 않는다. 근거 검사에는 원래 자료를 쓴다.
    """
    plain_q = re.sub(r"\s+", "", question)
    names = [n for n in dict.fromkeys(names) if len(n) >= 2]
    if not names or any(re.sub(r"\s+", "", n)[:3] in plain_q for n in names):
        return context
    for name in sorted(names, key=len, reverse=True):
        context = re.sub(re.escape(name) + r"\s*\(효능:\s*", "(효능: ", context)
        context = context.replace(name, "이름은 목록에")
    return context


def chat_events(
    embedder: EmbeddingProvider,
    llm: LLMProvider,
    prompts: ChatPrompts,
    ctx_factory: Callable[[str, list[float]], ToolContext],
    messages: list[ChatMessage],
    drug_names: Sequence[str] = (),
) -> Iterator[ChatEvent]:
    """에이전트를 실행하며 진행 상황을 하나씩 내보낸다. 마지막은 항상 done(최종 답변).

    ctx_factory(search_text, query_vector) -> ToolContext (라우터가 저장소·프로바이더를 묶어 넘긴다).
    prompts: 지금 채팅 모델(CHAT_MODEL)에 맞춘 프롬프트 묶음 (app/prompts/).
    동물 이야기거나 동물용 약 자료로 답하면 상담 대상을 수의사로 바꾼다 (답 경로가 여러 개라 마지막에 한 번에).
    """
    # 앞 답의 약 이름 링크('[타론캡슐](drug:12)')는 AI에게 넘기지 않는다 (번호를 옮겨 적으면 숫자 검사에 걸림)
    messages = [m.model_copy(update={"content": strip_drug_links(m.content)}) for m in messages]
    # 코드가 붙인 목록(증상 근거·내 기록 날짜별 약)은 약 이름 한 줄로 줄인다 — AI가 목록 모양을 베끼지 않게 (2026-12-22)
    messages[:-1] = [
        m.model_copy(update={"content": compact_code_lists(m.content)}) if m.role == "assistant" else m
        for m in messages[:-1]
    ]
    by_question = bool(ANIMAL_WORDS.search(messages[-1].content))
    # 답 블록 조립 순서: tool 호출과 답 토막이 나온 순서 그대로 쌓는다 (위치·이름 매칭 없음).
    # 같은 답의 블록은 같은 chat_id(uuidv7 32자리 hex)를 갖고 seq 1, 2, 3... 순서대로 붙인다.
    # 변환(동물 말투) 뒤에 쌓아 화면에 보이는 글자와 같게 한다
    chat_id = uuid7hex()
    blocks: list[ChatBlock] = []

    # 생각 블록마다 처음·마지막 생각 조각이 온 시각 (생각한 시간 = 마지막 - 처음)
    think_started = 0.0

    def _next_block(kind: Literal["tool", "answer", "reasoning"], step=None, text: str = "") -> None:
        blocks.append(ChatBlock(kind=kind, chat_id=chat_id, seq=len(blocks) + 1, step=step, text=text))

    for event in _shock_as_shock(_chat_events(embedder, llm, prompts, ctx_factory, messages, drug_names)):
        if event.type == "delta" and by_question and event.text:
            event = event.model_copy(update={"text": to_vet_voice(event.text)})
        elif event.type == "done" and event.response is not None and not event.response.emergency:
            # 질문에 동물이 없어도('하트가드 뭐야?') 동물용 약 자료로 답했으면 바꾼다 (화면은 최종 답으로 바꿔 보여 준다)
            if by_question or any(src.kind == "animal" for src in event.response.sources):
                response = event.response.model_copy(update={"reply": to_vet_voice(event.response.reply)})
                event = event.model_copy(update={"response": response})
        if event.type == "tool" and event.step is not None:
            _next_block("tool", step=event.step)
        elif event.type == "tool_done" and event.step is not None:
            if blocks and blocks[-1].kind == "tool":
                blocks[-1].step = event.step
            else:
                _next_block("tool", step=event.step)
        elif event.type == "reasoning" and event.text:
            now = time.monotonic()
            if blocks and blocks[-1].kind == "reasoning":
                blocks[-1].text += event.text
            else:
                think_started = now
                _next_block("reasoning", text=event.text)
            blocks[-1].seconds = round(now - think_started, 1)
        elif event.type == "delta" and event.text:
            if blocks and blocks[-1].kind == "answer":
                blocks[-1].text += event.text
            else:
                _next_block("answer", text=event.text)
        elif event.type == "done" and event.response is not None:
            # 조각으로 보내지 않은 답('찾지 못했어요' 등)도 화면(blocks만 그림)에 보이게 마지막 블록으로 넣는다
            if blocks and all(b.kind == "tool" for b in blocks) and event.response.reply:
                _next_block("answer", text=event.response.reply)
            response = event.response.model_copy(update={"blocks": blocks, "chat_id": chat_id})
            event = event.model_copy(update={"response": response})
        yield event


def _shock_as_shock(events: Iterator[ChatEvent]) -> Iterator[ChatEvent]:
    """답에 나오는 '쇽'(설명서 표기)을 '쇼크'로 바꾼다. 근거 검사가 끝난 뒤라 설명서 원문과 비교하는 규칙에 영향이 없다."""
    for event in events:
        if event.type == "delta" and event.text:
            event = event.model_copy(update={"text": plain_shock(event.text)})
        elif event.type == "done" and event.response is not None:
            response = event.response.model_copy(update={"reply": plain_shock(event.response.reply)})
            event = event.model_copy(update={"response": response})
        yield event


_PREVIOUS_MARK = re.compile(r"\[앞 답에서 보여 준 약: ([^\]]+)\]")


def _previous_names(answer: str) -> list[str]:
    """앞 답에 코드가 붙인 약 목록(증상 근거)의 약 이름. 대화 기록 줄이기와 같은 규칙으로 읽는다."""
    m = _PREVIOUS_MARK.search(compact_code_lists(answer or ""))
    return [n.strip() for n in m.group(1).split(", ") if n.strip()] if m else []


def _chat_events(
    embedder: EmbeddingProvider,
    llm: LLMProvider,
    prompts: ChatPrompts,
    ctx_factory: Callable[[str, list[float]], ToolContext],
    messages: list[ChatMessage],
    drug_names: Sequence[str] = (),
) -> Iterator[ChatEvent]:
    question = messages[-1].content

    # (2026-12-16) 응급 감지(119·109 정해진 답)는 뺐다 — 응급 환자를 위한 서비스가 아니라서 (사용자 결정).
    # (2026-12-22) 대신 정식 방식은 아래 증상 지름길에서 응급 문장 규칙(check_message)으로 먼저 거른다 — 답은 AI가, 119 안내는 코드가

    # 진료정보·약을 내 정보에 넣고 싶다는 요청은 채팅에서 하지 않고 화면으로 안내한다 (PDF 비밀번호·동의는 브라우저 몫)
    if wants_record_import(question):
        step = AgentStep(thought="내 정보 화면으로 안내해요", tool="내 정보에 넣기 안내", query="", found=True, by_rule=True)
        links = [
            ChatLink(label="진료정보 가져오기", page="medications_import"),
            ChatLink(label="내 정보", page="medications"),
        ]
        yield _done(ChatResponse(reply=RECORD_IMPORT_REPLY, sources=[], emergency=False, steps=[step], links=links))
        return

    # 약국·병원을 찾는 질문은 AI 없이 지도로 답한다 (사용자 요청). 응급 표현이 있으면 지도 대신 아래 응급 흐름을 그대로 탄다.
    # 위치·찾은 목록은 화면이 직접 불러오고 대화 기록에는 장소 이름과 종류만 남는다
    if not drug_names and not check_message(question).emergency and (place := find_place_request(question)):
        step = AgentStep(thought="약국·병원을 지도에서 찾아요", tool="약국/병원 찾기", query=place.place or "내 주변", found=True, by_rule=True)
        place_map = ChatPlaceMap(place=place.place, kinds=list(place.kinds))
        yield _done(ChatResponse(reply=place_reply(place), sources=[], emergency=False, steps=[step], place_map=place_map))
        return

    # (실험 모드) 앞 답변 다시 정리 — 요약·다시 정리도 코드가 줄이지 않고 AI가 앞 답변을 보고 사용자가 원한 대로 쓴다 (도구는 다시 부르지 않음).
    # (2026-12-18) 언제 이 길로 갈지도 낱말 규칙이 아니라 AI 계획(rewrite_previous)이 고른다
    def _rewrite(previous: str) -> Iterator[ChatEvent]:
        step = AgentStep(thought="앞 답변을 다시 정리해요", tool=REWRITE_TOOL, query="", found=True, by_rule=True)
        yield ChatEvent(type="answering", message="앞 답변을 다시 정리하는 중")
        # 앞 답변이 내 약 목록이면 효능을 사용자의 병으로 말하지 않게 (실측: '요약해줘'에 '…증상들을 완화하기 위해 사용되었어요')
        system = prompts.answer(
            f"[앞 답변]\n{previous}",
            "what the user asked for (for example shorter, simpler, or as a list). If the previous answer lists the user's "
            "own drugs, the efficacy next to each drug is what its label says it is for, not the user's illness: do not say "
            "the user had those conditions or that the drugs were prescribed for them",
        )
        text, blocked, flags = yield from _stream_reply(llm, system, [ChatTurn(m.role, m.content) for m in messages], previous)
        reply = _guard_reply(text, blocked, previous, UNGROUNDED_REPLY, flags=flags)
        yield _done(ChatResponse(reply=reply, sources=[], emergency=False, tools_used=[REWRITE_TOOL], steps=[step]))

    # 앞 답변을 요약·쉽게 다시 정리해 달라는 요청이면 도구 없이 앞 답변만 보고 정리한다 (같은 자료를 다시 찾지 않도록)
    # (예전 규칙 모드만 낱말로 먼저 정한다)
    previous = None if loose_rules() else rewrite_target(messages)
    if previous is not None:
        step = AgentStep(thought="앞 답변에서 중요한 것만 골라요", tool=REWRITE_TOOL, query="", found=True, by_rule=True)
        yield ChatEvent(type="answering", message="앞 답변에서 중요한 것을 고르는 중")
        # 항목별 정리 답변이면 규칙이 줄마다 한 문장으로 줄인다 (AI를 부르지 않음)
        reply = summarize_overview(previous) if is_overview_reply(previous) else None
        if reply is None:
            with error_stage("앞 답변 요약"):
                fields = llm.chat_json(prompts.summary, [ChatTurn("user", f"[앞 답변]\n{previous}")], _SUMMARY_SCHEMA)
            reply = compose_summary(fields, previous) or summarize(previous)
        yield _done(ChatResponse(reply=reply, sources=[], emergency=False, tools_used=[REWRITE_TOOL], steps=[step]))
        return

    # 증상으로 약 찾기 ('술 마시고 잠 깨는 약 뭐 있어?')는 AI가 도구(find_drugs_by_symptom)로 찾는다. 규칙은 힌트만 준다.
    # 증상이 흐릿하면('아픈데 무슨 약 먹어?') 찾을 낱말이 없어 되묻기만 규칙이 한다
    clarified = len(messages) >= 2 and messages[-2].role == "assistant" and messages[-2].content.startswith(CLARIFY_REPLY[:20])
    symptom = symptom_request(question, clarified)
    # (실험 브랜치) 흐릿한 증상도 규칙이 되묻지 않고 AI가 정한다 (되물을지·찾을지·일반 정보로 답할지)
    if symptom == [] and not loose_rules():
        yield _done(ChatResponse(reply=CLARIFY_REPLY, sources=[], emergency=False))
        return

    # 2) 검색어 = 최근 사용자 질문들. 임베딩을 먼저 해 둔다
    yield ChatEvent(type="status", message="질문을 살펴보는 중")
    # 마지막 질문에 약 이름 같은 낱말이 있으면 그 질문만으로 찾는다 (앞 질문을 섞으면 다른 약 이름이 끼어든다 —
    # 실측: '탁센 뭐야?' 다음 '프라네어캡슐은?'을 '탁센 뭐야? 요약해서 알려줘 프라네어캡슐은?'으로 찾아 헤맴).
    # '그럼 술은?'처럼 낱말이 없으면 앞 질문(요약 요청은 빼고)을 이어 붙인다
    earlier = [m.content for m in messages[:-1] if m.role == "user" and not _REWRITE_REQUEST.search(m.content)]
    own_words = [w for w in keywords(question, limit=5) if w not in _NOT_DRUG_WORDS and not _REWRITE_REQUEST.search(w)]
    recent = [question] if own_words else [*earlier[-(_SEARCH_TURNS - 1) :], question]
    search_text = " ".join(recent)
    with error_stage("질문 이해(임베딩)"):
        vector = embedder.embed([search_text])[0]
    base_ctx = replace(ctx_factory(search_text, vector), question=search_text, last_question=question)
    turns = _without_repeated_question([ChatTurn(m.role, m.content) for m in messages])
    hints = keyword_hints(question)
    # '무슨약이있어?'처럼 약 이름 없이 이어 물으면 앞 질문의 내 정보 힌트를 이어받는다
    hints += [h for h in record_follow_up_hints(question, earlier) if h not in hints]
    if symptom:
        # 증상 질문의 술 이야기는 상황이지 술과 같이 먹어도 되는지 묻는 게 아니다 — 음주 주의는 증상 도구가 설명서 원문으로 붙인다
        hints = [SYMPTOM_ACTION, *[h for h in hints if h not in (SYMPTOM_ACTION, FOOD_HINT)]]

    # 인사·잡담 답 (도구 없음). (2026-12-16) 잡담은 자유롭게 — 숫자도 막지 않는다('2기는 2020년에…').
    # 약 효능·복용량은 잡담 지시문(small_talk)이 말하지 말라고 하고, 약 이름이 든 질문은 약 정보 찾기로 간다
    def _small_talk() -> Iterator[ChatEvent]:
        yield ChatEvent(type="answering", message="답변을 쓰는 중")
        system = prompts.small_talk
        if loose_rules():
            # (실험 브랜치, 2026-12-17) 모델은 시계가 없어 '지금 몇 시야?'에 답하지 못함 → 지금 날짜·요일·시각을 알려 준다(화면에는 안 보임).
            # 서버 시계(한국) 기준. 잡담 답은 숫자 검사를 하지 않아 시각을 말해도 막히지 않는다
            system += f"\n(Now: {datetime.now():%Y-%m-%d %A %H:%M}, Korea time.)"
            # (2026-12-18) 할 수 있는 일·사용법 질문인지 낱말 규칙으로 가르지 않는다 — 기능 소개 지시도 함께 주고 AI가 맞는 쪽으로 답한다
            system += f"\n\nIf instead the user asks what you can do or how to use this app, follow this:\n{prompts.capability}"
        raw, _, _ = yield from _stream_reply(llm, system, turns, "", think=False, check_numbers=False)
        # (실험 브랜치) 말투·목록·문단은 AI가 쓴 그대로
        reply = raw.strip() if loose_rules() else paragraphize(soften_endings(flatten_markdown(raw)))
        # '내 정보' 화면 버튼은 코드가 붙여 준다 (답을 정하는 게 아니라 화면으로 가는 길만)
        links = [ChatLink(label="내 정보", page="medications")] if loose_rules() and _wants_med_link(question) else []
        yield _done(ChatResponse(reply=reply, sources=[], emergency=False, links=links))

    # 할 수 있는 일을 물으면 AI가 기능 소개로 답한다 (도구 없음). 답이 비거나 막히면 정해진 안내로 대신 답한다
    def _capability_talk(links: Sequence[ChatLink] | None = None) -> Iterator[ChatEvent]:
        yield ChatEvent(type="answering", message="답변을 쓰는 중")
        raw, blocked, _ = yield from _stream_reply(llm, prompts.capability, turns, "", think=False)
        reply = raw.strip() if loose_rules() else soften_endings(flatten_markdown(raw))
        if not reply.strip() or blocked or ungrounded_numbers(reply, ""):
            reply = CAPABILITY_REPLY
        yield _done(ChatResponse(reply=reply if loose_rules() else paragraphize(reply), sources=[], emergency=False, links=list(links or [])))

    # 약 이름이 있으면 약 질문으로 본다. (실험 모드는 낱말로 먼저 정하지 않고 AI 계획이 고른다)
    if not loose_rules() and capability_question(question) and not has_our_drug(replace(base_ctx, search_text=question)):
        yield from _capability_talk()
        return

    # 앱 사용법을 물으면 AI가 쓰는 법 안내로 답한다 (약 이름이 있어도 사용법이 답이다)
    if not loose_rules() and usage_question(question):
        want_link = bool(re.search(r"등록|내 약|추가|넣|올리|add|register|save|upload|enroll", question, re.IGNORECASE))
        links = [ChatLink(label="내 정보", page="medications")] if want_link else []
        yield from _capability_talk(links=links)
        return

    # 잡담 신호만 있으면 도구 없이 바로 답한다. 약 이름은 '지금 질문'으로만 본다 —
    # 앞 질문을 합친 검색 문장으로 보면 약 대화 뒤의 잡담('흠, 심심한데')이 앞 약을 끌어와 찾는다 (실측).
    # 약 이름·다른 힌트가 있으면 이쪽으로 오지 않으므로 오타 교정('타이네놀 뭐야?')·이어 묻기는 그대로 간다
    # (실험 모드는 이것도 AI 계획이 고른다 — 잡담 낱말은 힌트로만 간다)
    if not loose_rules() and hints == [NO_TOOL] and not has_our_drug(replace(base_ctx, search_text=question)):
        yield from _small_talk()
        return

    # 여러 약을 물으면 약마다 따로 찾는다 (한 문장으로 찾으면 첫 약만 찾고 나머지는 AI가 지어냄 — 실측).
    # 사진에서 고른 약은 이름이 오고, 글자로 친 질문은 약 이름 같은 낱말이 2개 이상일 때만 AI에게 약 이름을 뽑게 한다
    names = list(dict.fromkeys(n.strip() for n in drug_names if n.strip()))
    # '각각 부작용은 뭐야?'처럼 약 이름이 없는 이어지는 질문은 바로 앞 질문의 약들을 이어받는다
    # (실측: 이어받지 않으면 한 번만 찾아 첫 약만 찾고, 나머지 약의 부작용은 AI가 지어냄)
    name_text = question if own_words or not earlier else earlier[-1]
    name_words = own_words or [w for w in keywords(name_text, limit=5) if w not in _NOT_DRUG_WORDS and not _REWRITE_REQUEST.search(w)]
    # (실험 모드, 2026-12-18) 글로 친 질문은 나누지 않고 보통 흐름에서 AI가 약마다 찾는다 — 나누면 비교 질문에 비교를 못 함.
    # 사진에서 고른 약(drug_names)은 그대로 약마다
    if not loose_rules() and len(names) < 2 and _may_ask_several(name_words, hints):
        yield ChatEvent(type="status", message="질문에서 약 이름을 찾는 중")
        names = extract_drug_names(llm, prompts, name_text)
    if len(names) >= 2:
        yield from _multi_drug_events(embedder, llm, prompts, base_ctx, turns, question, names, hints)
        return

    # 3) 생각 → 도구 → 결과 보기를 반복한다
    done: list[_Step] = []
    # 질문(앞 질문 포함)에 우리 약 이름이 없는지 (AI가 잡담을 골랐을 때만 부름).
    # (2026-12-16) 건강 낱말 규칙(off_topic_question)은 쓰지 않는다 — '뭐 먹지'의 '먹'처럼 일상 말에 걸려 잡담이 약 검색으로 갔음
    def off_topic() -> bool:
        return not has_our_drug(base_ctx)

    # (실험 모드) 오타일 수 있는 이름의 비슷한 약 이름 — 코드가 골라 찾지 않고 계획에 사실로 준다
    typo_candidates: list[tuple[str, str]] = []
    typo_fact = ""
    typo_at = 0
    # (2026-12-22 시험) 증상 질문 지름길: 약 이름 없는 질문은 계획보다 먼저 AI가 질문을 정리한다(C 방식, 질문 종류).
    # 증상·음식·응급이면 계획 단계 없이 증상 도구(C) 결과로 바로 답한다 — 계획을 두 번 부르지 않아 25~40초 빨라짐.
    # 응급이면 도구가 119 안내(notices)를 붙인다. 잡담이면 바로 잡담 답. 그 밖(내 약·병용·약 정보)과 정리 실패는 지금처럼 계획으로
    shortcut = False
    # 응급 문장 규칙에 먼저 걸리면 AI 질문 정리 없이 응급으로 본다 (0초, 약 이름이 있어도 — '타이레놀 한 통 다 먹었어').
    # 팀원 dev-agent 측정: 규칙이 응급 10개 중 5개를 바로 잡고 잘못 울린 것 0, AI 판단은 같은 문항을 늘 놓침
    rule_emergency = loose_rules() and check_message(question).emergency
    if rule_emergency or (loose_rules() and not names and not has_our_drug(replace(base_ctx, search_text=question))):
        if not rule_emergency:
            yield ChatEvent(type="status", message="질문을 정리하는 중")
        kind = "emergency" if rule_emergency else question_kind(base_ctx)
        own_tools = any(h in _RECORD_TOOLS or h == "check_interactions" for h in hints)
        # (2026-12-24 시험) 제품이 아니라 약 종류의 부작용·주의·병용을 물으면('감기약 먹고 운전해도 돼?') 계획 대신 증상 도구로.
        # 계획은 '감기'로 식약처·우리 약·백과사전을 헛돌다 AI 일반 정보로 답했음(chat-1030, 161초). 약 이름은 없으므로
        # 병용 힌트는 보지 않고 내 약·내 기록 힌트만 본다. 주의·병용은 찾을 말(사람·같이 먹는 것)이 있어야 한다
        plan = base_ctx.question_plan.get("plan")
        last_answer = next((m.content for m in reversed(messages[:-1]) if m.role == "assistant" and m.content.strip()), "")
        # (2026-12-30) 약 종류 없는 주의 질문인데 지금 질문에 약 말이 없고 앞 답에 보여 준 약이 있으면 앞 답의 약을 묻는 것
        # ('임산부인데 먹어도돼?') — 앞 답 약 비교로 본다. 실측: caution·임부로 정리돼 계획이 질문 전체로 찾다 백과사전 '임산부' 글로 답함.
        # 약을 말한 주의 질문('할머니가 드시면 안 되는 약 있을까요')은 그대로
        if kind == "caution" and plan is not None and not plan.drug_type and not mentions_medicine(question) and _previous_names(last_answer):
            logger.info("질문 정리: 약 없는 주의 질문 + 앞 답 약 목록 → previous")
            kind = "previous"
        drug_type_question = bool(
            kind in ("side_effect", "caution", "interaction") and plan is not None and plan.drug_type
            and (plan.keywords or kind in ("side_effect", "caution")) and not any(h in _RECORD_TOOLS for h in hints)
        )
        if kind == "none" and set(hints) <= {NO_TOOL}:
            yield from _small_talk()
            return
        # (2026-12-23) 앞 답의 약 비교: 계획이 한 약만 찾고 답해서 비교를 못 했음 → 코드가 앞 답 약들의 요점을 대 준다
        prev_names = _previous_names(last_answer) if kind == "previous" else []
        if prev_names:
            label = TOOLS["search_our_drugs"].label
            thought = "앞 답에서 보여 준 약들의 설명서를 함께 볼게요"
            step = AgentStep(thought=thought, tool=label, query=", ".join(prev_names), found=False, by_rule=True)
            yield ChatEvent(type="tool", message=f"{label} 찾는 중", step=step)
            with base_ctx.db_lock:
                result = previous_drugs_result(base_ctx, prev_names)
            shortcut = bool(result.observation)
            yield ChatEvent(
                type="tool_done", message=f"{label}: {'찾음' if shortcut else '결과 없음'}",
                step=step.model_copy(update={"found": shortcut}),
            )
            if shortcut:
                done.append(_Step("search_our_drugs", step.query, step.query, thought, True, result))
        elif kind in ("emergency", "food") or (kind == "symptom" and not own_tools) or drug_type_question:
            # 음식·응급은 약을 찾지 않으므로 '증상으로 약 찾기' 대신 질문 분류로 보인다 (도구·tools_used는 그대로, 2026-12-30)
            label = NOT_DRUG_LABEL.get(kind, TOOLS[SYMPTOM_ACTION].label)
            thought = {"emergency": "위급할 수 있는 상황이라 약을 찾지 않아요", "food": "음식·생활 질문이라 약을 찾지 않아요"}.get(
                kind, "그 종류의 약을 찾아볼게요" if drug_type_question else "증상에 맞는 약을 찾아볼게요"
            )
            step = AgentStep(thought=thought, tool=label, query=question, found=False, by_rule=False)
            yield ChatEvent(type="tool", message=f"{label} 찾는 중", step=step)
            result = emergency_result() if rule_emergency else run_tool(SYMPTOM_ACTION, replace(base_ctx, search_text=question))
            shortcut = bool(result.observation)
            yield ChatEvent(
                type="tool_done", message=f"{label}: {'찾음' if shortcut else '결과 없음'}",
                step=step.model_copy(update={"found": shortcut}),
            )
            if shortcut:
                done.append(_Step(SYMPTOM_ACTION, question, question, thought, False, result, label=label))
    for _ in range(0 if shortcut else (MAX_STEPS_LOOSE if loose_rules() else MAX_STEPS)):
        yield ChatEvent(type="thinking", message="다음에 할 일을 생각하는 중")
        action, query, thought, by_rule = yield from decide(llm, prompts, turns, done, hints, search_text, off_topic, facts=typo_fact)
        if action == ANSWER:
            break
        if action == REWRITE_ACTION:
            last_answer = next((m.content for m in reversed(messages[:-1]) if m.role == "assistant" and m.content.strip()), None)
            yield from (_rewrite(last_answer) if last_answer else _small_talk())
            return
        if action == OFF_TOPIC:
            step = AgentStep(thought=thought, tool="관련 없는 질문", query="", found=False, by_rule=True)
            yield _done(ChatResponse(reply=OFF_TOPIC_REPLY, sources=[], emergency=False, steps=[step]))
            return
        if action == NO_TOOL and loose_rules():
            yield from _small_talk()  # 기능 소개도 같은 답에서 (AI가 맞는 쪽으로)
            return
        if action == NO_TOOL:
            last_q = turns[-1].content if turns else ""
            if capability_question(last_q) or usage_question(last_q):
                want_link = usage_question(last_q) and bool(
                    re.search(r"등록|내 약|추가|넣|올리|add|register|save|upload|enroll", last_q, re.IGNORECASE)
                )
                links = [ChatLink(label="내 정보", page="medications")] if want_link else []
                yield from _capability_talk(links=links)
            else:
                yield from _small_talk()
            return


        label = TOOLS[action].label
        step = AgentStep(thought=thought, tool=label, query=query, found=False, by_rule=by_rule)
        yield ChatEvent(type="tool", message=f"{label} 찾는 중", step=step)
        ai_query = query
        result = run_tool(action, replace(base_ctx, search_text=query))
        # AI가 검색어를 바꿔 적어(예: '항응고제 음식') 못 찾으면 원래 질문 문장으로 한 번 더 찾는다
        # (뽑히는 약 이름이 같으면 결과도 같으므로 다시 부르지 않는다 — 느린 외부 API를 두 번 부르지 않도록)
        if not result.observation and _search_key(query) != _search_key(search_text):
            yield ChatEvent(type="status", message=f"{label}: 원래 질문으로 다시 찾는 중")
            query = search_text
            result = run_tool(action, replace(base_ctx, search_text=query))
        done.append(_Step(action, query, ai_query, thought, by_rule, result))
        found = bool(result.observation)
        yield ChatEvent(
            type="tool_done",
            message=f"{label}: {'찾음' if found else '결과 없음'}",
            step=step.model_copy(update={"query": query, "found": found}),
        )
        # 이름 찾기가 다 비었으면 오타 교정으로 한 번만 다시 찾는다 (예: '타이네놀' → '타이레놀')
        # (이름이 비슷한 다른 약을 찾았으면 고치지 않고 사용자에게 묻는다)
        if not found and not base_ctx.unsure and loose_rules():
            if not typo_fact and correction_due(done):
                typo_candidates = correction_candidates(base_ctx, search_text, per_word=LOOSE_CANDIDATES, total=LOOSE_CANDIDATES)
                typo_fact = candidates_fact(typo_candidates) or " "  # 후보가 없어도 다시 찾지 않게 표시만
                typo_at = len(done)
            continue
        if not found and not base_ctx.unsure and correction_due(done):
            candidates = correction_candidates(base_ctx, search_text)
            if candidates:
                yield ChatEvent(type="status", message="약 이름을 고쳐 다시 찾는 중")
            for action, query, thought, result in correction_attempts(base_ctx, candidates):
                label = TOOLS[action].label
                step = AgentStep(thought=thought, tool=label, query=query, found=False, by_rule=True)
                yield ChatEvent(type="tool", message=f"{label} 찾는 중", step=step)
                done.append(_Step(action, query, query, thought, True, result))
                found = bool(result.observation)
                yield ChatEvent(
                    type="tool_done",
                    message=f"{label}: {'찾음' if found else '결과 없음'}",
                    step=step.model_copy(update={"found": found}),
                )
                if found:
                    break

    steps = [
        AgentStep(thought=s.thought, tool=s.label or TOOLS[s.action].label, query=s.query, found=bool(s.result.observation), by_rule=s.by_rule)
        for s in done
    ]
    tools_used = [TOOLS[s.action].label for s in done]

    # 약 이름 없이 몸 상태·증상을 물었는데 자료가 없으면 MedGemma가 자기 의학 지식으로 일반 건강 정보를 답한다
    # (표시를 붙여 근거 기반 답과 구분. 약 이름·숫자·단정 문장은 규칙이 뺀다)
    if not _has_result(done) and not base_ctx.unsure and general_health_question(question):
        reply = _general_health_reply(llm, prompts, turns)
        if reply:
            yield ChatEvent(type="answering", message="일반 건강 정보로 답변을 쓰는 중")
            yield from _deltas(reply)
            yield _done(ChatResponse(reply=reply, sources=[], emergency=False, tools_used=tools_used, steps=steps))
            return

    # 허가가 끝난 약(취하 등)이거나 식약처가 답하지 않았으면 규칙이 답 맨 앞에 알린다 (AI에게 맡기지 않는다)
    # (실험 브랜치, 2026-12-17) 조회 실패는 코드가 붙이지 않고 자료에 사실로 적어 AI가 말한다. 허가가 끝난 약 안내는 그대로
    notice = "\n\n".join(dict.fromkeys(n for s in done for n in s.result.notices)) if loose_rules() else permit_notice(done)
    lookup_fact = _lookup_failed_fact(done) if loose_rules() else ""

    # 도구 결과가 하나도 없으면 AI를 부르지 않는다. 약 이름이 오타일 수 있으니 비슷한 이름을 찾아 제안한다
    if not _has_result(done):
        yield ChatEvent(type="status", message="비슷한 약 이름을 찾는 중")
        suggestions = (
            unsure_suggestions(base_ctx.unsure)
            or [NameSuggestion(original=w, name=n) for w, n in typo_candidates]
            or [NameSuggestion(original=x.original, name=x.name) for x in base_ctx.web.suggest(search_text)]
        )
        reply = None
        if loose_rules() and prompts.no_source:
            # (실험 브랜치, 2026-12-17) 정해진 '찾지 못했어요' 대신 AI가 자기 지식으로 답한다 — 무엇을 못 찾았는지는 사실로만 준다.
            # 숫자 검사는 그대로(자료가 없으니 숫자가 나오면 답 전체 차단), 비슷한 이름 버튼도 그대로, 끝에 'AI 지식' 표시를 코드가 붙인다
            reply = yield from _no_source_reply(llm, prompts, turns, lookup_fact, suggestions)
        if reply is None:
            reply = with_notice(notice, SUGGEST_REPLY if suggestions else NO_SOURCE_REPLY)
        yield _done(
            ChatResponse(reply=reply, sources=[], emergency=False, tools_used=tools_used, steps=steps, suggestions=suggestions)
        )
        return

    # 4) 모은 도구 결과로 답변
    context = _answer_context(done)
    if loose_rules() and context:
        # (실험 브랜치, 2026-12-17) AI가 오늘 날짜를 몰라 6월에 받은 약을 '최근 3일 이내'라고 함 → 자료 맨 앞에 오늘을 적는다(화면에는 안 보임).
        # 시스템 지시가 아니라 자료에 넣어야 AI가 답에 날짜를 써도 숫자 검사(근거에 있는 숫자만)에 걸리지 않는다
        context = f"[오늘] {_pretty_day(datetime.now().strftime('%Y%m%d'))}\n\n{context}"
        # (실험 브랜치, 2026-12-17) 오타 교정·조회 실패도 코드가 문장을 붙이지 않고 자료 맨 앞에 사실로 적어 AI가 말한다
        name_fact = loose_correction_fact(done, typo_candidates, typo_at) if typo_candidates else correction_fact(done)
        facts = "\n".join(x for x in (name_fact, lookup_fact) if x)
        if facts:
            context = f"{facts}\n\n{context}"
    used = [s for s in done if s.result.observation]
    # 물은 항목(부작용 등)이 찾은 자료에 아예 없으면 AI를 부르지 않는다 (지어내지 않도록)
    lacking = [] if loose_rules() else missing_topics(question, context)
    if lacking:
        yield _done(
            ChatResponse(
                reply=with_notice(notice, topics_not_found_reply(lacking)),
                sources=[src for s in used for src in s.result.sources],
                label_sources=[src for s in used for src in s.result.label_sources],
                web_sources=[src for s in used for src in s.result.web_sources],
                record_sources=[src for s in used for src in s.result.record_sources],
                emergency=False,
                tools_used=tools_used,
                steps=steps,
            )
        )
        return
    yield ChatEvent(type="answering", message="찾은 자료로 답변을 쓰는 중")
    # 오타 교정으로 찾았으면 무엇을 기준으로 답하는지 맨 먼저 밝힌다 (스트리밍 첫 조각으로 내보낸다)
    fixed = None if loose_rules() else corrected_name(done)
    if fixed:
        yield ChatEvent(type="delta", text=correction_note(fixed))
    if notice:
        yield ChatEvent(type="delta", text=("\n\n" if fixed else "") + notice + "\n\n")
    from_web = any(s.result.from_web for s in done)
    # 문장이 완성될 때마다 검사해서 화면에 바로 보낸다
    # 전문의약품이면 '복용을 중단하세요'를 처방 의사에게 연락하라는 말로 바꾼다
    prescription = any(s.result.prescription for s in done)
    reply = None
    # 약을 통째로 물으면 '효능: …'처럼 항목별로 정리한다 (백과사전 자료만 있으면 확인된 정보가 아니라서 글로 답한다)
    symptom_steps = [s for s in done if s.result.drug_names is not None and s.result.observation]
    # 내 정보(내 약·내 기록)로 답하면 항목별 정리를 하지 않는다 — 약 여러 개의 기록이라 '효능·용법' 칸에 섞여 들어감
    # (실측 4B: '최근에 먹은약을 알려줘'에 '효능: 비충혈 완화, 감기, 부비동염', '용법: 타론캡슐 1회 1정…')
    from_records = any(s.action in _RECORD_TOOLS for s in done)
    if not loose_rules() and is_overview(question) and not from_web and not symptom_steps and not from_records:
        yield ChatEvent(type="answering", message="설명서 내용을 항목별로 정리하는 중")
        # 우리 약 데이터에서 찾은 약이면 머리줄 이름에 약 번호 링크 (식약처에서 방금 찾은 약은 아직 번호가 없음)
        ids = {src.product_name: src.drug_id for s in done for src in s.result.sources if getattr(src, "kind", "") == "human"}
        reply = yield from _overview_reply(llm, prompts, context, prescription, _overview_title(context, ids))
        if reply:
            yield from _deltas(reply)
    # (2026-12-24 시험) 증상(효능) 답은 약마다 그 약 카드만 주고 따로 쓴다 — 한 번에 주면 옆 약 내용을 섞었음(chat-0928).
    # 첫머리를 받지 못하면 None → 아래에서 예전처럼 한 번에 쓴다
    cards = [c for s in symptom_steps if not s.result.symptom_section for c in s.result.symptom_cards]
    if reply is None and loose_rules() and cards and len(symptom_steps) == 1 and not from_records:
        focus = next((s.result.symptom_focus for s in symptom_steps if s.result.symptom_focus), "")
        reply = yield from symptom_card_reply(llm, prompts, question, turns, cards, focus)
    if reply is None:
        record_steps = [s for s in done if s.action in _RECORD_TOOLS and s.result.appendix]
        record_names = [n for s in record_steps for n in s.result.record_names]
        system = prompts.answer(
            # (실험 브랜치, 2026-12-17) 약 이름을 가리지 않는다 — 가리면 AI가 '(효능: 위궤양)'만 보고 그날을 위궤양으로 말함
            context if loose_rules() else _hide_record_names(context, record_names, question),
            # (실험 브랜치, 2026-12-17) AI가 내 기록 도구를 골랐으면 목록은 코드가 붙이므로 '통째로 물으면 목록' 지시를 빼고 글 지시만
            # 실측(E4B '내가 최근에 먹은 약 알려줘'): 목록 지시를 따라 이름 없는 '- **효능**: 위궤양' 목록을 만들어 코드 목록과 겹침
            prompts.length_short if from_records and loose_rules() else _answer_length(prompts, question),
            from_web,
            symptom=bool(symptom_steps),
            symptom_section=next((s.result.symptom_section for s in symptom_steps if s.result.symptom_section), ""),
            records=from_records,
            # 자료에 마약류 표시(식약처 허가정보)가 있으면 마약류 안내 지시를 붙인다 — 위험 판단은 AI가
            narcotic=NARCOTIC_MARK in context,
        )
        text, blocked, flags = yield from _stream_reply(
            llm, system, turns, context, prescription, records=from_records, record_names=record_names,
            record_efficacies=[m.group(1) for s in record_steps for m in _LISTED_EFFICACY.finditer(s.result.appendix)],
        )
        # 내 약 목록(괄호 속을 뺀 이름 + 효능, 날짜별)은 모델과 상관없이 규칙이 답 아래에 붙인다
        listing = "\n\n".join(dict.fromkeys(s.result.appendix for s in record_steps))
        if listing and not blocked:
            if not text.strip():
                # AI 문장이 모두 목록을 옮긴 것이라 빠졌으면 규칙이 한 줄로 이끈다
                text = RECORD_LIST_INTRO
                yield ChatEvent(type="delta", text=text)
            yield ChatEvent(type="delta", text="\n\n" + listing)
            text = "\n\n".join(x for x in [text.strip(), listing] if x)
        reply = _guard_reply(text, blocked, context, WEB_NUMBER_REPLY if from_web else UNGROUNDED_REPLY, prescription, flags=flags)
        # (2026-12-16) 상담 권유는 AI에게 시키지 않고(코드 안내와 겹쳐 서너 번 나왔음), 답에 의사·약사 이야기가 없을 때만 한 줄 붙인다
        # 화면은 delta로 쌓은 블록을 그리므로 붙인 줄도 delta로 보낸다
        # (실험 브랜치) 상담 한 줄도 코드가 붙이지 않는다 — AI가 정한다
        if not loose_rules() and not blocked and reply and not re.search(r"의사|약사", reply):
            reply = f"{reply}\n\n{SUMMARY_CONSULT}"
            yield ChatEvent(type="delta", text="\n\n" + SUMMARY_CONSULT)
        # (2026-12-16) 자료에 없는 음식 문장 고치기(drop_missing_food_claims)는 뺐다 — 규칙 줄이기
        # 안전망: 부작용을 물었는데 설명서의 심한 부작용('치명적… 출혈')을 AI가 말하지 않으면 원문 한 줄을 앞에 붙인다
        if not loose_rules() and "부작용" in asked_topics(question):
            reply = ensure_serious_side_effect(reply, context)
    # 병용 규칙이 찾은 경고는 AI가 빠뜨려도 답에 넣는다 (판정은 규칙이 한다)
    reply = ensure_warnings(reply, [w for s in done for w in s.result.warnings])
    # 안전망: 병용 질문인데 AI 답에 상대 약 이야기가 없으면 설명서에서 그 약(분류)이 적힌 대목을 원문으로 붙인다
    # (설명서는 '와파린' 대신 '항응고제'처럼 분류로 적는다. 분류는 규칙 사전 rules/drug_classes가 정함)
    if not loose_rules() and not symptom_steps:
        reply, cautioned = ensure_interaction_caution(reply, question, context)
        if cautioned:
            # 설명서에 실제로 주의가 있으니 '경고가 확인되지 않았다고…' 안내는 모순이라 뺀다
            reply = re.sub(r"\n*" + re.escape(SAFETY_NOTE), "", reply).strip()
    # 증상으로 약 찾기: 찾은 약 밖의 제품명을 말한 문장은 빼고, 근거(효능 원문 목록)는 규칙이 답 아래에 붙인다
    # (병용 경고처럼 AI가 빠뜨리거나 바꿔 말해도 원문 근거는 그대로 보인다)
    if symptom_steps:
        if not loose_rules():
            reply = to_introduction(drop_unlisted_drugs(reply, [n for s in symptom_steps for n in s.result.drug_names or ()]))
        reply = "\n\n".join(x for x in [reply, *dict.fromkeys(s.result.appendix for s in symptom_steps)] if x)
    elif symptom and not loose_rules():
        # 증상 질문을 다른 자료(백과사전 등)로 답했으면 그 자료에 없는 제품명을 말한 문장은 뺀다 (지어낸 약 권유 방지)
        reply = drop_unlisted_drugs(reply, [context])
    reply = with_notice(notice, reply)
    if fixed:
        reply = f"{correction_note(fixed)}\n\n{reply}"

    used = [s for s in done if s.result.observation]
    yield _done(
        ChatResponse(
            reply=reply,
            sources=[src for s in used for src in s.result.sources],
            label_sources=[src for s in used for src in s.result.label_sources],
            web_sources=[src for s in used for src in s.result.web_sources],
                record_sources=[src for s in used for src in s.result.record_sources],
            emergency=False,
            tools_used=tools_used,
            steps=steps,
        )
    )


def chat(
    embedder: EmbeddingProvider,
    llm: LLMProvider,
    prompts: ChatPrompts,
    ctx_factory: Callable[[str, list[float]], ToolContext],
    messages: list[ChatMessage],
    drug_names: Sequence[str] = (),
) -> ChatResponse:
    """진행 상황 없이 최종 답변만 돌려준다 (POST /api/v1/chat)."""
    *_, last = chat_events(embedder, llm, prompts, ctx_factory, messages, drug_names)
    assert last.response is not None  # chat_events는 항상 done으로 끝난다
    return last.response


_LOOKUP_FAILED_FACT = "[식약처 조회 실패] 식약처가 제때 답하지 않아 공식 약 설명서를 받지 못함 (잠시 뒤 다시 물으면 받을 수 있음)"

# (실험) 자료 없이 AI 지식으로 답했을 때 끝에 붙이는 표시 — 공식 설명서 근거 답과 구분되게
AI_KNOWLEDGE_NOTE = "※ 공식 약 설명서에서 찾지 못해 AI가 알고 있는 내용으로 답했어요. 틀릴 수 있으니 약사에게 꼭 확인하세요."


def _lookup_failed_fact(done) -> str:
    """식약처가 답하지 않아 공식 자료를 하나도 못 봤으면 AI에게 줄 사실 한 줄 (permit_notice와 같은 기준)."""
    if any(s.result.lookup_failed for s in done) and not any(s.result.sources or s.result.label_sources for s in done):
        return _LOOKUP_FAILED_FACT
    return ""


def _no_source_reply(llm, prompts, turns, lookup_fact: str, suggestions):
    """(실험) 도구가 다 빈손일 때 AI가 자기 지식으로 쓰는 답. 비거나 숫자 검사에 막히면 None(정해진 답으로)."""
    status = [lookup_fact or "[찾은 자료 없음] 우리 약 데이터·식약처·백과사전에서 질문한 약 정보를 찾지 못함"]
    if suggestions:
        status.append("[비슷한 이름] " + ", ".join(x.name for x in suggestions) + " (답 아래 버튼으로 보임, 같은 약인지는 모름)")
    facts = "\n".join(status)
    yield ChatEvent(type="answering", message="AI가 알고 있는 내용으로 답변을 쓰는 중")
    with error_stage("자료 없이 답변 쓰기"):
        text, blocked, _flags = yield from _stream_reply(llm, prompts.no_source + facts, turns, facts)
    if blocked or not text.strip():
        return None
    yield ChatEvent(type="delta", text="\n\n" + AI_KNOWLEDGE_NOTE)
    return f"{text.strip()}\n\n{AI_KNOWLEDGE_NOTE}"


"""채팅 전체 흐름: 모델 판단 → 반복(계획·도구) → 답. chat_events가 입구."""

import logging
import re
from collections.abc import Callable, Iterator, Sequence
from dataclasses import replace
from pathlib import Path
from typing import Literal, NamedTuple

from app.core.exceptions import error_stage
from app.core.uuid7 import uuid7hex

logger = logging.getLogger(__name__)
from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import ChatTurn, LLMProvider
from app.prompts.base import ChatPrompts
from app.rules.chat_guard import (
    strip_drug_links,
    ANIMAL_WORDS,
    FOOD_WORDS,
    _food_in,
    drop_unasked_food_advice,
    label_mentions_alcohol,
    missing_foods,
    to_vet_voice,
    emergency_reply,
    EMERGENCY_PATTERNS,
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
from app.rules.symptoms import (
    CAPABILITY_REPLY,
    CLARIFY_REPLY,
    OFF_TOPIC_REPLY,
    off_topic_extra,
    RECORD_IMPORT_REPLY,
    drop_unlisted_drugs,
    general_health_question,
    symptom_request,
    to_introduction,
)
from app.schemas.chat import AgentStep, ChatBlock, ChatEvent, ChatLink, ChatMessage, ChatResponse, NameSuggestion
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
from app.services.chat.correct import corrected_name, correction_attempts, correction_candidates, correction_due, correction_note
from app.services.chat.plan import (
    _RECORD_TOOLS,
    MAX_STEPS,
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
)
from app.services.chat.planner_shadow import decide_with_shadow
from app.services.chat.reply import _answer_context, _deltas, _done, _guard_reply, _stream_reply
from app.services.chat.overview import _general_health_reply, _overview_reply, _overview_title
from app.services.chat.multi import _may_ask_several, _multi_drug_events, extract_drug_names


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

# 판단 모델이 받는 형태 (먼저 생각을 쓰고 판단한다 — 생각 없는 결론은 작은 모델이 틀리기 쉽다)
# route는 모델이 정하지 않는다. 모델은 약 이름(drugs)과 내 약 여부(my_drugs)만 뽑고,
# 병용 확인 여부는 _route_from_drugs()가 코드로 정한다.
_JUDGE_SCHEMA = {
    "type": "object",
    "properties": {
        "thought": {"type": "string"},
        "verdict": {"type": "string"},
        "drugs": {"type": "array", "items": {"type": "string"}},
        "my_drugs": {"type": "boolean"},
    },
    "required": ["thought", "verdict"],
}


_VERDICTS = ("emergency", "import", "rewrite", "capability", "drugs", "general", "refuse")

# 응급 패턴 덮어쓰기: 아래에 걸리면 judge verdict와 무관하게 emergency다.
# 사전 필터 방식이다. judge를 부르기 전에 검사해서 걸리면 judge를 부르지 않는다.
# 응급은 빨리 119를 안내해야 해서 judge 호출 지연(초소형 CPU 수 초)을 태우지 않는다.
# 규칙 라우팅 부활이 아니라 안전장치다. 일반 질문 분류는 계속 judge가 맡는다.
# 원본은 safety.py EMERGENCY_PATTERNS 하나뿐이다 (중복 보관 금지).
_EMERGENCY_PRE = re.compile("|".join(f"(?:{p})" for p in EMERGENCY_PATTERNS))
# score.py 호환 별칭 (실패 시 안전망 시절 이름).
_EMERGENCY_FALLBACK = _EMERGENCY_PRE


class JudgeDecision(NamedTuple):
    verdict: str | None
    route: str | None
    via_pattern: bool = False

# judge 출력 예산. 192에서는 생각 모델의 reasoning이 예산을 다 쓰고 답이 비어 형식 오류가 난다.
# 명시적 thinking 끄기가 이 서버에서 먹히지 않아(실측) 예산으로 버틴다. extract는 192 그대로 둔다.
_JUDGE_MAX_TOKENS = 384


def _route_from_drugs(drugs: object, my_drugs: object) -> str | None:
    """병용 확인 경로를 코드로 정한다. 약 2개 이상, 또는 내 약 + 약 1개 이상일 때만."""
    names = [d for d in drugs] if isinstance(drugs, list) else []
    names = [d for d in names if isinstance(d, str) and d.strip()]
    if len(names) >= 2:
        return "check_interactions"
    if my_drugs is True and len(names) >= 1:
        return "check_interactions"
    return None


def _judge_about_drugs(
    llm: LLMProvider, prompts: ChatPrompts, question: str, earlier: list[str] | None = None
) -> JudgeDecision:
    """입구 판단: 모든 질문을 모델이 한 번에 가른다. 규칙 선별은 없다.

    응급 패턴에 걸리면 judge를 부르지 않고 emergency다 (사전 필터).
    생각은 켜지 않는다 — 매 질문마다 부르므로 빠른 호출로, 깊은 판단은 계획 루프가 맡는다.
    모르면 None (약·건강 루프로 간다). 모델이 돌려준 route가 있어도 쓰지 않는다.
    """
    if _EMERGENCY_PRE.search(question):
        return JudgeDecision("emergency", None, True)
    history = "\n".join((earlier or [])[-2:]) or "(없음)"
    system = prompts.judge.replace("{history}", history).replace("{question}", question)
    # 형식 오류(깨진 JSON·빈 답)면 1회만 다시 묻는다. 그래도 틀리면 verdict 없음으로 두고
    # 기존 폴백(약·건강 루프)을 탄다. 서버 오류는 재시도하지 않는다.
    decided: dict | None = None
    for _ in range(2):
        try:
            decided = llm.chat_json(system, [ChatTurn("user", question)], _JUDGE_SCHEMA, _JUDGE_MAX_TOKENS)
        except Exception:
            decided = None
            break
        if isinstance(decided, dict):
            break
        decided = None
    if not isinstance(decided, dict):
        # judge 실패: 패턴은 위에서 이미 걸렀으므로 기존 폴백(약·건강 루프)
        return JudgeDecision(None, None, False)
    verdict = decided.get("verdict")
    if verdict not in _VERDICTS:
        return JudgeDecision(None, None, False)
    route = _route_from_drugs(decided.get("drugs"), decided.get("my_drugs"))
    return JudgeDecision(verdict, route, False)


def _general_answer(llm: LLMProvider, prompts: ChatPrompts, turns: list[ChatTurn]) -> Iterator[ChatEvent]:
    """약·건강 밖의 해롭지 않은 질문에 짧게 답한다 (철벽 대신 약으로 연결).

    _stream_reply가 이미 delta로 내보냈으므로 여기서 또 내보내면 두 번 보인다.
    """
    yield ChatEvent(type="answering", message="답변을 쓰는 중")
    raw, blocked, _ = yield from _stream_reply(llm, prompts.general, turns, "")
    reply = paragraphize(soften_endings(flatten_markdown(raw)))
    if not reply.strip() or blocked:
        reply = OFF_TOPIC_REPLY
    return reply


# 내 약 목록 줄의 효능 ('- **타론캡슐** — 급성 경련성 동통…')
_LISTED_EFFICACY = re.compile(r"^- \*\*.+?\*\* — (.+)$", re.MULTILINE)
RECORD_LIST_INTRO = "내 정보에 저장된 약을 받은 날짜별로 정리했어요."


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
    decision_llm: LLMProvider | None = None,
    planner_llm: LLMProvider | None = None,
    shadow_log_path: str | Path | None = None,
) -> Iterator[ChatEvent]:
    """에이전트를 실행하며 진행 상황을 하나씩 내보낸다. 마지막은 항상 done(최종 답변).

    ctx_factory(search_text, query_vector) -> ToolContext (라우터가 저장소·프로바이더를 묶어 넘긴다).
    prompts: 지금 채팅 모델(CHAT_MODEL)에 맞춘 프롬프트 묶음 (app/prompts/).
    동물 이야기거나 동물용 약 자료로 답하면 상담 대상을 수의사로 바꾼다 (답 경로가 여러 개라 마지막에 한 번에).
    decision_llm이 있으면 judge·추출·plan 결정은 그 모델이 맡고 답변 생성은 llm이 맡는다.
    둘 다 None이면 기존과 완전히 동일하다.
    planner_llm이 있으면 각 결정 뒤에 섀도 플래너를 병행 호출한다 (결과는 버리고 로그만).
    """
    # 앞 답의 약 이름 링크('[타론캡슐](drug:12)')는 AI에게 넘기지 않는다 (번호를 옮겨 적으면 숫자 검사에 걸림)
    messages = [m.model_copy(update={"content": strip_drug_links(m.content)}) for m in messages]
    by_question = bool(ANIMAL_WORDS.search(messages[-1].content))
    # 답 블록 조립 순서: tool 호출과 답 토막이 나온 순서 그대로 쌓는다 (위치·이름 매칭 없음).
    # 같은 답의 블록은 같은 chat_id(uuidv7 32자리 hex)를 갖고 seq 1, 2, 3... 순서대로 붙인다.
    # 변환(동물 말투) 뒤에 쌓아 화면에 보이는 글자와 같게 한다
    chat_id = uuid7hex()
    blocks: list[ChatBlock] = []

    def _next_block(kind: Literal["tool", "answer"], step=None, text: str = "") -> None:
        blocks.append(ChatBlock(kind=kind, chat_id=chat_id, seq=len(blocks) + 1, step=step, text=text))

    for event in _shock_as_shock(_chat_events(
        embedder, llm, prompts, ctx_factory, messages, drug_names, decision_llm, planner_llm, shadow_log_path
    )):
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
        elif event.type == "delta" and event.text:
            if blocks and blocks[-1].kind == "answer":
                blocks[-1].text += event.text
            else:
                _next_block("answer", text=event.text)
        elif event.type == "done" and event.response is not None:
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


def _force_symptom_first(done, verdict, symptom, action, names, base_ctx, search_text):
    """증상 질문인데 계획이 증상 도구를 안 고르면 (행동, 검색어, 생각, 규칙여부), 아니면 None.

    조건: verdict가 drugs이고 규칙이 증상 낱말을 찾았고(흐릿한 되묻기 [] 제외)
    첫 단계이며 약 이름이 없을 때만 끼운다. 약 이름이 있으면 이름 찾기가 우선이다.
    """
    if (
        not done
        and verdict == "drugs"
        and symptom
        and action != SYMPTOM_ACTION
        and not names
        and not has_our_drug(base_ctx)
    ):
        return (SYMPTOM_ACTION, search_text, "(규칙) 증상 질문이라 증상 도구로 먼저 찾는다", True)
    return None


def _chat_events(
    embedder: EmbeddingProvider,
    llm: LLMProvider,
    prompts: ChatPrompts,
    ctx_factory: Callable[[str, list[float]], ToolContext],
    messages: list[ChatMessage],
    drug_names: Sequence[str] = (),
    decision_llm: LLMProvider | None = None,
    planner_llm: LLMProvider | None = None,
    shadow_log_path: str | Path | None = None,
) -> Iterator[ChatEvent]:
    # 결정용 모델: 지정이 없으면 답변 모델과 같다 (기존 동작 그대로)
    dec = decision_llm or llm
    question = messages[-1].content
    turns = _without_repeated_question([ChatTurn(m.role, m.content) for m in messages])

    # 할 수 있는 일을 물으면 AI가 기능 소개로 답한다 (도구 없음). 답이 비거나 막히면 정해진 안내로 대신 답한다
    def _capability_talk(links: Sequence[ChatLink] | None = None) -> Iterator[ChatEvent]:
        yield ChatEvent(type="answering", message="답변을 쓰는 중")
        raw, blocked, _ = yield from _stream_reply(llm, prompts.capability, turns, "")
        reply = soften_endings(flatten_markdown(raw))
        if not reply.strip() or blocked or ungrounded_numbers(reply, ""):
            reply = CAPABILITY_REPLY
        yield _done(ChatResponse(reply=paragraphize(reply), sources=[], emergency=False, links=list(links or [])))

    # 입구 판단은 모델이 한다 (규칙 갈림길 없음). verdict가 답 경로를 정한다.
    # emergency/import/rewrite/capability/general/refuse 중 하나, 약·건강이면 drugs, 모호하면 None → 아래 루프.
    yield ChatEvent(type="status", message="질문 내용을 확인하는 중")
    judge_earlier = [m.content for m in messages[:-1] if m.role == "user"][-2:]
    verdict, route, _ = _judge_about_drugs(dec, prompts, question, judge_earlier)
    if verdict == "emergency":
        # 응급도 모델이 판단한다 — 규칙 선별이 없어 놓칠 수 있다
        yield _done(ChatResponse(reply=emergency_reply(question), sources=[], emergency=True))
        return
    if verdict == "import":
        # 진료정보·약을 내 정보에 넣고 싶다는 요청은 채팅에서 하지 않고 화면으로 안내한다 (PDF 비밀번호·동의는 브라우저 몫)
        step = AgentStep(thought="내 정보 화면으로 안내해요", tool="내 정보에 넣기 안내", query="", found=True, by_rule=False)
        links = [
            ChatLink(label="진료정보 가져오기", page="medications_import"),
            ChatLink(label="내 정보", page="medications"),
        ]
        # 도구 단계가 있으면 화면이 blocks만 그려 delta 없는 답은 빈 말풍선이 된다 — 완성된 답도 delta로 낸다
        yield from _deltas(RECORD_IMPORT_REPLY)
        yield _done(ChatResponse(reply=RECORD_IMPORT_REPLY, sources=[], emergency=False, steps=[step], links=links))
        return
    if verdict == "rewrite":
        # 앞 답변을 요약·쉽게 다시 정리해 달라는 요청이면 도구 없이 앞 답변만 보고 정리한다 (같은 자료를 다시 찾지 않도록)
        # 무엇을 정리할지는 판단 모델이 정한다 — 직전 AI 답변을 쓴다
        previous = next((m.content for m in reversed(messages[:-1]) if m.role == "assistant"), None)
        if previous is not None:
            step = AgentStep(thought="앞 답변에서 중요한 것만 골라요", tool=REWRITE_TOOL, query="", found=True, by_rule=False)
            yield ChatEvent(type="answering", message="앞 답변에서 중요한 것을 고르는 중")
            # 항목별 정리 답변이면 규칙이 줄마다 한 문장으로 줄인다 (AI를 부르지 않음)
            reply = summarize_overview(previous) if is_overview_reply(previous) else None
            if reply is None:
                with error_stage("앞 답변 요약"):
                    fields = llm.chat_json(prompts.summary, [ChatTurn("user", f"[앞 답변]\n{previous}")], _SUMMARY_SCHEMA)
                reply = compose_summary(fields, previous) or summarize(previous)
            yield _done(ChatResponse(reply=reply, sources=[], emergency=False, tools_used=[REWRITE_TOOL], steps=[step]))
            return
    if verdict == "capability":
        # 할 수 있는 일을 물으면 AI가 기능 소개로 답한다 (도구 없음). 답이 비거나 막히면 정해진 안내로 대신 답한다
        want_link = bool(re.search(r"등록|내 약|추가|넣|올리|add|register|save|upload|enroll", question, re.IGNORECASE))
        links = [ChatLink(label="내 정보", page="medications")] if want_link else []
        yield from _capability_talk(links=links)
        return
    if verdict == "general":
        reply = yield from _general_answer(llm, prompts, turns)
        yield _done(ChatResponse(reply=reply, sources=[], emergency=False, tools_used=[], steps=[]))
        return
    if verdict == "refuse":
        reply = OFF_TOPIC_REPLY + off_topic_extra(question)
        yield from _deltas(reply)
        yield _done(ChatResponse(reply=reply, sources=[], emergency=False, tools_used=[], steps=[]))
        return
    # drugs·모름 — 아래 루프에서 찾는다 (모름은 AI·도구가 판단한다)

    # 증상으로 약 찾기 ('술 마시고 잠 깨는 약 뭐 있어?')는 AI가 도구(find_drugs_by_symptom)로 찾는다.
    # 찾을 말이 없으면 ('아픈데 무슨 약 먹어?') 계획이 ANSWER로 되묻는다 (프롬프트 규칙).
    # 아래 symptom은 근거 없는 약 이름 방지를 위한 표시로만 쓴다
    clarified = len(messages) >= 2 and messages[-2].role == "assistant" and messages[-2].content.startswith(CLARIFY_REPLY[:20])
    symptom = symptom_request(question, clarified)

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
    # 힌트는 모델이 정한다 — 규칙은 알려주지 않는다. 폴백 사슬은 빈 힌트로 돈다
    hints: list[str] = []

    # 여러 약을 물으면 약마다 따로 찾는다 (한 문장으로 찾으면 첫 약만 찾고 나머지는 AI가 지어냄 — 실측).
    # 사진에서 고른 약은 이름이 오고, 글자로 친 질문은 약 이름 같은 낱말이 2개 이상일 때만 AI에게 약 이름을 뽑게 한다
    names = list(dict.fromkeys(n.strip() for n in drug_names if n.strip()))
    # '각각 부작용은 뭐야?'처럼 약 이름이 없는 이어지는 질문은 바로 앞 질문의 약들을 이어받는다
    # (실측: 이어받지 않으면 한 번만 찾아 첫 약만 찾고, 나머지 약의 부작용은 AI가 지어냄)
    name_text = question if own_words or not earlier else earlier[-1]
    name_words = own_words or [w for w in keywords(name_text, limit=5) if w not in _NOT_DRUG_WORDS and not _REWRITE_REQUEST.search(w)]
    # 병용 확인 질문은 약 이름을 뽑지 않는다 — 판단 모델의 route가 병용 확인 도구를 가리킨다
    if route != "check_interactions" and len(names) < 2 and _may_ask_several(name_words, hints):
        yield ChatEvent(type="status", message="질문에서 약 이름을 찾는 중")
        names = extract_drug_names(dec, prompts, name_text)
    if len(names) >= 2 and route != "check_interactions":
        # 여러 약이어도 병용 확인 질문이면 약마다 찾지 않고 병용 확인 도구가 맡는다 (판단 모델이 가름)
        yield from _multi_drug_events(
            embedder, llm, prompts, base_ctx, turns, question, names, hints, dec, planner_llm, shadow_log_path
        )
        return

    # 3) 생각 → 도구 → 결과 보기를 반복한다
    done: list[_Step] = []
    model_answered_empty = False  # 자료 없이 답하겠다고 모델이 정함 (되묻기 등) — 빈손 안내를 건너뛰고 답을 쓰게 한다

    for _ in range(MAX_STEPS):
        # 증상 도구가 빈손으로 끝났는데 약 이름도 없으면 약 검색 사슬을 더 돌지 않고 답한다
        # (실측: '딸꾹질이 안 멈춰'에 증상 1번+약 검색 3번을 돌고 '찾지 못했어요')
        if (
            not _has_result(done)
            and any(s.action == SYMPTOM_ACTION for s in done)
            and not has_our_drug(base_ctx)
        ):
            break
        yield ChatEvent(type="thinking", message="다음에 할 일을 생각하는 중")
        # 구성 A 배선: 결정은 dec(지정 없으면 llm)가 맡고 답변은 llm이 쓴다.
        # planner_llm이 있으면 섀도 플래너를 병행 호출하고 결과는 버린다.
        if planner_llm is None:
            action, query, thought, by_rule = yield from decide(dec, prompts, turns, done, hints, search_text)
        else:
            action, query, thought, by_rule = yield from decide_with_shadow(
                dec, prompts, turns, done, hints, search_text, planner_llm, shadow_log_path
            )
        # 증상 질문인데 계획이 증상 도구를 안 고르면 규칙이 한 번 끼운다.
        # 판정 프롬프트도 증상 우선이라 하지만 초소형이 무시할 때가 있다 (실측 exp-09/10).
        # 약 이름이 있으면 이름 찾기가 우선이라 끼우지 않는다.
        forced = _force_symptom_first(done, verdict, symptom, action, names, base_ctx, search_text)
        if forced is not None:
            action, query, thought, by_rule = forced
        if action == ANSWER:
            model_answered_empty = not done
            break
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
        if not found and correction_due(done):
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
        AgentStep(thought=s.thought, tool=TOOLS[s.action].label, query=s.query, found=bool(s.result.observation), by_rule=s.by_rule)
        for s in done
    ]
    tools_used = [TOOLS[s.action].label for s in done]

    # 빈손이면 판단 모델에게 다시 묻는다 (규칙 선별 없음 — 모르면 약 질문으로 보고 자료 부족으로 답한다)
    if not _has_result(done):
        yield ChatEvent(type="status", message="질문 내용을 확인하는 중")
        verdict, _, _ = _judge_about_drugs(dec, prompts, question, earlier)
        if verdict == "general":
            reply = yield from _general_answer(llm, prompts, turns)
            yield _done(
                ChatResponse(reply=reply, sources=[], emergency=False, tools_used=tools_used, steps=steps)
            )
            return
        elif verdict == "refuse":  # 관련 없음으로 안내한다. 모름(None)은 약 질문으로 보고 아래로 간다
            reply = OFF_TOPIC_REPLY + off_topic_extra(question)
            yield from _deltas(reply)
            yield _done(ChatResponse(reply=reply, sources=[], emergency=False, tools_used=tools_used, steps=steps))
            return

    # 내 기록만 찾고 결과가 비었으면 NO_SOURCE 고정문 대신 모델이 빈 기록 안내를 쓰게 한다
    records_empty = (
        any(s.action in _RECORD_TOOLS for s in done)
        and bool(done)
        and all(s.action in _RECORD_TOOLS for s in done)
        and not _has_result(done)
    )
    # 약 이름 없이 몸 상태·증상을 물었는데 자료가 없으면 MedGemma가 자기 의학 지식으로 일반 건강 정보를 답한다
    # (표시를 붙여 근거 기반 답과 구분. 약 이름·숫자·단정 문장은 규칙이 뺀다)
    # 증상 도구를 써 봤으면 사전에 없는 증상('딸꾹질')도 증상 질문으로 본다
    if not _has_result(done) and (
        general_health_question(question) or any(s.action == SYMPTOM_ACTION for s in done)
    ):
        reply = _general_health_reply(llm, prompts, turns)
        if reply:
            yield ChatEvent(type="answering", message="일반 건강 정보로 답변을 쓰는 중")
            yield from _deltas(reply)
            yield _done(ChatResponse(reply=reply, sources=[], emergency=False, tools_used=tools_used, steps=steps))
            return

    # 도구 결과가 하나도 없으면 AI를 부르지 않는다. 약 이름이 오타일 수 있으니 비슷한 이름을 찾아 제안한다.
    # 다만 모델이 자료 없이 답하겠다고 했으면 (되묻기 등) 그대로 답을 쓰게 한다 — 제안할 이름이 있으면 제안을 우선한다
    suggestions: list[NameSuggestion] = []
    if not _has_result(done):
        yield ChatEvent(type="status", message="비슷한 약 이름을 찾는 중")
        suggestions = [NameSuggestion(original=x.original, name=x.name) for x in base_ctx.web.suggest(search_text)]
    if not _has_result(done) and (not model_answered_empty or suggestions) and (not records_empty or suggestions):
        reply = SUGGEST_REPLY if suggestions else NO_SOURCE_REPLY
        yield from _deltas(reply)
        yield _done(
            ChatResponse(reply=reply, sources=[], emergency=False, tools_used=tools_used, steps=steps, suggestions=suggestions)
        )
        return

    # 4) 모은 도구 결과로 답변
    context = _answer_context(done)
    used = [s for s in done if s.result.observation]
    # 물은 항목(부작용 등)이 찾은 자료에 아예 없으면 AI를 부르지 않는다 (지어내지 않도록)
    lacking = missing_topics(question, context)
    if lacking and not records_empty:
        yield from _deltas(topics_not_found_reply(lacking))
        yield _done(
            ChatResponse(
                reply=topics_not_found_reply(lacking),
                sources=[src for s in used for src in s.result.sources],
                label_sources=[src for s in used for src in s.result.label_sources],
                web_sources=[src for s in used for src in s.result.web_sources],
                emergency=False,
                tools_used=tools_used,
                steps=steps,
            )
        )
        return
    yield ChatEvent(type="answering", message="찾은 자료로 답변을 쓰는 중")
    # 오타 교정으로 찾았으면 무엇을 기준으로 답하는지 맨 먼저 밝힌다 (스트리밍 첫 조각으로 내보낸다)
    fixed = corrected_name(done)
    if fixed:
        yield ChatEvent(type="delta", text=correction_note(fixed))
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
    if is_overview(question) and not from_web and not symptom_steps and not from_records:
        yield ChatEvent(type="answering", message="설명서 내용을 항목별로 정리하는 중")
        # 우리 약 데이터에서 찾은 약이면 머리줄 이름에 약 번호 링크 (식약처에서 방금 찾은 약은 아직 번호가 없음)
        ids = {src.product_name: src.drug_id for s in done for src in s.result.sources if getattr(src, "kind", "") == "human"}
        reply = yield from _overview_reply(llm, prompts, context, prescription, _overview_title(context, ids))
        if reply:
            yield from _deltas(reply)
    if reply is None:
        # 질문한 음식(우유 등)이 자료에 없으면 AI에게 먼저 알려 '없어요 → 대신 설명서의 술 주의' 순서로 쓰게 한다
        foods = missing_foods(question, context)
        record_steps = [s for s in done if s.action in _RECORD_TOOLS and s.result.appendix]
        record_names = [n for s in record_steps for n in s.result.record_names]
        system = (
            prompts.answer_empty_records(
                _hide_record_names(context, record_names, question),
                "in 1-2 sentences",
            )
            if records_empty
            else prompts.answer(
                _hide_record_names(context, record_names, question),
                _answer_length(prompts, question),
                from_web,
                symptom=bool(symptom_steps),
                missing_foods=foods,
                label_alcohol=label_mentions_alcohol(context),
                records=from_records,
            )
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
        # 질문에 나온 음식이 자료에 없으면 AI가 프롬프트 규칙대로 '없어요' + 약사 확인으로 답한다.
        # 규칙이 문장을 자르거나 덧붙이지 않는다 — 모델이 판단한다
        reply = _guard_reply(text, blocked, context, WEB_NUMBER_REPLY if from_web else UNGROUNDED_REPLY, prescription, flags=flags)
        # 안전망: 내 기록 답은 근거에 음식이 있을 수 없으니, 질문에 음식이 없는데 모델이 꺼낸 음식 조언은 뺀다
        # (실측: '리스트업 해서 자세하게'에 앞 대화 어디에도 없는 술 이야기가 붙음)
        if from_records:
            reply = drop_unasked_food_advice(reply, question)
        elif any(_food_in(w, reply) for w in FOOD_WORDS) and not any(_food_in(w, question) for w in FOOD_WORDS):
            # tripwire: 기록 외 답에서도 질문에 없는 음식이 나오면 입력(질문·도구)을 남긴다 (오염 추적용)
            logger.warning(
                "질문에 없는 음식이 답변에 나옴 question=%r tools=%s reply=%r",
                question[:100], tools_used, reply[:200],
            )
        # 안전망: 부작용을 물었는데 설명서의 심한 부작용('치명적… 출혈')을 AI가 말하지 않으면 원문 한 줄을 앞에 붙인다
        if "부작용" in asked_topics(question):
            reply = ensure_serious_side_effect(reply, context)
    # 병용 규칙이 찾은 경고는 AI가 빠뜨려도 답에 넣는다 (판정은 규칙이 한다)
    reply = ensure_warnings(reply, [w for s in done for w in s.result.warnings])
    # 안전망: 병용 질문인데 AI 답에 상대 약 이야기가 없으면 설명서에서 그 약(분류)이 적힌 대목을 원문으로 붙인다
    # (설명서는 '와파린' 대신 '항응고제'처럼 분류로 적는다. 분류는 규칙 사전 rules/drug_classes가 정함)
    if not symptom_steps:
        reply, cautioned = ensure_interaction_caution(reply, question, context)
        if cautioned:
            # 설명서에 실제로 주의가 있으니 '경고가 확인되지 않았다고…' 안내는 모순이라 뺀다
            reply = re.sub(r"\n*" + re.escape(SAFETY_NOTE), "", reply).strip()
    # 증상으로 약 찾기: 찾은 약 밖의 제품명을 말한 문장은 빼고, 근거(효능 원문 목록)는 규칙이 답 아래에 붙인다
    # (병용 경고처럼 AI가 빠뜨리거나 바꿔 말해도 원문 근거는 그대로 보인다)
    if symptom_steps:
        reply = to_introduction(drop_unlisted_drugs(reply, [n for s in symptom_steps for n in s.result.drug_names or ()]))
        reply = "\n\n".join(x for x in [reply, *dict.fromkeys(s.result.appendix for s in symptom_steps)] if x)
    elif symptom:
        # 증상 질문을 다른 자료(백과사전 등)로 답했으면 그 자료에 없는 제품명을 말한 문장은 뺀다 (지어낸 약 권유 방지)
        reply = drop_unlisted_drugs(reply, [context])
    if fixed:
        reply = f"{correction_note(fixed)}\n\n{reply}"

    used = [s for s in done if s.result.observation]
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


def chat(
    embedder: EmbeddingProvider,
    llm: LLMProvider,
    prompts: ChatPrompts,
    ctx_factory: Callable[[str, list[float]], ToolContext],
    messages: list[ChatMessage],
    drug_names: Sequence[str] = (),
    decision_llm: LLMProvider | None = None,
    planner_llm: LLMProvider | None = None,
    shadow_log_path: str | Path | None = None,
) -> ChatResponse:
    """진행 상황 없이 최종 답변만 돌려준다 (POST /api/v1/chat)."""
    *_, last = chat_events(
        embedder, llm, prompts, ctx_factory, messages, drug_names, decision_llm, planner_llm, shadow_log_path
    )
    assert last.response is not None  # chat_events는 항상 done으로 끝난다
    return last.response

"""F07 AI 채팅 — 생각하고 도구를 부르는 에이전트 (ReAct). 차례대로 처리한다 (라우터가 모델을 교체하며 응답).

1) 응급 표현 확인 (rules/chat_guard.py) → 감지되면 AI를 부르지 않고 고정 안내
2) 질문을 임베딩(bge-m3) — 반복 전에 한 번만 해서 모델 교체를 질문당 한 번으로 줄인다
3) 반복 (최대 MAX_STEPS번): AI(MedGemma)가 JSON 스키마로 {생각, 행동, 검색어}를 낸다
   - 행동 = 도구 하나 / answer(모은 결과로 답하기) / none(잡담, 첫 단계만)
   - 키워드 규칙은 결정하지 않고 '힌트'로만 프롬프트에 넣는다
   - 규칙이 대신 정하는 경우: AI 형식이 틀림, 결과 하나 없이 answer, 같은 도구·검색어 반복
     (약 정보는 우리 데이터 → 식약처 약 설명서 → 백과사전 순서로 이어 간다)
4) 모은 도구 결과만 근거로 AI가 친근한 말투로 답한다. 결과가 하나도 없으면 AI를 부르지 않는다
5) 숫자 검사 (규칙): 도구 결과에 없는 숫자가 답변에 있으면 막는다 — 지어낸 용량·횟수 방지
"""

import json
import re
from itertools import chain
from collections.abc import Callable, Generator, Iterator, Sequence
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass, replace

from app.providers.embedding.base import EmbeddingProvider
from app.providers.llm.base import ChatTurn, LLMProvider
from app.prompts.base import ChatPrompts
from app.rules.chat_guard import (
    ANIMAL_WORDS,
    drop_missing_food_claims,
    cut_fabricated_turns,
    drop_contradicting_no_info,
    drop_leading_join,
    is_fabricated_turn,
    strip_tool_echo,
    is_instruction_echo,
    label_mentions_alcohol,
    missing_foods,
    soften_ungrounded_bans,
    GENERAL_HEALTH_NOTE,
    drop_number_sentences,
    to_vet_voice,
    emergency_reply,
    NO_SOURCE_REPLY,
    SAFETY_NOTE,
    UNGROUNDED_REPLY,
    WEB_NUMBER_REPLY,
    check_message,
    claims_no_side_effects,
    no_info_note,
    flatten_markdown,
    soften_endings,
    DOSE_NOTE,
    SUGGEST_REPLY,
    drop_dose_advice,
    drop_overconfident,
    is_dose_advice,
    has_overconfident_claim,
    CLINICIAN_NOTE,
    ParagraphBreaker,
    paragraphize,
    patient_voice,
    compose_summary,
    compose_overview,
    ensure_warnings,
    is_overview_reply,
    summarize,
    summarize_overview,
    no_self_stop,
    no_self_stop_all,
    shorten_answer_list,
    shorten_answer_lists,
    to_patient_voice,
    ungrounded_numbers,
    missing_drug_note,
    UNVERIFIED_NOTE,
    drop_ungrounded_lists,
    ensure_serious_side_effect,
    plain_shock,
    trim_ungrounded_list,
    topics_not_found_reply,
)
from app.providers.web_search.text import clean_query, keywords
from app.rules.drug_classes import ensure_interaction_caution
from app.rules.symptoms import (
    CLARIFY_REPLY,
    OFF_TOPIC_REPLY,
    drop_unlisted_drugs,
    general_health_question,
    off_topic_question,
    symptom_request,
    to_introduction,
)
from app.schemas.chat import AgentStep, ChatEvent, ChatMessage, ChatResponse, NameSuggestion
from app.services.chat_tools import (
    ANSWER,
    FOOD_WORDS,
    NO_TOOL,
    SEARCH_CHAIN,
    TOOLS,
    ToolContext,
    ToolResult,
    asked_topics,
    has_our_drug,
    missing_topics,
    run_tool,
)

# 약·건강과 관련 없는 질문 — 검색 없이 정해진 안내로 답한다 (decide가 돌려주는 행동, AI에게는 보이지 않음)
OFF_TOPIC = "off_topic"

# 한 질문에 부를 수 있는 도구 수
MAX_STEPS = 4
_QUERY_LIMIT = 40

_PLAN_SCHEMA = {
    "type": "object",
    "properties": {
        # 생각을 먼저 쓰게 해서 행동을 고르기 전에 판단하도록 한다 (출력 순서 = 속성 순서)
        "thought": {"type": "string", "maxLength": 120},
        "action": {"type": "string", "enum": [*TOOLS, ANSWER, NO_TOOL]},
        "query": {"type": "string", "maxLength": _QUERY_LIMIT},
    },
    "required": ["thought", "action", "query"],
}

# '뭐야·알려줘'처럼 약 전체를 묻는 말
_OVERVIEW_WORDS = re.compile(r"뭐야|뭔가요|뭐예요|뭐에요|무슨\s*약|어떤\s*약|알려|설명|정보")


def is_overview(question: str) -> bool:
    """약 이름만 묻거나 약 전체를 묻는 질문인지 (부작용 등 특정 항목을 콕 집어 물으면 아님)."""
    if asked_topics(question):
        return False
    return len(question.split()) == 1 or bool(_OVERVIEW_WORDS.search(question))


def _answer_length(prompts: ChatPrompts, question: str, one_of_many: bool = False) -> str:
    if not is_overview(question):
        return prompts.length_short
    return prompts.length_overview_one if one_of_many else prompts.length_overview


# 계획 프롬프트의 {tools} 자리: 도구 목록 + answer·none
_TOOL_LINES = (
    "".join(f"- {t.name}: {t.description}\n" for t in TOOLS.values())
    + f"- {ANSWER}: [지금까지 한 일]의 결과로 질문에 답할 수 있을 때\n"
    f"- {NO_TOOL}: 인사·감사·잡담처럼 약 정보가 필요 없는 말 (첫 단계에서만)\n"
)

# '요약해 줘·짧게 말해 줘'처럼 앞 답변을 다시 정리해 달라는 요청. 도구는 부르지 않는다.
# AI는 정해진 칸(대표 부작용·조심할 사람)만 고르고, 규칙이 앞 답변의 같은 주제 문장에 있는 항목인지 확인한 뒤 문장을 만든다.
# 못 고르면 규칙이 앞 답변을 줄인다.
_SUMMARY_SCHEMA = {
    "type": "object",
    "properties": {
        "side_effects": {"type": "array", "items": {"type": "string", "maxLength": 20}, "maxItems": 3},
        "avoid": {"type": "array", "items": {"type": "string", "maxLength": 30}, "maxItems": 2},
    },
    "required": ["side_effects", "avoid"],
}
# '쉽게·다시 알려줘'는 요약이 아니라 다시 묻는 말일 수 있어 넣지 않는다 (요약·간략하게처럼 줄여 달라는 말만)
_REWRITE_REQUEST = re.compile(r"요약|간략|짧게|간단(?:히|하게)|한\s*줄로|줄여|핵심만|다시\s*정리|정리해")
# 요청 낱말을 뺀 뒤 남는 동사 조각 ('해서', '해줘')은 약 이름이 아니다
_VERB_PIECE = re.compile(r"(?:해|줘|요|서|게|고)$")
REWRITE_TOOL = "앞 답변 요약"
# 요약 요청에 같이 쓰는 말 — 약 이름이 아니다 ('대신 요약해줘'·'이거 요약해줘'·'위에 내용 요약해줘')
# (실측: '대신'을 앞 답변에 없는 새 약 이름으로 보고 처음부터 다시 찾아 답함)
_REWRITE_FILLER = {
    "대신", "그럼", "그냥", "다시", "한번", "한번만", "좀", "조금", "방금", "아까", "지금",
    "이거", "이것", "그거", "그것", "저거", "저것", "위", "위에", "앞", "앞에", "내용", "답변", "대답", "설명", "정보", "말",
    "각각", "둘다", "셋다", "모두", "전부", "다들", "약들", "이것들", "그것들", "모든", "전체",
}


def rewrite_target(messages: list[ChatMessage]) -> str | None:
    """마지막 질문이 앞 답변을 다시 정리해 달라는 요청이면 그 앞 답변, 아니면 None.

    '타이레놀 요약해 줘'처럼 앞 답변에 없는 약 이름이 있으면 새 질문으로 보고 찾는다.
    """
    question = messages[-1].content
    previous = next((m.content for m in reversed(messages[:-1]) if m.role == "assistant"), None)
    if not previous or not _REWRITE_REQUEST.search(question):
        return None
    rest = [
        w for w in keywords(_REWRITE_REQUEST.sub(" ", question), limit=5)
        if not _VERB_PIECE.search(w) and w not in _REWRITE_FILLER
    ]
    return previous if all(w in previous for w in rest) else None


# 약 이름이 아닌 사람·음식 낱말 ('임산부도 먹어도 돼?'·'커피는?'은 앞 질문의 약을 이어서 묻는 질문이다)
_NOT_DRUG_WORDS = {
    "임산부", "임신", "임신부", "수유", "수유부", "어린이", "아이", "아기", "노인", "고령자",
    *FOOD_WORDS,
    # 여러 약을 가리키는 말 ('각각 부작용은 뭐야?'는 앞 질문의 약들을 묻는다)
    "각각", "둘다", "셋다", "모두", "전부", "다들", "약들", "이것들", "그것들",
}

# 검색에 쓸 최근 사용자 질문 수 ("그럼 술은?" 같은 이어지는 질문도 앞 질문의 약 이름으로 찾도록)
_SEARCH_TURNS = 3

FOOD_HINT = "lookup_drug_label"
# 힌트 키워드 (결정하지 않고 AI에게 알려만 준다). 맞는 것을 모두 알려 준다
_KEYWORD_HINTS: tuple[tuple[str, str], ...] = (
    (r"같이|함께|병용|겹치|중복", "check_interactions"),
    # 음식 주의 데이터는 넣지 않기로 함(팀 결정) — 술·음식 질문은 식약처 설명서의 상호작용·주의사항으로 찾는다
    (r"술|음주|자몽|우유|커피|콜라|주스|녹차|음식", FOOD_HINT),
    (r"내\s*약|내가\s*(먹는|먹고|복용)|복용\s*중|등록한", "get_my_meds"),
    (r"날짜|기록|내역|메모|진찰|진료|며칠|언제|기간", "list_my_record_dates"),
    (r"^\s*(안녕|고마워|고맙|감사|반가|ㅎㅇ|하이|수고|잘\s*가|ㅋㅋ|ㅎㅎ)|누구(야|세요|니)\s*\??\s*$", NO_TOOL),
)


def keyword_hints(question: str) -> list[str]:
    """질문 키워드로 맞을 가능성이 높은 행동들 (순서 = 규칙 순서)."""
    hints = [tool for pattern, tool in _KEYWORD_HINTS if re.search(pattern, question)]
    # '같이 먹으면 안 되는 음식'처럼 음식 낱말이 있으면 '같이'는 음식 이야기다
    if FOOD_HINT in hints and "check_interactions" in hints:
        hints.remove("check_interactions")
    return list(dict.fromkeys(hints))


@dataclass(frozen=True)
class _Step:
    action: str
    query: str
    ai_query: str  # AI가 처음 적은 검색어 (못 찾아 원래 질문으로 다시 찾았으면 query와 다르다)
    thought: str
    by_rule: bool
    result: ToolResult


def _search_key(query: str) -> frozenset[str] | str:
    return frozenset(keywords(query, limit=5)) or query


def _invented_query(query: str, turns: list[ChatTurn]) -> bool:
    """AI가 적은 검색어의 낱말이 대화 어디에도 없는지 (앞 3글자로 본다: '타이레놀정' ↔ '타이레놀', '타이레놀 정 500mg').

    실측: '파이썬으로 정렬 코드 짜줘'에 MedGemma 4B가 계획 프롬프트의 예시 '타이레놀'을 검색어로 적어 타이레놀 설명을 답함.
    """
    words = keywords(query, limit=5)
    said = re.sub(r"\s+", "", " ".join(t.content for t in turns))
    return bool(words) and not any(re.sub(r"\s+", "", w)[:3] in said for w in words)


def _has_result(done: list[_Step]) -> bool:
    return any(s.result.observation for s in done)


def rule_next(done: list[_Step], hints: list[str]) -> str:
    """AI 대신 규칙이 다음 행동을 정한다.

    결과가 하나라도 있으면 답하기. 첫 단계면 힌트(없으면 우리 약 검색).
    결과가 없으면 약 정보 순서(우리 데이터 → 식약처 → 백과사전)에서 아직 안 쓴 것.
    """
    if _has_result(done):
        return ANSWER
    if not done:
        return hints[0] if hints else SEARCH_CHAIN[0]
    used = {s.action for s in done}
    if SYMPTOM_ACTION in hints and SYMPTOM_ACTION not in used:
        return SYMPTOM_ACTION
    # 병용 규칙에서 못 찾았으면 식약처 설명서의 상호작용·주의사항을 먼저 본다 (우리 약 검색엔 병용 정보가 없음)
    if "check_interactions" in used and "lookup_drug_label" not in used:
        return "lookup_drug_label"
    return next((tool for tool in SEARCH_CHAIN if tool not in used), ANSWER)


# 생각(thought)은 검사 없이 화면에 바로 보이므로 결론처럼 보이는 말은 내보내지 않는다
# (실측: 찾기도 전에 "정보가 없습니다. 따라서 안전하다고…")
_THOUGHT_CONCLUSION = re.compile(r"없습니다|없어요|없다\b|안전|괜찮|문제\s*없|(먹어|드셔|복용해)도\s*(됩|돼)")
_THOUGHT_LIMIT = 60


# 생각에는 '무엇을 왜 찾는지'만 보인다. 찾는다는 말이 없으면 사실을 단정한 말일 수 있다
# (실측: '프라네어캡슐은 탁센의 한 종류예요' — 틀린 말이 그대로 화면에 보임)
_THOUGHT_INTENT = re.compile(r"찾|검색|확인|알아보|살펴|조회|봐야|본다|볼게|보겠")


def _clean_thought(thought: str, action: str) -> str:
    label = TOOLS[action].label if action in TOOLS else ""
    # '탁센은 나프록센의 약칭이에요. 나프록센을 찾을게요'처럼 단정이 섞이면 찾는다는 문장만 남긴다
    thought = " ".join(x for x in re.split(r"(?<=[.?!])\s+", thought) if _THOUGHT_INTENT.search(x))
    if not thought or _THOUGHT_CONCLUSION.search(thought):
        return f"'{label}' 도구로 찾아볼게요" if label else ""
    thought = soften_endings(thought)
    return thought if len(thought) <= _THOUGHT_LIMIT else thought[: _THOUGHT_LIMIT - 1] + "…"


def _rule_query(done: list[_Step], default_query: str) -> str:
    """규칙이 정한 단계의 검색어: AI가 앞에서 적은 약 이름이 있으면 그것, 없으면 질문 문장.

    문장 전체로 찾으면 '음식' 같은 낱말 때문에 관련 없는 백과사전 글이 걸린다 (실측: '겨울철 감기에 좋은 음식').
    """
    return next((s.ai_query for s in reversed(done) if s.ai_query and s.ai_query != default_query), default_query)


def _hint_text(prompts: ChatPrompts, hints: list[str]) -> str:
    return prompts.hint.replace("{hints}", ", ".join(hints)) if hints else ""


def _done_text(done: list[_Step], limit: int) -> str:
    if not done:
        return "(아직 없음)\n"
    lines = []
    for i, s in enumerate(done, 1):
        obs = s.result.observation[:limit] or "결과 없음"
        lines.append(f"{i}. {s.action}(query='{s.query}') → {obs}")
    return "\n".join(lines) + "\n"


# 계획 JSON이 만들어지는 동안 생각(thought) 칸의 글자를 꺼낸다 (스키마 순서상 thought가 먼저 나온다)
_PARTIAL_THOUGHT = re.compile(r'"thought"\s*:\s*"((?:[^"\\]|\\.)*)(")?')


def _partial_thought(raw: str) -> tuple[str, bool] | None:
    """만들어지는 중인 JSON에서 (생각 글자, 칸이 닫혔는지). 아직 생각 칸이 없으면 None."""
    m = _PARTIAL_THOUGHT.search(raw)
    if not m:
        return None
    body = m.group(1)
    if body.endswith("\\") and not body.endswith("\\\\"):
        body = body[:-1]  # 반쯤 온 이스케이프는 다음 조각에서
    try:
        text = json.loads(f'"{body}"')
    except ValueError:
        text = body.replace('\\"', '"')
    return text, m.group(2) is not None


def _visible_thought(text: str, closed: bool) -> str | None:
    """스트리밍 중 화면에 보여도 되는 생각. 결론처럼 보이는 말이 나오면 None(더 보내지 않음).

    최종 생각은 _clean_thought가 따로 다듬는다. 여기서는 같은 규칙을 조각마다 적용한다:
    끝나지 않은 마지막 낱말은 기다리고(결론 말이 반쯤 보이지 않게), 끝난 문장 중 찾는다는 말이 없는 문장은 뺀다.
    """
    if not closed:
        text = text.rsplit(" ", 1)[0] if " " in text else ""
    text = text.strip()
    if _THOUGHT_CONCLUSION.search(text):
        return None
    parts = re.split(r"(?<=[.?!])\s+", text)
    finished, last = (parts, "") if closed else (parts[:-1], parts[-1])
    keep = [x for x in finished if _THOUGHT_INTENT.search(x)]
    shown = " ".join(keep + ([last] if last else []))
    return shown if len(shown) <= _THOUGHT_LIMIT else shown[: _THOUGHT_LIMIT - 1] + "…"


def _plan_json(raw: str) -> dict:
    try:
        parsed = json.loads(raw)
    except ValueError:
        return {}
    return parsed if isinstance(parsed, dict) else {}


def decide(
    llm: LLMProvider,
    prompts: ChatPrompts,
    turns: list[ChatTurn],
    done: list[_Step],
    hints: list[str],
    default_query: str,
    off_topic: Callable[[], bool] | None = None,
) -> Generator[ChatEvent, None, tuple[str, str, str, bool]]:
    """다음 행동 하나: (행동, 검색어, 생각, 규칙이 정했는지).

    off_topic: AI가 잡담(none)을 골랐을 때 약·건강과 관련 없는 질문인지 규칙으로 확인 (맞으면 OFF_TOPIC).

    계획을 받는 동안 AI의 생각을 'thought' 이벤트로 흘려 보낸다(받은 데까지의 전체 글, 바뀔 때만).
    """
    # 안전망: 도구는 AI가 고르고, 규칙은 AI가 고른 길이 막혔을 때만 나선다 (규칙이 먼저 정하지 않는다).
    # 증상 질문인데 약 이름으로 찾는 도구가 결과 없이 끝나면 다음은 증상으로 약 찾기
    # (실측: '기침이 안멈춰'에 우리 약 검색을 두 번 부르고 식약처·백과사전까지 갔다가 '찾지 못했어요')
    last = done[-1] if done else None
    if (
        last is not None
        and last.action in _NAME_TOOLS
        and not last.result.observation
        and SYMPTOM_ACTION in hints
        and not any(s.action == SYMPTOM_ACTION for s in done)
    ):
        return SYMPTOM_ACTION, _rule_query(done, default_query), "(규칙) 약 이름으로 못 찾아 증상으로 약 찾기", True

    system = (
        prompts.plan.replace("{tools}", _TOOL_LINES)
        .replace("{hint}", _hint_text(prompts, hints))
        .replace("{done}", _done_text(done, prompts.plan_observation_limit))
    )
    raw, shown, stopped = "", "", False
    for piece in llm.chat_json_stream(system, turns, _PLAN_SCHEMA):
        raw += piece
        if stopped:
            continue
        partial = _partial_thought(raw)
        if partial is None:
            continue
        visible = _visible_thought(*partial)
        if visible is None:
            stopped = True  # 결론 말이 나왔으면 그 뒤 생각은 보이지 않는다 (도구 단계에서 다듬은 생각으로 바뀜)
            continue
        if visible != shown:
            shown = visible
            yield ChatEvent(type="thought", text=visible)
    decision = _plan_json(raw)
    action = decision.get("action")
    thought = str(decision.get("thought") or "").strip()
    # 검색어에서 '상호작용' 같은 말을 떼고 약 이름만 남긴다
    query = clean_query(str(decision.get("query") or ""))[:_QUERY_LIMIT] or default_query
    if action in _NAME_TOOLS and _invented_query(query, turns):
        # 질문에 없는 약 이름을 지어냈으면 그 이름으로 찾지 않는다. 관련 없는 질문이면 안내, 아니면 원래 질문으로 찾음
        if not done and off_topic is not None and off_topic():
            return OFF_TOPIC, "", "(규칙) 약·건강과 관련 없는 질문이라 찾지 않음", True
        query = default_query
    # 같은 검색인지는 검색어에서 뽑은 약 이름으로 본다 ('와파린' = '와파린 주의사항')
    previous = {(s.action, _search_key(q)) for s in done for q in (s.query, s.ai_query)}

    reason = None
    if action not in TOOLS and action not in (ANSWER, NO_TOOL):
        reason = "AI 응답 형식이 맞지 않아 규칙으로 진행"
    elif action == NO_TOOL and done:
        action = ANSWER  # 잡담은 첫 단계에서만 — 이미 도구를 썼으면 답하기로 본다
    elif action == NO_TOOL and NO_TOOL not in hints and off_topic is not None and off_topic():
        # AI도 관련 없다고 보고, 규칙도 약·건강 낱말이 없고 우리 약 DB에 그 이름이 없다고 봄 → 찾지 않고 안내
        return OFF_TOPIC, "", "(규칙) 약·건강과 관련 없는 질문이라 찾지 않음", True
    elif action == NO_TOOL and NO_TOOL not in hints:
        # 인사·감사 표현이 없는데 잡담으로 보면 근거 없이 답하게 된다 (실측: '타이레놀 하루에 몇 개?'를 잡담으로 봄)
        reason = "인사·감사 표현이 없어 잡담 대신 약 정보를 찾음"
    elif action == ANSWER and not _has_result(done):
        reason = "아직 찾은 자료가 없어 다음 자료를 찾음"
    elif action in TOOLS and (action, _search_key(query)) in previous:
        reason = "같은 검색을 반복해서 규칙으로 진행"
    elif action in _ONCE_TOOLS and any(s.action == action for s in done):
        # 병용·내 약·음식 도구는 검색어가 아니라 질문 전체를 보므로 다시 불러도 결과가 같다
        # (실측: '엘리퀴스랑 같이 먹으면 안되는거있어?'에 검색어만 바꿔 병용 확인을 세 번 부름)
        reason = "같은 확인을 반복해서 규칙으로 진행"

    if reason is None:
        return action, query, _clean_thought(thought, action), False
    return rule_next(done, hints), _rule_query(done, default_query), f"(규칙) {reason}", True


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


def _overview_title(context: str) -> str | None:
    m = _LABEL_HEAD.search(context)
    return f"{m.group(2)} — {m.group(1)}에 적힌 내용을 정리했어요." if m else None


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
    for piece in llm.chat_json_stream(prompts.overview.format(context=context), [turn], _OVERVIEW_SCHEMA, max_tokens=_OVERVIEW_TOKENS):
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


# 검색어와 상관없이 질문 전체로 동작하는 도구 — 한 질문에 한 번만 부른다
_ONCE_TOOLS = frozenset({"check_interactions", "get_my_meds", "find_drugs_by_symptom", "list_my_record_dates"})
SYMPTOM_ACTION = "find_drugs_by_symptom"
# 약 이름으로 찾는 도구
_NAME_TOOLS = frozenset({"search_our_drugs", "lookup_drug_label", "search_encyclopedia"})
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

    stream = llm.chat_stream(system, turns)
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
    by_question = bool(ANIMAL_WORDS.search(messages[-1].content))
    for event in _shock_as_shock(_chat_events(embedder, llm, prompts, ctx_factory, messages, drug_names)):
        if event.type == "delta" and by_question and event.text:
            event = event.model_copy(update={"text": to_vet_voice(event.text)})
        elif event.type == "done" and event.response is not None and not event.response.emergency:
            # 질문에 동물이 없어도('하트가드 뭐야?') 동물용 약 자료로 답했으면 바꾼다 (화면은 최종 답으로 바꿔 보여 준다)
            if by_question or any(src.kind == "animal" for src in event.response.sources):
                response = event.response.model_copy(update={"reply": to_vet_voice(event.response.reply)})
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


def _chat_events(
    embedder: EmbeddingProvider,
    llm: LLMProvider,
    prompts: ChatPrompts,
    ctx_factory: Callable[[str, list[float]], ToolContext],
    messages: list[ChatMessage],
    drug_names: Sequence[str] = (),
) -> Iterator[ChatEvent]:
    question = messages[-1].content

    # 1) 응급 표현은 규칙이 판정한다
    if check_message(question).emergency:
        yield _done(ChatResponse(reply=emergency_reply(question), sources=[], emergency=True))
        return

    # 앞 답변을 요약·쉽게 다시 정리해 달라는 요청이면 도구 없이 앞 답변만 보고 정리한다 (같은 자료를 다시 찾지 않도록)
    previous = rewrite_target(messages)
    if previous is not None:
        step = AgentStep(thought="앞 답변에서 중요한 것만 골라요", tool=REWRITE_TOOL, query="", found=True, by_rule=True)
        yield ChatEvent(type="answering", message="앞 답변에서 중요한 것을 고르는 중")
        # 항목별 정리 답변이면 규칙이 줄마다 한 문장으로 줄인다 (AI를 부르지 않음)
        reply = summarize_overview(previous) if is_overview_reply(previous) else None
        if reply is None:
            fields = llm.chat_json(prompts.summary, [ChatTurn("user", f"[앞 답변]\n{previous}")], _SUMMARY_SCHEMA)
            reply = compose_summary(fields, previous) or summarize(previous)
        yield _done(ChatResponse(reply=reply, sources=[], emergency=False, tools_used=[REWRITE_TOOL], steps=[step]))
        return

    # 증상으로 약 찾기 ('술 마시고 잠 깨는 약 뭐 있어?')는 AI가 도구(find_drugs_by_symptom)로 찾는다. 규칙은 힌트만 준다.
    # 증상이 흐릿하면('아픈데 무슨 약 먹어?') 찾을 낱말이 없어 되묻기만 규칙이 한다
    clarified = len(messages) >= 2 and messages[-2].role == "assistant" and messages[-2].content.startswith(CLARIFY_REPLY[:20])
    symptom = symptom_request(question, clarified)
    if symptom == []:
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
    base_ctx = replace(ctx_factory(search_text, embedder.embed([search_text])[0]), question=search_text, last_question=question)
    turns = [ChatTurn(m.role, m.content) for m in messages]
    hints = keyword_hints(question)
    if symptom:
        # 증상 질문의 술 이야기는 상황이지 술과 같이 먹어도 되는지 묻는 게 아니다 — 음주 주의는 증상 도구가 설명서 원문으로 붙인다
        hints = [SYMPTOM_ACTION, *[h for h in hints if h not in (SYMPTOM_ACTION, FOOD_HINT)]]

    # 여러 약을 물으면 약마다 따로 찾는다 (한 문장으로 찾으면 첫 약만 찾고 나머지는 AI가 지어냄 — 실측).
    # 사진에서 고른 약은 이름이 오고, 글자로 친 질문은 약 이름 같은 낱말이 2개 이상일 때만 AI에게 약 이름을 뽑게 한다
    names = list(dict.fromkeys(n.strip() for n in drug_names if n.strip()))
    # '각각 부작용은 뭐야?'처럼 약 이름이 없는 이어지는 질문은 바로 앞 질문의 약들을 이어받는다
    # (실측: 이어받지 않으면 한 번만 찾아 첫 약만 찾고, 나머지 약의 부작용은 AI가 지어냄)
    name_text = question if own_words or not earlier else earlier[-1]
    name_words = own_words or [w for w in keywords(name_text, limit=5) if w not in _NOT_DRUG_WORDS and not _REWRITE_REQUEST.search(w)]
    if len(names) < 2 and _may_ask_several(name_words, hints):
        yield ChatEvent(type="status", message="질문에서 약 이름을 찾는 중")
        names = extract_drug_names(llm, prompts, name_text)
    if len(names) >= 2:
        yield from _multi_drug_events(embedder, llm, prompts, base_ctx, turns, question, names)
        return

    # 3) 생각 → 도구 → 결과 보기를 반복한다
    done: list[_Step] = []
    # 관련 없는 질문인지: 규칙 낱말 확인을 먼저 하고, 맞을 때만 우리 약 DB를 본다 (AI가 잡담을 골랐을 때만 부름)
    def off_topic() -> bool:
        return off_topic_question(question, first=not earlier) and not has_our_drug(base_ctx)

    for _ in range(MAX_STEPS):
        yield ChatEvent(type="thinking", message="다음에 할 일을 생각하는 중")
        action, query, thought, by_rule = yield from decide(llm, prompts, turns, done, hints, search_text, off_topic)
        if action == ANSWER:
            break
        if action == OFF_TOPIC:
            step = AgentStep(thought=thought, tool="관련 없는 질문", query="", found=False, by_rule=True)
            yield _done(ChatResponse(reply=OFF_TOPIC_REPLY, sources=[], emergency=False, steps=[step]))
            return
        if action == NO_TOOL:
            yield ChatEvent(type="answering", message="답변을 쓰는 중")
            raw, blocked = yield from _stream_reply(llm, prompts.small_talk, turns, "")
            reply = soften_endings(flatten_markdown(raw))
            # 잡담 답변에는 숫자를 허용하지 않는다 (지어낸 용량 방지)
            if blocked or ungrounded_numbers(reply, ""):
                reply = UNGROUNDED_REPLY
            reply = paragraphize(reply)
            yield _done(ChatResponse(reply=reply, sources=[], emergency=False))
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

    steps = [
        AgentStep(thought=s.thought, tool=TOOLS[s.action].label, query=s.query, found=bool(s.result.observation), by_rule=s.by_rule)
        for s in done
    ]
    tools_used = [TOOLS[s.action].label for s in done]

    # 약 이름 없이 몸 상태·증상을 물었는데 자료가 없으면 MedGemma가 자기 의학 지식으로 일반 건강 정보를 답한다
    # (표시를 붙여 근거 기반 답과 구분. 약 이름·숫자·단정 문장은 규칙이 뺀다)
    if not _has_result(done) and general_health_question(question):
        reply = _general_health_reply(llm, prompts, turns)
        if reply:
            yield ChatEvent(type="answering", message="일반 건강 정보로 답변을 쓰는 중")
            yield from _deltas(reply)
            yield _done(ChatResponse(reply=reply, sources=[], emergency=False, tools_used=tools_used, steps=steps))
            return

    # 도구 결과가 하나도 없으면 AI를 부르지 않는다. 약 이름이 오타일 수 있으니 비슷한 이름을 찾아 제안한다
    if not _has_result(done):
        yield ChatEvent(type="status", message="비슷한 약 이름을 찾는 중")
        suggestions = [NameSuggestion(original=x.original, name=x.name) for x in base_ctx.web.suggest(search_text)]
        reply = SUGGEST_REPLY if suggestions else NO_SOURCE_REPLY
        yield _done(
            ChatResponse(reply=reply, sources=[], emergency=False, tools_used=tools_used, steps=steps, suggestions=suggestions)
        )
        return

    # 4) 모은 도구 결과로 답변
    context = _answer_context(done)
    used = [s for s in done if s.result.observation]
    # 물은 항목(부작용 등)이 찾은 자료에 아예 없으면 AI를 부르지 않는다 (지어내지 않도록)
    lacking = missing_topics(question, context)
    if lacking:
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
    from_web = any(s.result.from_web for s in done)
    # 문장이 완성될 때마다 검사해서 화면에 바로 보낸다
    # 전문의약품이면 '복용을 중단하세요'를 처방 의사에게 연락하라는 말로 바꾼다
    prescription = any(s.result.prescription for s in done)
    reply = None
    # 약을 통째로 물으면 '효능: …'처럼 항목별로 정리한다 (백과사전 자료만 있으면 확인된 정보가 아니라서 글로 답한다)
    symptom_steps = [s for s in done if s.result.drug_names is not None and s.result.observation]
    if is_overview(question) and not from_web and not symptom_steps:
        yield ChatEvent(type="answering", message="설명서 내용을 항목별로 정리하는 중")
        reply = yield from _overview_reply(llm, prompts, context, prescription, _overview_title(context))
        if reply:
            yield from _deltas(reply)
    if reply is None:
        # 질문한 음식(우유 등)이 자료에 없으면 AI에게 먼저 알려 '없어요 → 대신 설명서의 술 주의' 순서로 쓰게 한다
        foods = missing_foods(question, context)
        system = prompts.answer(
            context,
            _answer_length(prompts, question),
            from_web,
            symptom=bool(symptom_steps),
            missing_foods=foods,
            label_alcohol=label_mentions_alcohol(context),
        )
        raw, blocked = yield from _stream_reply(llm, system, turns, context, prescription)
        reply = _guard_reply(raw, blocked, context, WEB_NUMBER_REPLY if from_web else UNGROUNDED_REPLY, prescription)
        # 안전망: AI가 지시를 어기고 음식(콜라 등)을 술 주의로 바꿔 말했거나 '없다'는 말을 빠뜨렸으면 규칙이 고친다
        reply = drop_missing_food_claims(reply, question, context)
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


# ---------- 글자로 친 여러 약 질문에서 약 이름 뽑기 ----------

_EXTRACT_SCHEMA = {
    "type": "object",
    "properties": {"drugs": {"type": "array", "items": {"type": "string", "maxLength": 40}, "maxItems": 6}},
    "required": ["drugs"],
}
# 병용·음식·내 약·날짜별 기록 질문은 여러 약이 나와도 그 도구가 맡는다 ('타이레놀이랑 와파린 같이 먹어도 돼?' → 병용 확인)
_SEVERAL_SKIP_HINTS = {"check_interactions", "get_my_meds", "find_drugs_by_symptom", "list_my_record_dates"}
_JOINER_END = re.compile(r"(이랑|랑|하고|이나)$")


def _may_ask_several(own_words: list[str], hints: list[str]) -> bool:
    """여러 약을 물었을 수 있는 질문인지 (AI에게 약 이름을 뽑게 할지). 약 이름 같은 낱말이 하나면 묻지 않는다."""
    return len(own_words) >= 2 and not (_SEVERAL_SKIP_HINTS & set(hints))


def extract_drug_names(llm: LLMProvider, prompts: ChatPrompts, question: str) -> list[str]:
    """AI가 질문에서 뽑은 약 이름 중 질문에 실제로 적힌 것만 (AI가 지어낸 이름은 버린다)."""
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
# 약마다 답할 때 붙은 상담 안내는 빼고 맨 끝에 한 번만 붙인다
_CONSULT_ONLY = re.compile(r"^(?:자세한\s*(?:건|것은|내용은)\s*)?(?:의사|약사)[^.]*(?:상담|상의|안내)[^.]*(?:하세요|따르세요)\.?$")


def _without_consult(part: str) -> str:
    paragraphs = [p for p in part.split("\n\n") if p.strip() and p.strip() != CLINICIAN_NOTE]
    out = []
    for p in paragraphs:
        sentences = [x for x in re.split(r"(?<=[.!?])\s+", p.strip()) if not _CONSULT_ONLY.match(x)]
        if sentences:
            out.append(" ".join(sentences))
    return "\n\n".join(out)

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
        if is_overview(question) and not from_web:
            part = yield from _overview_reply(
                llm, prompts, context, prescription, title=f"[{name}]", consult=False, prefix=f"'{name}' "
            )
            if part:
                yield from _deltas(part)
                parts.append(part)
                continue
        system = prompts.answer(context, _answer_length(prompts, question, one_of_many=True), from_web)
        system += prompts.multi_one.format(name=name)
        turn = ChatTurn("user", f"{question}\n(이 중 '{name}'에 대해서만 답해 줘)")
        raw, blocked = yield from _stream_reply(llm, system, [*turns[:-1], turn], context, prescription, (name,))
        part = _guard_reply(raw, blocked, context, WEB_NUMBER_REPLY if from_web else UNGROUNDED_REPLY, prescription, (name,))
        parts.append(_without_consult(part))
    # 상담 권유는 맨 끝에 한 번만
    yield ChatEvent(type="delta", text="\n\n" + MULTI_CONSULT)
    reply = "\n\n".join([*parts, MULTI_CONSULT])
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

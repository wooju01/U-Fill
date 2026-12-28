"""F07 AI 채팅 — 생각하고 도구를 부르는 에이전트 (ReAct). 차례대로 처리한다 (라우터가 모델을 교체하며 응답).

1) (응급 감지는 2026-12-16에 뺌)
2) 질문을 임베딩(bge-m3) — 반복 전에 한 번만 해서 모델 교체를 질문당 한 번으로 줄인다
3) 반복 (최대 MAX_STEPS번): AI(MedGemma)가 JSON 스키마로 {생각, 행동, 검색어}를 낸다
   - 행동 = 도구 하나 / answer(모은 결과로 답하기) / none(잡담, 첫 단계만)
   - 키워드 규칙은 결정하지 않고 '힌트'로만 프롬프트에 넣는다
   - 계획 JSON이 깨지면 자세한 형식 지시와 함께 한 번만 고쳐 묻는다
   - 규칙이 대신 정하는 경우: AI 형식이 틀림(고쳐 물어도 틀리면), 결과 하나 없이 answer, 같은 도구·검색어 반복
     (약 정보는 우리 데이터 → 식약처 약 설명서 → 백과사전 순서로 이어 가고, 끝까지 비었으면 힌트의 특별 도구를 태운다)
   - 이름 찾기가 다 비었으면 오타 교정으로 한 번만 다시 찾는다
4) 모은 도구 결과만 근거로 AI가 친근한 말투로 답한다. 결과가 하나도 없으면 AI를 부르지 않는다
5) 숫자 검사 (규칙): 도구 결과에 없는 숫자가 답변에 있으면 막는다 — 지어낸 용량·횟수 방지

모듈: plan · reply · overview · multi · flow. 바깥 코드는 지금처럼 `from app.services.chat import …`로 쓴다 (모든 이름을 여기서 다시 내보냄).
테스트에서 함수를 바꿔 끼울 때는 그 함수가 있는 모듈을 바꿔야 한다."""

from app.services.chat.plan import (  # noqa: F401
    OFF_TOPIC,
    MAX_STEPS,
    _QUERY_LIMIT,
    _PLAN_SCHEMA,
    _OVERVIEW_WORDS,
    is_overview,
    _answer_length,
    _TOOL_LINES,
    _SUMMARY_SCHEMA,
    _REWRITE_REQUEST,
    _VERB_PIECE,
    REWRITE_TOOL,
    _REWRITE_FILLER,
    rewrite_target,
    _NOT_DRUG_WORDS,
    _SEARCH_TURNS,
    FOOD_HINT,
    _KEYWORD_HINTS,
    keyword_hints,
    record_follow_up_hints,
    _Step,
    _search_key,
    _invented_query,
    _has_result,
    rule_next,
    _THOUGHT_CONCLUSION,
    _THOUGHT_LIMIT,
    _THOUGHT_INTENT,
    _clean_thought,
    _rule_query,
    _hint_text,
    _done_text,
    _PARTIAL_THOUGHT,
    _partial_thought,
    _visible_thought,
    _plan_json,
    _T,
    _staged,
    _repair_suffix,
    decide,
    _ONCE_TOOLS,
    SYMPTOM_ACTION,
    _NAME_TOOLS,
    _SPECIAL_TOOLS,
)
from app.services.chat.reply import (  # noqa: F401
    _deltas,
    _answer_context,
    _SENTENCE_END,
    _BARE_MARK,
    _REPEAT_STOP,
    _FINISHED,
    _LIST_ITEM,
    _BARE_NO_WARNING,
    _filler,
    _unfinished,
    tidy_reply,
    permit_notice,
    with_notice,
    unsure_suggestions,
    _stream_reply,
    _guard_reply,
    _done,
)
from app.services.chat.overview import (  # noqa: F401
    _OVERVIEW_SCHEMA,
    _OVERVIEW_TOKENS,
    _LABEL_HEAD,
    _overview_title,
    _OVERVIEW_LABELS,
    _JSON_KEY,
    _overview_reply,
    _general_health_reply,
)
from app.services.chat.multi import (  # noqa: F401
    _EXTRACT_SCHEMA,
    _SEVERAL_SKIP_HINTS,
    _JOINER_END,
    _may_ask_several,
    extract_drug_names,
    MULTI_CONSULT,
    _CONSULT_ONLY,
    _without_consult,
    _PART_NOTES,
    _without_part_notes,
    _DRUG_MAX_STEPS,
    _search_one_drug,
    _multi_drug_events,
)
from app.services.chat.flow import (  # noqa: F401
    chat_events,
    _shock_as_shock,
    _chat_events,
    chat,
)
from app.services.chat.correct import (  # noqa: F401
    correction_due,
    correction_candidates,
    correction_attempts,
    corrected_name,
    correction_note,
)

//! F07 AI 채팅 에이전트가 쓰는 도구.
//!
//! 도구는 기존 기능(검색·식약처 약 설명서·백과사전·내 약·DUR 규칙)을 그대로 불러
//! 결과를 AI가 읽을 글(observation)로 바꾼다. 어떤 도구를 어떤 순서로 부를지는
//! 에이전트(`services/chat/`)가 정한다. 판정(병용금기·효능군 중복)은 `rules/`가 하고,
//! AI는 그 결과를 설명만 한다.
//! Python `services/chat_tools/__init__.py`의 대응이다. 바깥 코드는
//! `crate::services::chat_tools::…`로 쓴다 (모든 이름을 여기서 다시 내보냄).
//!
//! 모듈: base · labels · our_drugs · records · interactions · symptom · registry.

pub mod base;
pub mod interactions;
pub mod labels;
pub mod our_drugs;
pub mod records;
pub mod registry;
pub mod symptom;

/// 약 이름이 아닌 음식 낱말. `plan`·`labels`가 질문에서 약 이름을 가릴 때 쓴다.
pub use crate::rules::chat_guard::food::FOOD_WORDS;
pub use base::{
    _ANIMAL_WORDS, _NAME_POOL, PlanLlm, QuestionPlan, SaveIngredients, SectionEmbedder,
    SectionReranker, ToolContext, ToolResult, loose_rules, set_loose_rules,
};
pub use interactions::{
    _MY_MEDS_WORDS, _TABOO_LIST_MAX, _TABOO_REASON_MAX, _my_drugs, _named, _real_taboos, _squash,
    _taboo_hits, _taboo_list, _taboo_matches, check_interactions,
};
pub use labels::{
    _COMPACT_TOPICS, _DEFAULT_TOPICS, _ENGLISH_NOTE, _ITEM_BREAK, _NO_SECTION_LINE, _OVERVIEW_ITEM,
    _OVERVIEW_LIMITS, _SECTION_LIMIT, _TOPIC_EVIDENCE, _TOPICS, _label_result, _section_lines,
    _topics, CARD_CUT_NOTE, CARD_WHOLE, asked_topics, card_section, caution_fields, compact_items,
    lookup_drug_label, missing_topics, search_encyclopedia, shorten, whole_drug_question,
};
pub use our_drugs::{
    _ASKED_FORM, _BASIC_REST, _drug_section, _find_drugs, _mentions, _our_drug_result, _rank,
    PREVIOUS_MAX_DRUGS, asked_form, has_our_drug, previous_drugs_result, search_our_drugs,
};
pub use records::{
    _DAY_RE, _RECORD_DATES_LIMIT, _RECORD_DATES_QUERY_LIMIT, _marked, _med_record_line,
    _narcotic_summary, _parse_dates, _parse_day, _remember_my_drugs, _visit_record_line,
    get_my_meds, get_my_records, get_my_records_by_dates, list_my_record_dates,
};
pub use registry::{ANSWER, DB_TOOLS, NO_TOOL, SEARCH_CHAIN, TOOLS, Tool, run_tool};
pub use symptom::{EMERGENCY_NOTE, emergency_result, find_drugs_by_symptom, question_kind};

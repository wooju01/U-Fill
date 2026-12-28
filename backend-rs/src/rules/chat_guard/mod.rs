//! 채팅 안전 규칙 (F07).
//!
//! `backend/app/rules/chat_guard/__init__.py`에 맞춘 묶음이다.
//! 지금은 text·safety·tone·lists 4개만 옮겼다.
//! grounding·patient·overview·overview_cells·interactions·food·audience 7개는
//! 다른 작업자가 만든다: 아래 모듈 선언만 두고 re-export 자리는 비워 둔다.
//!
//! 옮김말: 파이썬 `_SENTENCE_GAP.split(...)` 자리는 `text::_sentence_parts` 함수로
//! 옮겼다 (`regex`가 후방탐색을 못 써서 패턴 상수로 못 둔다).

pub mod audience;
pub mod food;
pub mod grounding;
pub mod interactions;
pub mod lists;
pub mod overview;
pub mod overview_cells;
pub mod patient;
pub mod safety;
pub mod text;
pub mod tone;

pub use lists::{
    _AFTER_DEUNG, _CLAUSE_DONE, _NO_SPACE, _PAREN_TEXT, _PERSON_END, _clean_items, _sentences,
    _shorten_list, _split_outside_parens, ANSWER_LIST_ITEMS, SUMMARY_AVOID, SUMMARY_CONSULT,
    SUMMARY_LIST_ITEMS, SUMMARY_SIDE_EFFECTS, SUMMARY_TOPICS, SummaryFields, compose_summary,
    shorten_answer_list, shorten_answer_lists, summarize,
};
pub use safety::{
    _COPIED_RESULT, _DOSE_ADVICE_WORDS, _DOSE_AMOUNT, _INSTRUCTION_ECHO, _LEADING_JOIN,
    _MIND_EMERGENCY, _NO_SIDE_EFFECTS, _NUMBER, _OVERCONFIDENT, _PASTED_SOURCE, _TOOL_TAG,
    _TOPIC_SECTIONS, _drop_sentences, _number_value, BODY_EMERGENCY_REPLY, DOSE_NOTE,
    EMERGENCY_PATTERNS, EMERGENCY_REPLY, GENERAL_HEALTH_NOTE, GuardResult, NO_SIDE_EFFECT_NOTE,
    NO_SOURCE_REPLY, SAFETY_NOTE, SUGGEST_REPLY, UNGROUNDED_REPLY, WEB_NUMBER_REPLY, check_message,
    claims_no_side_effects, cut_fabricated_turns, drop_contradicting_no_info, drop_dose_advice,
    drop_leading_join, drop_number_sentences, drop_overconfident, emergency_pre_check,
    emergency_reply, has_overconfident_claim, is_dose_advice, is_fabricated_turn,
    is_instruction_echo, is_thought_leak, no_info_note, strip_tool_echo, ungrounded_numbers,
};
pub use text::{
    _NAME_SIMILAR, _NAME_WORD, _has_batchim, _plain_name, compact_code_lists, drug_link,
    mentions_name, strip_drug_links,
};
pub use tone::{
    _BANMAL_EO, _BANMAL_IYA, _BANMAL_YA, _BOLD, _END, _ENDINGS, _IPNIDA, _LIST_MARK, _NOT_YA,
    _PLAIN_DA, _PLAIN_DA_TO, _PLAIN_MORE, _SENT_END, _SENTENCE_END, _STRAY_STAR, _TOPICS,
    _soften_banmal, PARAGRAPH_GAP, PARAGRAPH_MAX_SENTENCES, ParagraphBreaker, flatten_markdown,
    paragraphize, sentence_topic, soften_endings,
};

// re-export 자리: grounding·patient·overview·overview_cells·interactions·food·audience
// (파일이 생기면 각 모듈의 `__init__.py` 목록대로 여기에 더한다).

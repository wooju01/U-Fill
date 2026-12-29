//! F07 AI 채팅 — 생각하고 도구를 부르는 에이전트 (ReAct).
//!
//! Python `backend/app/services/chat/`의 Rust 대응이다. 모듈 구성은 파이썬과 같다:
//! `plan`(다음 행동 고르기) → `correct`(오타 교정 재호출) → `reply`(답 받기·다듬기)
//! → `overview`(항목별 정리·일반 건강 정보) → `multi`(여러 약 질문) → `flow`(전체 흐름).
//! 바깥 코드는 `crate::services::chat::...`로 쓴다.
//!
//! Python 제너레이터(`yield ChatEvent` + `return` 값)는 Rust에서
//! `Vec<ChatEvent>` 수집 + 결과 반환으로 바꿨다 (스트리밍 순서는 유지:
//! 마지막 원소는 항상 `done` 이벤트다).
//! LLM 호출은 `ChatLlm`·`ChatEmbedder` 특성으로 받는다. 실제 `Llm`·`Embedding`은
//! 비동기이고 항목별 정리 JSON 스트리밍 자리가 없어, 실물 연결은 이 특성을
//! 구현한 어댑터로 잇는다 (라우터 배선 보고 참고).

pub mod correct;
pub mod flow;
pub mod multi;
pub mod overview;
pub mod plan;
pub mod reply;
pub mod symptom_answer;

pub use crate::services::chat_tools::{ANSWER, FOOD_WORDS, NO_TOOL, SEARCH_CHAIN, TOOLS};
pub use correct::{
    LOOSE_CANDIDATES, candidates_fact, corrected_name, correction_attempts, correction_candidates,
    correction_due, correction_fact, correction_note, loose_correction_fact,
};
pub use flow::{AI_KNOWLEDGE_NOTE, RECORD_LIST_INTRO, chat, chat_events};
pub use multi::{
    _PART_NOTES, _without_consult, _without_part_notes, MULTI_CONSULT, extract_drug_names,
};
pub use overview::{
    _OVERVIEW_SCHEMA, _OVERVIEW_TOKENS, _finished_fields, _general_health_reply, _overview_reply,
    OVERVIEW_MAX, PARTIAL_OVERVIEW_NOTE,
};
pub use plan::{
    _NOT_DRUG_WORDS, _ONCE_TOOLS, _QUERY_LIMIT, _SEARCH_TURNS, _Step, _THOUGHT_CONCLUSION,
    _THOUGHT_INTENT, _THOUGHT_LIMIT, _clean_thought, _done_text, _hint_text, _invented_query,
    _partial_thought, _plan_json, _rule_query, _search_key, _visible_thought, ENCYCLOPEDIA,
    FOOD_HINT, MAX_STEPS, MAX_STEPS_LOOSE, OFF_TOPIC, RECORDS_BY_DATE, REWRITE_ACTION,
    REWRITE_TOOL, SYMPTOM_ACTION, decide, is_overview, keyword_hints, record_follow_up_hints,
    rewrite_target, rule_next,
};
pub use reply::{
    _deltas, _done, _find_sentence_end, _guard_reply, _split_sentences, _stream_reply, _unfinished,
    permit_notice, tidy_reply, unsure_suggestions, with_notice,
};
pub use symptom_answer::{
    CAUTION_TITLE, NUMBER_DROPPED_NOTE, SYMPTOM_ANSWER_THINK, SYMPTOM_ANSWER_TOKENS,
    symptom_card_reply,
};

use serde_json::Value;

use crate::{errors::AppError, providers::llm::ChatTurn};

/// 에이전트가 쓰는 LLM 자리. Python `LLMProvider` 중 에이전트가 부르는 부분만.
///
/// 실물(`LlamaCppLlm`)은 비동기라 직접 두지 않고, 라우터 쪽 어댑터가 이 특성을
/// 구현해 잇는다. 테스트는 대본대로 답하는 가짜를 둔다.
pub trait ChatLlm: Send + Sync {
    /// 계획 JSON을 만들어지는 대로 조각으로 받는다.
    fn chat_json_stream(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
    ) -> impl std::future::Future<Output = Result<Vec<String>, AppError>> + Send;

    /// 답을 만들어지는 대로 받는다. `think`이면 앞의 생각 조각을
    /// `("reasoning", 글)`로, 답 조각을 `("answer", 글)`로 나눠 돌려준다.
    fn chat_stream_parts(
        &self,
        system: &str,
        turns: &[ChatTurn],
        think: bool,
    ) -> impl std::future::Future<Output = Result<Vec<(String, String)>, AppError>> + Send;

    /// 한 번 묻고 답을 받는다.
    fn chat(
        &self,
        system: &str,
        turns: &[ChatTurn],
    ) -> impl std::future::Future<Output = Result<String, AppError>> + Send;

    /// JSON 스키마에 맞는 답을 받는다. 형식이 틀리면 `None`.
    fn chat_json(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
    ) -> impl std::future::Future<Output = Result<Option<Value>, AppError>> + Send;

    /// 항목별 정리 칸 JSON을 생각 조각과 함께 받는다.
    fn chat_json_stream_parts(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
        max_tokens: u32,
    ) -> impl std::future::Future<Output = Result<Vec<(String, String)>, AppError>> + Send;

    /// 생각해 보고 JSON 스키마에 맞는 답을 받는다 (질문 정리·증상 답 약마다 쓰기).
    /// 생각 예산·최대 토큰은 실물이 알아서 쓴다. 기본 구현은 생각 없이
    /// `chat_json`으로 받는다 (파이썬 `chat_json_think`의 think_budget=0과 같다).
    fn chat_json_think(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
    ) -> impl std::future::Future<Output = Result<Option<Value>, AppError>> + Send {
        self.chat_json(system, turns, schema)
    }
}

/// 에이전트가 쓰는 임베딩 자리. 질문·약 이름 벡터를 미리 한 번만 만든다.
pub trait ChatEmbedder: Send + Sync {
    /// 글들을 벡터로 바꾼다. Python `embedder.embed`와 같다.
    fn embed(
        &self,
        texts: &[String],
    ) -> impl std::future::Future<Output = Result<Vec<Vec<f64>>, AppError>> + Send;
}

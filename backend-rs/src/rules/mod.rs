//! 순수 규칙 모음 (FastAPI·DB에 의존하지 않는다).
//!
//! `chat_guard`는 다른 작업자가 만든다.

pub mod animal_classes;
pub mod animal_query;
pub mod chat_guard;
pub mod drug_classes;
pub mod intake_limits;
pub mod interaction_rules;
pub mod pharmacy_hours;
pub mod pill_match;
pub mod place_request;
pub mod search_phrases;
pub mod symptoms;

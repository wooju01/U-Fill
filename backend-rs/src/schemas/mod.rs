//! Pydantic 스키마 19종의 Rust(serde) 대응. Python `backend/app/schemas/`와 1:1이다.
//!
//! JSON 필드 이름은 Python과 바이트 동일하게 스네이크 그대로 둔다.
//! serde `derive`만으로 안 되는 검증(길이·범위·선택지·날짜 형식)은
//! 각 구조체의 `validate()` 손 검사에 빠짐없이 옮겼다.

pub mod auth;
pub mod care_visits;
pub mod chat;
pub mod chat_history;
pub mod common;
pub mod consents;
pub mod date_memos;
pub mod drugs;
pub mod foods;
pub mod health;
pub mod interactions;
pub mod medication_cautions;
pub mod medications;
pub mod ocr;
pub mod pharmacies;
pub mod pill;
pub mod schedule;
pub mod search;
pub mod summary;

//! 저장소 계층. DB 읽기·쓰기는 여기서만 한다.
//! Python `repositories/`의 Rust 대응이다.
//!
//! `services/`는 저장소의 인터페이스(trait)만 알고, 실제 구현(메모리/SQL)은
//! 조합하는 쪽에서 고른다.
//! `users`·`sessions`·`consents`·`date_memos`·`medications`·`care_visits`는
//! 다른 작업자가 만든다 (선언만 하고 내용은 건드리지 않는다).

pub mod analysis_photos;
pub mod care_visits;
pub mod chat_history;
pub mod consents;
pub mod date_memos;
pub mod drug_safety;
pub mod drugs;
pub mod medications;
pub mod ocr_jobs;
pub mod pill_identities;
pub mod sessions;
pub mod users;

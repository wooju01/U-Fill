//! 외부 연동 제공자. Python `providers/`의 대응이다.
//!
//! 5-1에서 세 작업자가 나눠 채운다: llama 계열, 공공 API, 웹 검색.
//! 각자 `pub mod ...;`를 아래에 추가한다.

/// 웹 보충 검색 제공자 (네이버·위키백과·예시 대체 + `make_*` 선택).
pub mod web_search;

pub mod drug_label;
pub mod drug_safety;
pub mod pharmacy;
pub mod public_data;

pub mod embedding;
pub mod http;
pub mod llm;
pub mod ocr;
pub mod rerank;
pub mod vision;

//! F06 통합 검색 모델. Python `schemas/search.py`의 Rust 대응이다.

use serde::{Deserialize, Serialize};

use super::common::default_disclaimer;
use super::drugs::{DRUG_KINDS, SECTION_TYPES};

/// 검색이 맞은 방식: `name`은 제품명이 검색어와 일치(오타 허용),
/// `semantic`은 임베딩 의미 검색, `word`는 효능 글에 그 말이 그대로 적혀 있음이다.
pub const SEARCH_MATCHES: [&str; 3] = ["name", "semantic", "word"];

/// 검색 결과 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub drug_id: i64,
    pub kind: String,
    pub product_name: String,
    pub section_type: String,
    pub snippet: String,
    pub score: f64,
    pub source: String,
    #[serde(default = "default_match", rename = "match")]
    pub match_: String,
    /// 동물용 약: 2023 허가 목록에 있음 / 없음.
    #[serde(default)]
    pub permit_status: Option<String>,
}

fn default_match() -> String {
    "semantic".to_string()
}

impl SearchHit {
    /// 약 종류·구역·맞은 방식 선택지를 검사한다.
    /// `match`는 Rust 예약어라 필드 이름만 `match_`로 두고 JSON 이름은 그대로 둔다.
    pub fn validate(&self) -> Result<(), String> {
        if !DRUG_KINDS.contains(&self.kind.as_str()) {
            return Err("kind는 human·animal·supplement·plant 중 하나여야 합니다.".to_string());
        }
        if !SECTION_TYPES.contains(&self.section_type.as_str()) {
            return Err("section_type이 올바르지 않습니다.".to_string());
        }
        if !SEARCH_MATCHES.contains(&self.match_.as_str()) {
            return Err("match는 name·semantic·word 중 하나여야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 통합 검색 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub query: String,
    /// AI가 검색 결과를 바탕으로 만든 설명 문장.
    pub answer: String,
    pub hits: Vec<SearchHit>,
}

impl SearchResponse {
    /// 들어 있는 검색 결과들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for hit in &self.hits {
            hit.validate()?;
        }
        Ok(())
    }
}

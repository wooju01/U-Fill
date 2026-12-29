//! F08 병용금기 / F09 효능군 중복 / 같은 성분 중복 모델 (같은 응답).
//! Python `schemas/interactions.py`의 Rust 대응이다.

use serde::{Deserialize, Serialize};

use super::common::default_disclaimer;

/// 병용금기 조회 요청.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InteractionRequest {
    pub drug_ids: Vec<i64>,
    /// `false`면 AI 설명 문장 없이 판정 결과만 바로 준다 (약 검색 화면의 조합확인 목록).
    #[serde(default = "default_true")]
    pub explain: bool,
}

fn default_true() -> bool {
    true
}

impl InteractionRequest {
    /// 약 번호 2–20개를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if self.drug_ids.len() < 2 || self.drug_ids.len() > 20 {
            return Err("drug_ids는 2개 이상 20개 이하이어야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 병용금기 경고 1건 (F08).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContraindicationWarning {
    pub drug_a: String,
    pub drug_b: String,
    pub ingredient_a: String,
    pub ingredient_b: String,
    pub description: String,
    pub source: String,
}

impl ContraindicationWarning {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 효능군 중복 경고 1건 (F09).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateWarning {
    pub efficacy_group: String,
    pub drugs: Vec<String>,
    pub description: String,
    pub source: String,
}

impl DuplicateWarning {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 같은 성분 중복 경고 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SameIngredientWarning {
    /// 비교용 기본 이름 ('리바록사반(미분화)' → '리바록사반').
    pub ingredient: String,
    pub drugs: Vec<String>,
    pub description: String,
    pub source: String,
}

impl SameIngredientWarning {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 병용금기·효능군 중복·같은 성분 판정 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InteractionResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    /// 병용금기 (F08).
    pub contraindications: Vec<ContraindicationWarning>,
    /// 효능군 중복 (F09).
    pub duplicates: Vec<DuplicateWarning>,
    /// 같은 성분이 든 약 (자렐토정10 + 자렐토정15, 게보린 + 타이레놀 등).
    /// DUR 결과와 상관없이 성분으로 판정한다.
    #[serde(default)]
    pub same_ingredients: Vec<SameIngredientWarning>,
    /// 식약처 DUR로 확인하지 못한 약 (품목기준코드 없음·동물용 약·조회 실패 등).
    /// 경고가 없어도 이 약들은 확인 전이다.
    #[serde(default)]
    pub unchecked: Vec<String>,
    pub explanation: String,
}

impl InteractionResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

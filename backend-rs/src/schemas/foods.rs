//! F10 약·음식 주의 정보 모델. Python `schemas/foods.py`의 Rust 대응이다.

use serde::{Deserialize, Serialize};

use super::common::default_disclaimer;

/// 약·음식 주의 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FoodCaution {
    pub food: String,
    pub caution: String,
    pub source: String,
}

impl FoodCaution {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다 (길이·선택지 규칙 없음).
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 약·음식 주의 목록 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FoodsResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub drug_id: i64,
    pub items: Vec<FoodCaution>,
}

impl FoodsResponse {
    /// 들어 있는 주의들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

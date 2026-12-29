//! 상태 확인 응답. Python `schemas/health.py`의 Rust 대응이다.

use serde::{Deserialize, Serialize};

use super::common::default_disclaimer;

/// DB 상태 (`up`·`down`).
pub const DB_STATUSES: [&str; 2] = ["up", "down"];

/// 상태 확인 응답. `api`는 항상 `up`이다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    #[serde(default = "default_api")]
    pub api: String,
    pub db: String,
    /// 지금 mock(예시 데이터)으로 도는 부분 (llm·embedding·drug_db·web·ocr·pharmacy·vision). 비면 모두 실제다.
    #[serde(default)]
    pub mock_parts: Vec<String>,
}

fn default_api() -> String {
    "up".to_string()
}

impl HealthResponse {
    /// `api`는 `up`, `db`는 `up`·`down`이어야 한다.
    pub fn validate(&self) -> Result<(), String> {
        if self.api != "up" {
            return Err("api는 up이어야 합니다.".to_string());
        }
        if !DB_STATUSES.contains(&self.db.as_str()) {
            return Err("db는 up·down 중 하나여야 합니다.".to_string());
        }
        Ok(())
    }
}

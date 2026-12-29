//! F12 복용 상태 요약 모델. Python `schemas/summary.py`의 Rust 대응이다.

use serde::{Deserialize, Serialize};

use super::common::default_disclaimer;

/// 복용 상태 요약 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub user_id: String,
    pub med_count: i64,
    pub lines: Vec<String>,
}

impl SummaryResponse {
    /// 요약문 1–3줄을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if self.lines.is_empty() || self.lines.len() > 3 {
            return Err("lines는 1개 이상 3개 이하이어야 합니다.".to_string());
        }
        Ok(())
    }
}

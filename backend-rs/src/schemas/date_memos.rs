//! 일자별 메모 API 형태. Python `schemas/date_memos.py`의 Rust 대응이다.
//!
//! 날짜 카드 맨 위에 붙는 메모 1건이 한 행이다.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::common::{check_len, default_disclaimer, optional_naive_datetime};

/// 날짜 메모 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DateMemo {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub memo_date: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, with = "optional_naive_datetime")]
    pub created_at: Option<DateTime<Utc>>,
}

impl DateMemo {
    /// 날짜 8자·본문 500자 상한을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("memo_date", &self.memo_date, None, Some(8))?;
        check_len("text", &self.text, None, Some(500))?;
        Ok(())
    }
}

/// 날짜 메모 목록 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DateMemoListResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub user_id: String,
    pub items: Vec<DateMemo>,
}

impl DateMemoListResponse {
    /// 들어 있는 메모들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// 날짜 메모 올리기·고치기 요청.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DateMemoUpsertRequest {
    #[serde(default)]
    pub text: String,
}

impl DateMemoUpsertRequest {
    /// 본문 500자 상한을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("text", &self.text, None, Some(500))?;
        Ok(())
    }
}

/// 날짜 메모 저장 응답. 빈 글로 지우면 `item`이 없음(`None`)이다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DateMemoResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    #[serde(default)]
    pub item: Option<DateMemo>,
}

impl DateMemoResponse {
    /// 들어 있는 메모를 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(item) = &self.item {
            item.validate()?;
        }
        Ok(())
    }
}

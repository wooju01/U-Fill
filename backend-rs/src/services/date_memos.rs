//! 일자별 메모. Python `services/date_memos.py`의 대응이다.
//!
//! 날짜 카드 맨 위에 붙는다. 빈 글로 저장하면 지운다.
//! 저장소는 합치기 열거형(`DateMemos`)만 받아 DB 종류를 모른다.

use chrono::Utc;

use crate::{
    errors::AppError,
    schemas::date_memos::{DateMemo, DateMemoListResponse, DateMemoResponse},
    services::repos::DateMemos,
};

/// YYYYMMDD 8자리만 받는다.
fn clean_date(memo_date: &str) -> Result<String, AppError> {
    let digits: String = memo_date.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 8 {
        return Err(AppError::invalid_request(
            "날짜는 YYYYMMDD 8자리여야 합니다.",
        ));
    }
    let (y, m, d) = (
        digits[0..4].parse::<i32>().unwrap_or(0),
        digits[4..6].parse::<u32>().unwrap_or(0),
        digits[6..8].parse::<u32>().unwrap_or(0),
    );
    if chrono::NaiveDate::from_ymd_opt(y, m, d).is_none() {
        return Err(AppError::invalid_request("없는 날짜입니다."));
    }
    Ok(digits)
}

/// 저장된 일자별 메모를 그대로 돌려준다.
pub async fn list_date_memos(
    repo: &DateMemos,
    user_id: &str,
) -> Result<DateMemoListResponse, AppError> {
    Ok(DateMemoListResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        user_id: user_id.to_string(),
        items: repo.list(user_id).await?,
    })
}

/// 일자별 메모를 쓴다. 빈 글이면 지운다.
pub async fn upsert_date_memo(
    repo: &DateMemos,
    user_id: &str,
    memo_date: &str,
    text: &str,
) -> Result<DateMemoResponse, AppError> {
    let day = clean_date(memo_date)?;
    let body = text.trim().to_string();
    if body.chars().count() > 500 {
        return Err(AppError::invalid_request(
            "메모는 500자까지 쓸 수 있습니다.",
        ));
    }
    if body.is_empty() {
        repo.delete(user_id, &day).await?;
        return Ok(DateMemoResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            item: None,
        });
    }
    let old = repo.get(user_id, &day).await?;
    let memo = DateMemo {
        id: old.as_ref().map(|m| m.id).unwrap_or(0),
        user_id: user_id.to_string(),
        memo_date: day,
        text: body,
        created_at: old
            .map(|m| m.created_at)
            .unwrap_or_else(|| Some(Utc::now())),
    };
    Ok(DateMemoResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        item: Some(repo.upsert(memo).await?),
    })
}

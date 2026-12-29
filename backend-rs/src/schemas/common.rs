//! 공통 응답 모델. Python `schemas/common.py`의 Rust 대응이다.
//!
//! 성공 응답은 모두 `disclaimer` 필드를 포함한다 (기본값은
//! `crate::config::DISCLAIMER`로 Python `DISCLAIMER`와 같은 문구다).
//! 날짜·시각 직렬화는 Python `model_dump_json()`과 바이트 동일하게 맞춘다:
//! naive `datetime`은 오프셋 없는 `YYYY-MM-DDTHH:MM:SS[.ffffff]`,
//! `date`는 `YYYY-MM-DD`다. 그래서 `DateTime<Utc>` 필드에는
//! 아래 `naive_datetime` 모듈을 `#[serde(with = ...)]`로 건다
//! (chrono 기본값은 끝에 `Z`를 붙여 Python과 달라진다).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 성공 응답에 들어가는 안내 문구 기본값 (Python `DISCLAIMER`와 동일).
pub fn default_disclaimer() -> String {
    crate::config::DISCLAIMER.to_string()
}

/// 모든 성공 응답의 부모 자리. Rust에는 상속이 없어 각 응답 구조체가
/// 이 필드를 직접 포함한다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiResponse {
    /// 안내 문구. 비우면 `crate::config::DISCLAIMER`가 들어간다.
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
}

impl Default for ApiResponse {
    fn default() -> Self {
        Self {
            disclaimer: default_disclaimer(),
        }
    }
}

/// 표준 오류 응답. 실제 전송 형식은 `crate::errors::ErrorBody`가 맡고,
/// 이 구조체는 채팅·OCR 스트림의 `error` 자리에 들어가는 모양이다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub code: String,
    pub message: String,
    pub status: i64,
    pub request_id: String,
    /// 없으면 `null`이다 (Python `details=None`과 동일).
    #[serde(default)]
    pub details: Option<Value>,
}

impl ErrorResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 글자 수 검사. Python `Field(min_length·max_length)` 대응이다.
/// Python `len()`은 글자 수이므로 바이트가 아닌 `chars()`로 센다.
pub fn check_len(
    field: &str,
    v: &str,
    min: Option<usize>,
    max: Option<usize>,
) -> Result<(), String> {
    let n = v.chars().count();
    if let Some(lo) = min
        && n < lo
    {
        return Err(format!("{field}은(는) {lo}자 이상 입력하세요."));
    }
    if let Some(hi) = max
        && n > hi
    {
        return Err(format!("{field}은(는) {hi}자까지 쓸 수 있어요."));
    }
    Ok(())
}

/// Python `unicodedata.normalize("NFKC", ...)`의 작은 대응.
/// 조제일자·일수 검사에 걸리는 전각 숫자와 전각 공백만 돌린다
/// (전각 영수 `U+FF01`–`U+FF5E` → 반각, `U+3000` → 공백).
/// `unicode-normalization` 크레이트 없이 손으로 처리한다.
pub fn normalize_nfkc_basic(v: &str) -> String {
    v.chars()
        .map(|ch| {
            if ('\u{FF01}'..='\u{FF5E}').contains(&ch) {
                char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch)
            } else if ch == '\u{3000}' {
                ' '
            } else {
                ch
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// 조제일자·진료시작일 검사. 비우거나 `YYYYMMDD` 8자리 실제 날짜만 받는다.
/// Python `clean_dispense_date`와 같은 규칙·같은 오류 문구다.
pub fn clean_dispense_date(v: &str) -> Result<String, String> {
    let s = normalize_nfkc_basic(v);
    if s.is_empty() {
        return Ok(s);
    }
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err("조제일자는 YYYYMMDD 8자리 숫자로 입력하세요.".to_string());
    }
    let y: i32 = s[0..4]
        .parse()
        .map_err(|_| "존재하지 않는 날짜입니다.".to_string())?;
    let m: u32 = s[4..6]
        .parse()
        .map_err(|_| "존재하지 않는 날짜입니다.".to_string())?;
    let d: u32 = s[6..8]
        .parse()
        .map_err(|_| "존재하지 않는 날짜입니다.".to_string())?;
    if chrono::NaiveDate::from_ymd_opt(y, m, d).is_none() {
        return Err("존재하지 않는 날짜입니다.".to_string());
    }
    Ok(s)
}

/// 총 투약일수 검사. 비우거나 1–3650 사이 숫자만 받는다.
/// Python `clean_days_total`과 같은 규칙·같은 오류 문구다.
pub fn clean_days_total(v: &str) -> Result<String, String> {
    let s = normalize_nfkc_basic(v);
    if s.is_empty() {
        return Ok(s);
    }
    match s.parse::<u32>() {
        Ok(n) if (1..=3650).contains(&n) => Ok(s),
        _ => Err("총 투약일수는 1~3650 사이 숫자로 입력하세요.".to_string()),
    }
}

/// `DateTime<Utc>`를 Python naive `isoformat` 모양으로 주고받는다.
/// 직렬화는 오프셋을 떼고, 마이크로초는 0이 아닐 때만 6자리로 붙인다
/// (`2026-01-02T03:04:05`, `...05.123456`).
/// 역직렬화는 그 모양과 RFC 3339(`Z`·오프셋) 둘 다 받는다.
pub mod naive_datetime {
    use chrono::{DateTime, NaiveDateTime, Timelike, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    const FORMATS: [&str; 4] = [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
    ];

    pub fn serialize<S: Serializer>(v: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
        let n = v.naive_utc();
        let out = if n.nanosecond() == 0 {
            n.format("%Y-%m-%dT%H:%M:%S").to_string()
        } else {
            n.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
        };
        s.serialize_str(&out)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
        let text = String::deserialize(d)?;
        if let Ok(dt) = text.parse::<DateTime<Utc>>() {
            return Ok(dt);
        }
        for fmt in FORMATS {
            if let Ok(naive) = NaiveDateTime::parse_from_str(&text, fmt) {
                return Ok(naive.and_utc());
            }
        }
        Err(serde::de::Error::custom(
            "날짜·시각 형식이 올바르지 않습니다.",
        ))
    }
}

/// `Option<DateTime<Utc>>`용. `null`·필드 없음은 `None`이다.
pub mod optional_naive_datetime {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<DateTime<Utc>>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(dt) => super::naive_datetime::serialize(dt, s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateTime<Utc>>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        match opt {
            None => Ok(None),
            Some(text) => {
                if let Ok(dt) = text.parse::<DateTime<Utc>>() {
                    return Ok(Some(dt));
                }
                const FORMATS: [&str; 4] = [
                    "%Y-%m-%dT%H:%M:%S%.f",
                    "%Y-%m-%dT%H:%M:%S",
                    "%Y-%m-%d %H:%M:%S%.f",
                    "%Y-%m-%d %H:%M:%S",
                ];
                for fmt in FORMATS {
                    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(&text, fmt) {
                        return Ok(Some(naive.and_utc()));
                    }
                }
                Err(serde::de::Error::custom(
                    "날짜·시각 형식이 올바르지 않습니다.",
                ))
            }
        }
    }
}

/// 문자열 → 값 맵 (`dict[str, Any]` 자리).
pub type AnyMap = HashMap<String, Value>;

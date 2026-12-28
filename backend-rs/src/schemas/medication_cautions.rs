//! 내 정보 '복용 주의' 모델: 최근 한 달 동안 먹은 약에서 확인할 점.
//! Python `schemas/medication_cautions.py`의 Rust 대응이다.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::common::default_disclaimer;

/// 주의 종류: 하루 용량 초과 / 오래 복용 / 마약류 / 같은 성분 중복 / 병용금기 / 효능군 중복.
pub const CAUTION_TYPES: [&str; 6] = [
    "over_dose",
    "long_use",
    "narcotic",
    "same_ingredient",
    "taboo",
    "same_efficacy",
];

/// 해당하는 약과 날. 중복은 날마다 겹친 약이 달라 여러 개일 수 있다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CautionCase {
    pub drugs: Vec<String>,
    /// 날짜 없는 직접 등록만 있으면 비어 있음.
    #[serde(default)]
    pub first_date: Option<NaiveDate>,
    #[serde(default)]
    pub last_date: Option<NaiveDate>,
}

impl CautionCase {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 복용 주의 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Caution {
    #[serde(rename = "type")]
    pub caution_type: String,
    /// '하루 용량 · 아세트아미노펜' 같은 제목.
    pub title: String,
    pub cases: Vec<CautionCase>,
    pub message: String,
    /// 견준 값: '하루 4,500mg · 기준 4,000mg'.
    #[serde(default)]
    pub basis: String,
    pub source: String,
}

impl Caution {
    /// 주의 종류 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !CAUTION_TYPES.contains(&self.caution_type.as_str()) {
            return Err("type이 올바르지 않습니다.".to_string());
        }
        Ok(())
    }
}

/// 확인하지 못한 약과 이유.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UncheckedDrug {
    pub name: String,
    pub reason: String,
}

impl UncheckedDrug {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 복용 주의 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationCautionsResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub first_date: NaiveDate,
    pub last_date: NaiveDate,
    /// 이 기간에 먹은 약 수 (같은 제품은 하나).
    pub med_count: i64,
    pub cautions: Vec<Caution>,
    /// 확인하지 못한 약과 이유 (경고가 없어도 이 약들은 확인 전).
    #[serde(default)]
    pub unchecked: Vec<UncheckedDrug>,
    /// 식약처 자료를 받는 중인 약 (화면이 잠시 뒤 다시 부른다).
    #[serde(default)]
    pub pending: Vec<String>,
    /// 식약처에 하루 용량·투여기간 기준이 없는 약 ('안전'하다는 뜻이 아님).
    #[serde(default)]
    pub no_limit: Vec<String>,
}

impl MedicationCautionsResponse {
    /// 들어 있는 주의들의 선택지를 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for caution in &self.cautions {
            caution.validate()?;
        }
        Ok(())
    }
}

//! F01 개인 복약 목록 모델. Python `schemas/medications.py`의 Rust 대응이다.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::care_visits::{CareVisit, CareVisitImportRow};
use super::common::{
    check_len, clean_days_total, clean_dispense_date, default_disclaimer, naive_datetime,
    normalize_nfkc_basic,
};

/// 복용 시간대: 아침·점심·저녁·자기전.
pub const TIME_SLOTS: [&str; 4] = ["아침", "점심", "저녁", "자기전"];

/// 복용 시간대 목록 검사. 비울 수 없고, 4가지 중 하나여야 한다.
pub fn validate_time_slots(slots: &[String]) -> Result<(), String> {
    if slots.is_empty() {
        return Err("time_slots는 1개 이상이어야 합니다.".to_string());
    }
    for slot in slots {
        if !TIME_SLOTS.contains(&slot.as_str()) {
            return Err("time_slots는 아침·점심·저녁·자기전 중 하나여야 합니다.".to_string());
        }
    }
    Ok(())
}

/// 복약 1건 등록 요청.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationCreate {
    /// 카탈로그에서 고르면 `drug_id`, 이름만 직접 쓰면 `product_name`
    /// (둘 중 하나는 있어야 한다).
    #[serde(default)]
    pub drug_id: Option<i64>,
    #[serde(default)]
    pub product_name: String,
    pub time_slots: Vec<String>,
    #[serde(default)]
    pub memo: Option<String>,
    #[serde(default)]
    pub dispense_date: String,
    #[serde(default)]
    pub days_total: String,
}

impl MedicationCreate {
    /// 약 지정(번호 또는 이름)·시간대·메모·날짜·일수를 검사한다.
    /// 이름은 앞뒤 공백을 정리한 값으로 판단한다 (정리된 값 저장은 서비스가 맡는다).
    pub fn validate(&self) -> Result<(), String> {
        check_len("product_name", &self.product_name, None, Some(300))?;
        validate_time_slots(&self.time_slots)?;
        if let Some(memo) = &self.memo {
            check_len("memo", memo, None, Some(200))?;
        }
        clean_dispense_date(&self.dispense_date)?;
        clean_days_total(&self.days_total)?;
        let name = normalize_nfkc_basic(&self.product_name);
        if self.drug_id.is_none() && name.is_empty() {
            return Err("약을 고르거나 이름을 직접 입력하세요.".to_string());
        }
        Ok(())
    }
}

/// 복약 1건 (저장된 모양).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Medication {
    pub id: i64,
    pub user_id: String,
    /// 가져온 약은 카탈로그에 없을 수 있어 비워 둔다 (조합경고·요약은 있는 것만 쓴다).
    #[serde(default)]
    pub drug_id: Option<i64>,
    /// 심평원 PDF 투약 행의 처방/조제 구분 (예: 외래·처방조제). 직접 등록·엑셀은 빈값.
    #[serde(default)]
    pub origin: String,
    pub drug_name: String,
    /// 가져온 약은 조제일자가 기준이라 시간대가 없을 수 있다.
    #[serde(default)]
    pub time_slots: Vec<String>,
    #[serde(default)]
    pub memo: Option<String>,
    /// 심평원 원본 11컬럼 (직접 등록은 비워 둔다).
    #[serde(default)]
    pub dispense_date: String,
    #[serde(default)]
    pub prescriber: String,
    #[serde(default)]
    pub dispenser: String,
    #[serde(default)]
    pub product_name: String,
    #[serde(default)]
    pub efficacy_class: String,
    #[serde(default)]
    pub ingredient_text: String,
    #[serde(default)]
    pub item_code: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub dose_once: String,
    #[serde(default)]
    pub doses_daily: String,
    #[serde(default)]
    pub days_total: String,
    /// 11컬럼 합친 값의 해시 (사용자별 중복 방지, 직접 등록은 없음).
    #[serde(default)]
    pub row_hash: Option<String>,
    #[serde(with = "naive_datetime")]
    pub created_at: DateTime<Utc>,
}

impl Medication {
    /// 문자열 길이 상한·시간대 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("drug_name", &self.drug_name, None, Some(300))?;
        for slot in &self.time_slots {
            if !TIME_SLOTS.contains(&slot.as_str()) {
                return Err("time_slots는 아침·점심·저녁·자기전 중 하나여야 합니다.".to_string());
            }
        }
        if let Some(memo) = &self.memo {
            check_len("memo", memo, None, Some(200))?;
        }
        check_len("product_name", &self.product_name, None, Some(300))?;
        Ok(())
    }
}

/// 복약 목록 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationListResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub user_id: String,
    pub items: Vec<Medication>,
}

impl MedicationListResponse {
    /// 들어 있는 복약들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// 복약 1건 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub item: Medication,
}

impl MedicationResponse {
    /// 들어 있는 복약을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        self.item.validate()
    }
}

/// 복약 삭제 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationDeleteResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub deleted_id: i64,
}

impl MedicationDeleteResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 일자 단위 삭제 결과. 메모는 있으면 지우고 없으면 `False`다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationDateDeleteResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub deleted_meds: i64,
    pub deleted_visits: i64,
    pub deleted_memo: bool,
}

impl MedicationDateDeleteResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 가져오기 한 행. 제품명만 필수, 나머지는 빈 문자열 허용. 길이 상한은 DB 컬럼과 같다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationImportRow {
    #[serde(default)]
    pub dispense_date: String,
    #[serde(default)]
    pub prescriber: String,
    #[serde(default)]
    pub dispenser: String,
    /// 빈 제품명은 요청 전체를 막지 않고 `skipped`로 돌려준다.
    #[serde(default)]
    pub product_name: String,
    #[serde(default)]
    pub efficacy_class: String,
    #[serde(default)]
    pub ingredient_text: String,
    #[serde(default)]
    pub item_code: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub dose_once: String,
    #[serde(default)]
    pub doses_daily: String,
    #[serde(default)]
    pub days_total: String,
}

impl MedicationImportRow {
    /// 길이 상한과 총 투약일수를 검사한다 (`dispense_date`는 여기서 검사하지 않는다).
    pub fn validate(&self) -> Result<(), String> {
        check_len("dispense_date", &self.dispense_date, None, Some(20))?;
        check_len("prescriber", &self.prescriber, None, Some(200))?;
        check_len("dispenser", &self.dispenser, None, Some(200))?;
        check_len("product_name", &self.product_name, None, Some(300))?;
        check_len("efficacy_class", &self.efficacy_class, None, Some(200))?;
        check_len("ingredient_text", &self.ingredient_text, None, Some(500))?;
        check_len("item_code", &self.item_code, None, Some(50))?;
        check_len("unit", &self.unit, None, Some(20))?;
        check_len("dose_once", &self.dose_once, None, Some(50))?;
        check_len("doses_daily", &self.doses_daily, None, Some(20))?;
        check_len("days_total", &self.days_total, None, Some(20))?;
        clean_days_total(&self.days_total)?;
        Ok(())
    }
}

/// 엑셀 가져오기 요청.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationImportRequest {
    pub rows: Vec<MedicationImportRow>,
}

impl MedicationImportRequest {
    /// 행 1–500개와 각 행을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if self.rows.is_empty() || self.rows.len() > 500 {
            return Err("rows는 1개 이상 500개 이하이어야 합니다.".to_string());
        }
        for row in &self.rows {
            row.validate()?;
        }
        Ok(())
    }
}

/// 가져오기 결과. `skipped`는 빈 제품명 행 번호, `duplicates`는 이미 있던 제품명이다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationImportResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub items: Vec<Medication>,
    #[serde(default)]
    pub skipped: Vec<i64>,
    #[serde(default)]
    pub duplicates: Vec<String>,
}

impl MedicationImportResponse {
    /// 들어 있는 복약들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// 심평원 내 진료정보 열람(PDF 처방조제정보) 1행. 엑셀 11컬럼과 달리 약효분류·약품코드·단위가 없다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationImportPdfRow {
    #[serde(default)]
    pub dispense_date: String,
    #[serde(default)]
    pub institution: String,
    /// 처방/조제 구분 (예: 외래·처방조제).
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub product_name: String,
    #[serde(default)]
    pub ingredient_text: String,
    #[serde(default)]
    pub dose_once: String,
    #[serde(default)]
    pub doses_daily: String,
    #[serde(default)]
    pub days_total: String,
}

impl MedicationImportPdfRow {
    /// 날짜는 숫자만 남기고(PDF 대시형 대응) 기존 검사를 탄다. 일수도 함께 본다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("dispense_date", &self.dispense_date, None, Some(20))?;
        let digits: String = self
            .dispense_date
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        clean_dispense_date(&digits)?;
        check_len("institution", &self.institution, None, Some(200))?;
        check_len("origin", &self.origin, None, Some(20))?;
        check_len("product_name", &self.product_name, None, Some(300))?;
        check_len("ingredient_text", &self.ingredient_text, None, Some(500))?;
        check_len("dose_once", &self.dose_once, None, Some(50))?;
        check_len("doses_daily", &self.doses_daily, None, Some(20))?;
        check_len("days_total", &self.days_total, None, Some(20))?;
        clean_days_total(&self.days_total)?;
        Ok(())
    }
}

/// PDF 가져오기. 투약 행과 진료 행을 함께 받는다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationImportPdfRequest {
    #[serde(default)]
    pub doses: Vec<MedicationImportPdfRow>,
    #[serde(default)]
    pub visits: Vec<CareVisitImportRow>,
    /// 민감정보 수집·이용 동의서 버전 (frontend 동의 체크박스). `services.consents`와 같은 값이어야 한다.
    #[serde(default)]
    pub consent_version: String,
}

impl MedicationImportPdfRequest {
    /// 각 목록 500개 이하·둘 중 하나는 있어야 함·동의 버전을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if self.doses.len() > 500 {
            return Err("doses는 500개 이하이어야 합니다.".to_string());
        }
        if self.visits.len() > 500 {
            return Err("visits는 500개 이하이어야 합니다.".to_string());
        }
        for dose in &self.doses {
            dose.validate()?;
        }
        for visit in &self.visits {
            visit.validate()?;
        }
        check_len("consent_version", &self.consent_version, None, Some(20))?;
        if self.doses.is_empty() && self.visits.is_empty() {
            return Err("저장할 행이 없습니다.".to_string());
        }
        if self.consent_version.trim().is_empty() {
            return Err("민감정보 수집·이용에 동의해야 저장할 수 있습니다.".to_string());
        }
        Ok(())
    }
}

/// PDF 가져오기 결과. 투약·진료를 따로 보고한다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MedicationImportPdfResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    #[serde(default)]
    pub dose_items: Vec<Medication>,
    #[serde(default)]
    pub dose_skipped: Vec<i64>,
    #[serde(default)]
    pub dose_duplicates: Vec<String>,
    #[serde(default)]
    pub visit_items: Vec<CareVisit>,
    #[serde(default)]
    pub visit_skipped: Vec<i64>,
    #[serde(default)]
    pub visit_duplicates: Vec<String>,
}

impl MedicationImportPdfResponse {
    /// 들어 있는 투약·진찰 행들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for item in &self.dose_items {
            item.validate()?;
        }
        for item in &self.visit_items {
            item.validate()?;
        }
        Ok(())
    }
}

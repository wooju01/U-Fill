//! 심평원 내 진료정보 열람(PDF 기본진료정보) 모델. Python `schemas/care_visits.py`의 Rust 대응이다.
//!
//! 금액·일수는 화면 표시용 문자열로 둔다.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::common::{check_len, clean_dispense_date, default_disclaimer, naive_datetime};

/// 진료 1행 (저장된 모양).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CareVisit {
    pub id: i64,
    pub user_id: String,
    #[serde(default)]
    pub visit_date: String,
    #[serde(default)]
    pub institution: String,
    #[serde(default)]
    pub department: String,
    #[serde(default)]
    pub visit_type: String,
    #[serde(default)]
    pub disease_code: String,
    #[serde(default)]
    pub disease_name: String,
    #[serde(default)]
    pub visit_days: String,
    #[serde(default)]
    pub total_cost: String,
    #[serde(default)]
    pub benefit_amount: String,
    #[serde(default)]
    pub self_cost: String,
    #[serde(default)]
    pub row_hash: Option<String>,
    #[serde(with = "naive_datetime")]
    pub created_at: DateTime<Utc>,
}

impl CareVisit {
    /// 문자열 길이 상한을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("institution", &self.institution, None, Some(200))?;
        check_len("department", &self.department, None, Some(100))?;
        check_len("visit_type", &self.visit_type, None, Some(20))?;
        check_len("disease_code", &self.disease_code, None, Some(50))?;
        check_len("disease_name", &self.disease_name, None, Some(300))?;
        check_len("visit_days", &self.visit_days, None, Some(20))?;
        check_len("total_cost", &self.total_cost, None, Some(50))?;
        check_len("benefit_amount", &self.benefit_amount, None, Some(50))?;
        check_len("self_cost", &self.self_cost, None, Some(50))?;
        Ok(())
    }
}

/// 진료 1행 입력. 날짜·기관·상병명만 있으면 받고 나머지는 빈 문자열을 허용한다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CareVisitImportRow {
    #[serde(default)]
    pub visit_date: String,
    #[serde(default)]
    pub institution: String,
    #[serde(default)]
    pub department: String,
    #[serde(default)]
    pub visit_type: String,
    #[serde(default)]
    pub disease_code: String,
    #[serde(default)]
    pub disease_name: String,
    #[serde(default)]
    pub visit_days: String,
    #[serde(default)]
    pub total_cost: String,
    #[serde(default)]
    pub benefit_amount: String,
    #[serde(default)]
    pub self_cost: String,
}

impl CareVisitImportRow {
    /// 날짜는 숫자만 남기고(PDF 대시형 `YYYY-MM-DD` 대응) 기존 검사를 탄다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("visit_date", &self.visit_date, None, Some(20))?;
        let digits: String = self
            .visit_date
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        clean_dispense_date(&digits)?;
        check_len("institution", &self.institution, None, Some(200))?;
        check_len("department", &self.department, None, Some(100))?;
        check_len("visit_type", &self.visit_type, None, Some(20))?;
        check_len("disease_code", &self.disease_code, None, Some(50))?;
        check_len("disease_name", &self.disease_name, None, Some(300))?;
        check_len("visit_days", &self.visit_days, None, Some(20))?;
        check_len("total_cost", &self.total_cost, None, Some(50))?;
        check_len("benefit_amount", &self.benefit_amount, None, Some(50))?;
        check_len("self_cost", &self.self_cost, None, Some(50))?;
        Ok(())
    }
}

/// 진찰 1건 직접 등록. 날짜·기관·상병은 다 있어야 한다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CareVisitCreate {
    #[serde(default)]
    pub visit_date: String,
    #[serde(default)]
    pub institution: String,
    #[serde(default)]
    pub department: String,
    #[serde(default)]
    pub visit_type: String,
    #[serde(default)]
    pub disease_code: String,
    #[serde(default)]
    pub disease_name: String,
    #[serde(default)]
    pub visit_days: String,
}

impl CareVisitCreate {
    /// 날짜는 비울 수 없고, 숫자만 남겨 기존 검사를 탄다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("visit_date", &self.visit_date, None, Some(20))?;
        let digits: String = self
            .visit_date
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        if digits.is_empty() {
            return Err("진찰일자를 입력하세요.".to_string());
        }
        clean_dispense_date(&digits)?;
        check_len("institution", &self.institution, None, Some(200))?;
        check_len("department", &self.department, None, Some(100))?;
        check_len("visit_type", &self.visit_type, None, Some(20))?;
        check_len("disease_code", &self.disease_code, None, Some(50))?;
        check_len("disease_name", &self.disease_name, None, Some(300))?;
        check_len("visit_days", &self.visit_days, None, Some(20))?;
        Ok(())
    }
}

/// 진찰 1건 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CareVisitResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub item: CareVisit,
}

impl CareVisitResponse {
    /// 들어 있는 진찰 행을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        self.item.validate()
    }
}

/// 진찰 삭제 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CareVisitDeleteResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub deleted_id: i64,
}

impl CareVisitDeleteResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 가져오기 결과. `skipped`는 빈 상병명·기관 행 번호, `duplicates`는 이미 있던 상병명이다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CareVisitImportResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    #[serde(default)]
    pub items: Vec<CareVisit>,
    #[serde(default)]
    pub skipped: Vec<i64>,
    #[serde(default)]
    pub duplicates: Vec<String>,
}

impl CareVisitImportResponse {
    /// 들어 있는 진찰 행들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// 진찰 목록 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CareVisitListResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub user_id: String,
    pub items: Vec<CareVisit>,
}

impl CareVisitListResponse {
    /// 들어 있는 진찰 행들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

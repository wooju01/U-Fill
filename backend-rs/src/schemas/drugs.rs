//! 약 정보 (F02 사람 / F03 동물 / F04 건강기능식품 / 식물 확장) 모델.
//! Python `schemas/drugs.py`의 Rust 대응이다.

use std::collections::HashMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::common::{check_len, default_disclaimer};

/// 약 종류: 사람·동물·건강기능식품·식물.
pub const DRUG_KINDS: [&str; 4] = ["human", "animal", "supplement", "plant"];
/// 설명서 구역: 효능·사용법·주의사항·상호작용·부작용·보관법·허가정보.
pub const SECTION_TYPES: [&str; 7] = [
    "효능",
    "사용법",
    "주의사항",
    "상호작용",
    "부작용",
    "보관법",
    "허가정보",
];

/// 약 설명서 구역 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrugSection {
    pub section_type: String,
    pub body: String,
    pub source: String,
}

impl DrugSection {
    /// 구역 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !SECTION_TYPES.contains(&self.section_type.as_str()) {
            return Err("section_type이 올바르지 않습니다.".to_string());
        }
        Ok(())
    }
}

/// 약 목록에 보여 줄 요약 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrugSummary {
    pub id: i64,
    pub kind: String,
    pub product_name: String,
    #[serde(default)]
    pub company_name: Option<String>,
    #[serde(default)]
    pub item_code: Option<String>,
    #[serde(default)]
    pub image_url: Option<String>,
    /// 전문의약품 / 일반의약품.
    #[serde(default)]
    pub etc_otc: Option<String>,
    /// 동물용 약: 2023 허가 목록에 있음 / 없음(허가 취소 가능성).
    #[serde(default)]
    pub permit_status: Option<String>,
    /// 마약류 구분 ('향정' 등, ''이면 마약류 아님, `None`이면 모름).
    #[serde(default)]
    pub narcotic_kind: Option<String>,
    /// 성분·효능군은 DUR 판정에 쓰인다 (공공 API에서 받아오는 값).
    #[serde(default)]
    pub ingredients: Vec<String>,
    #[serde(default)]
    pub efficacy_group: Option<String>,
}

impl DrugSummary {
    /// 약 종류 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !DRUG_KINDS.contains(&self.kind.as_str()) {
            return Err("kind는 human·animal·supplement·plant 중 하나여야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 약 상세 (요약 + 설명서 구역들).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrugDetail {
    pub id: i64,
    pub kind: String,
    pub product_name: String,
    #[serde(default)]
    pub company_name: Option<String>,
    #[serde(default)]
    pub item_code: Option<String>,
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(default)]
    pub etc_otc: Option<String>,
    #[serde(default)]
    pub permit_status: Option<String>,
    #[serde(default)]
    pub narcotic_kind: Option<String>,
    #[serde(default)]
    pub ingredients: Vec<String>,
    #[serde(default)]
    pub efficacy_group: Option<String>,
    #[serde(default)]
    pub sections: Vec<DrugSection>,
    pub source: String,
    pub updated_at: NaiveDate,
}

impl DrugDetail {
    /// 약 종류·구역 선택지를 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !DRUG_KINDS.contains(&self.kind.as_str()) {
            return Err("kind는 human·animal·supplement·plant 중 하나여야 합니다.".to_string());
        }
        for section in &self.sections {
            section.validate()?;
        }
        Ok(())
    }
}

/// 약 목록 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrugListResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub kind: String,
    pub query: String,
    pub total: i64,
    pub items: Vec<DrugSummary>,
}

impl DrugListResponse {
    /// 약 종류·들어 있는 요약들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !DRUG_KINDS.contains(&self.kind.as_str()) {
            return Err("kind는 human·animal·supplement·plant 중 하나여야 합니다.".to_string());
        }
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// 약 상세 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrugDetailResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub item: DrugDetail,
}

impl DrugDetailResponse {
    /// 들어 있는 약 상세를 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        self.item.validate()
    }
}

/// 함께 먹으면 안 되는 상대 성분 하나 (DUR 병용금기).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComboTaboo {
    pub ingredient: String,
    #[serde(default)]
    pub ingredient_en: Option<String>,
    /// 금기 사유 (예: QT연장).
    pub reason: String,
    /// 이 성분이 든 제품 이름.
    pub products: Vec<String>,
}

impl ComboTaboo {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 병용금기 조회 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComboTabooResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub drug_id: i64,
    /// 품목기준코드. `null`일 수 있지만 자리는 항상 있다.
    pub item_code: Option<String>,
    pub source: String,
    /// API의 전체 건수 (상대 제품 기준).
    pub total_rows: i64,
    /// 건수가 많아 일부 페이지만 받았는지.
    pub truncated: bool,
    pub items: Vec<ComboTaboo>,
}

impl ComboTabooResponse {
    /// 들어 있는 금기들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// 약 이름 → 약 번호 찾기 (약 봉투 화면에서 이름을 누르면 상세 화면을 열려고).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrugIdsRequest {
    pub names: Vec<String>,
}

impl DrugIdsRequest {
    /// 이름 1–100개를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if self.names.is_empty() || self.names.len() > 100 {
            return Err("names는 1개 이상 100개 이하이어야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 찾은 이름만 들어 있다 (못 찾은 이름은 빠짐).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrugIdsResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub ids: HashMap<String, i64>,
}

impl DrugIdsResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 약 이름 하나 → 약 번호 (내 정보 화면에서 이름을 누르면 상세 화면으로 가려고).
/// 없으면 공공 API에서 찾아 저장한다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrugResolveRequest {
    pub name: String,
}

impl DrugResolveRequest {
    /// 이름 1–300자를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("name", &self.name, Some(1), Some(300))?;
        Ok(())
    }
}

/// 약 번호 찾기 응답. 못 찾으면 `id`가 없음. 우리 약 데이터에 없어서 공공 API를 불렀으면 `fetched`다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrugResolveResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub fetched: bool,
}

impl DrugResolveResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

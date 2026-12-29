//! F13 약국/병원 찾기 모델 (약국과 병원이 같은 모양을 쓴다).
//! Python `schemas/pharmacies.py`의 Rust 대응이다.

use serde::{Deserialize, Serialize};

use super::common::{check_len, default_disclaimer};

/// 영업 상태: 문 염·곧 닫음·문 닫음·모름.
pub const PHARMACY_STATUSES: [&str; 4] = ["open", "before", "closed", "unknown"];

/// 위치 둘레의 시·군·구 (화면이 카카오로 찾음). 있으면 그 지역 전체에서 찾아 문 닫은 곳도 나온다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NearbyArea {
    /// 시·도 (예: 경기도).
    pub sido: String,
    /// 시·군·구 (예: 화성시·강남구). 세종처럼 없으면 빈 글자.
    #[serde(default)]
    pub sigungu: String,
}

impl NearbyArea {
    /// 시·도 2–20자·시·군·구 20자 상한을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("sido", &self.sido, Some(2), Some(20))?;
        check_len("sigungu", &self.sigungu, None, Some(20))?;
        Ok(())
    }

    /// 앞뒤 공백을 정리한 (시·도, 시·군·구) 쌍. Python `area_list()`와 동일하다.
    pub fn area_tuple(&self) -> (String, String) {
        (
            self.sido.trim().to_string(),
            self.sigungu.trim().to_string(),
        )
    }
}

/// 근처 약국/병원 요청. 우리나라 범위 밖 좌표는 받지 않는다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NearbyRequest {
    pub lat: f64,
    pub lng: f64,
    #[serde(default)]
    pub areas: Vec<NearbyArea>,
}

impl NearbyRequest {
    /// 위도·경도 범위와 지역 12개 상한을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !(32.0..=39.5).contains(&self.lat) {
            return Err("lat은 32 이상 39.5 이하여야 합니다.".to_string());
        }
        if !(124.0..=132.5).contains(&self.lng) {
            return Err("lng은 124 이상 132.5 이하여야 합니다.".to_string());
        }
        if self.areas.len() > 12 {
            return Err("areas는 12개까지 물을 수 있어요.".to_string());
        }
        for area in &self.areas {
            area.validate()?;
        }
        Ok(())
    }

    /// 정리된 지역 쌍 목록. Python `area_list()`와 동일하다.
    pub fn area_list(&self) -> Vec<(String, String)> {
        self.areas.iter().map(NearbyArea::area_tuple).collect()
    }
}

/// 약국·병원 1곳.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PharmacyItem {
    pub id: String,
    pub name: String,
    pub address: String,
    pub tel: String,
    pub lat: f64,
    pub lng: f64,
    pub distance_m: i64,
    /// 오늘 운영 시간 HHMM, 모르면 빈 글자.
    pub open_time: String,
    pub close_time: String,
    pub status: String,
    /// 병원 종류 (의원·종합병원 등), 약국은 빈 글자.
    #[serde(default)]
    pub kind_name: String,
}

impl PharmacyItem {
    /// 영업 상태 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !PHARMACY_STATUSES.contains(&self.status.as_str()) {
            return Err("status는 open·before·closed·unknown 중 하나여야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 근처 약국/병원 목록 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PharmaciesResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub items: Vec<PharmacyItem>,
    /// `true`면 실제 약국이 아닌 예시.
    pub is_sample: bool,
    /// `true`면 찾는 수를 다 채워 더 먼 약국은 빠졌을 수 있음.
    pub truncated: bool,
    /// `true`면 지금 문을 연 곳만 들어 있음 (지역을 몰라 위치 조회 API를 썼을 때).
    #[serde(default)]
    pub open_only: bool,
}

impl PharmaciesResponse {
    /// 들어 있는 약국·병원들의 선택지를 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// 요일별 운영 시간. `day`는 1=월 … 7=일, 8=공휴일이다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PharmacyDayHours {
    pub day: i64,
    pub open_time: String,
    pub close_time: String,
}

impl PharmacyDayHours {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 약국/병원 상세 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PharmacyDetailResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub id: String,
    pub name: String,
    pub address: String,
    pub tel: String,
    pub hours: Vec<PharmacyDayHours>,
    /// 진료과목 (병원만).
    #[serde(default)]
    pub departments: Vec<String>,
    pub is_sample: bool,
}

impl PharmacyDetailResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

//! 민감정보 수집·이용 동의 기록 모델. Python `schemas/consents.py`의 Rust 대응이다.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::common::{check_len, default_disclaimer, naive_datetime};

/// 동의 기록 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrivacyConsent {
    pub id: i64,
    pub user_id: String,
    #[serde(default)]
    pub consent_key: String,
    #[serde(default)]
    pub version: String,
    #[serde(with = "naive_datetime")]
    pub agreed_at: DateTime<Utc>,
    #[serde(with = "naive_datetime")]
    pub created_at: DateTime<Utc>,
}

impl PrivacyConsent {
    /// 문자열 길이 상한을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("consent_key", &self.consent_key, None, Some(50))?;
        check_len("version", &self.version, None, Some(20))?;
        Ok(())
    }
}

/// 동의서 전문 한 버전. DB(`consent_forms`)가 출처이며 버전별로 행을 쌓는다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsentForm {
    pub key: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub title: String,
    /// 전문 위에 크게 띄우는 한 줄 요약.
    #[serde(default)]
    pub intro: String,
    /// 접어서 보여주는 본문 전문.
    #[serde(default)]
    pub text: String,
    /// 빨간 강조 주의점 제목.
    #[serde(default)]
    pub caution_key: String,
    /// 빨간 강조 주의점 내용.
    #[serde(default)]
    pub caution_text: String,
}

impl ConsentForm {
    /// 문자열 길이 상한을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("version", &self.version, None, Some(20))?;
        check_len("title", &self.title, None, Some(200))?;
        Ok(())
    }
}

/// 동의서 하나: 지금 버전·제목·요약·전문·주의점과 이 사용자가 지금 버전에 동의했는지.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsentStatus {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub key: String,
    pub version: String,
    pub title: String,
    #[serde(default)]
    pub intro: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub caution_key: String,
    #[serde(default)]
    pub caution_text: String,
    pub agreed: bool,
}

impl ConsentStatus {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 동의 요청. 화면이 보여 준 동의서 버전이다. 그사이 동의서가 바뀌었으면 422다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsentAgreeRequest {
    pub version: String,
}

impl ConsentAgreeRequest {
    /// 버전 1–20자를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("version", &self.version, Some(1), Some(20))?;
        Ok(())
    }
}

/// 동의 철회 결과. 동의 기록과 저장된 진료·투약 정보, 채팅에 올린 사진을 함께 지운다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsentWithdrawResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub key: String,
    #[serde(default)]
    pub agreed: bool,
    #[serde(default)]
    pub deleted_medications: i64,
    #[serde(default)]
    pub deleted_visits: i64,
    #[serde(default)]
    pub deleted_chat_photos: i64,
    #[serde(default)]
    pub deleted_analysis_photos: i64,
}

impl ConsentWithdrawResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

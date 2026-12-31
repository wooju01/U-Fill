//! 로그인(로컬 ID/PW + JWT) 요청·응답. Python `schemas/auth.py`의 Rust 대응이다.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::common::{check_len, default_disclaimer, naive_datetime};

/// bcrypt는 72바이트까지만 처리한다. 그 이상은 해싱이 실패하므로 경계에서 막는다.
const MAX_PASSWORD_BYTES: usize = 72;

/// 흔한 비밀번호 (유출 목록 상위). 길이와 별개로 가입·로그인을 막는다.
const COMMON_PASSWORDS: [&str; 15] = [
    "password",
    "password123",
    "password1",
    "12345678",
    "123456789",
    "1234567890",
    "qwerty",
    "qwerty123",
    "abc123",
    "11111111",
    "letmein",
    "welcome",
    "welcome123",
    "admin123",
    "test1234",
];

/// bcrypt 한계(72바이트)와 흔한 비밀번호를 검사한다. Python `_check_password_bytes`와 동일.
pub fn check_password_bytes(v: &str) -> Result<(), String> {
    if v.len() > MAX_PASSWORD_BYTES {
        return Err("비밀번호는 72바이트 이하로 입력하세요.".to_string());
    }
    if v.chars().any(|ch| (ch as u32) < 32 || ch == '\u{7f}') {
        // NUL 등 제어문자는 bcrypt 처리와 로그인 검증이 어긋나 계정이 잠길 수 있어 미리 막는다.
        return Err("비밀번호에 제어문자를 쓸 수 없습니다.".to_string());
    }
    if COMMON_PASSWORDS.contains(&v.to_lowercase().as_str()) {
        return Err("너무 흔한 비밀번호입니다. 다른 비밀번호를 사용하세요.".to_string());
    }
    Ok(())
}

fn default_token_type() -> String {
    "bearer".to_string()
}

/// 회원가입 요청.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignupRequest {
    pub login_id: String,
    pub password: String,
    /// 없으면 `null`이다.
    #[serde(default)]
    pub nickname: Option<String>,
}

impl SignupRequest {
    /// `login_id` 3–50자, `password` 8–100자 + bcrypt 정책을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("login_id", &self.login_id, Some(3), Some(50))?;
        check_len("password", &self.password, Some(8), Some(100))?;
        check_password_bytes(&self.password)?;
        if let Some(nickname) = &self.nickname {
            check_len("nickname", nickname, None, Some(50))?;
        }
        Ok(())
    }
}

/// 로그인 요청.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginRequest {
    pub login_id: String,
    pub password: String,
}

impl LoginRequest {
    /// `login_id` 1–50자, `password` 1–100자 + bcrypt 정책을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("login_id", &self.login_id, Some(1), Some(50))?;
        check_len("password", &self.password, Some(1), Some(100))?;
        check_password_bytes(&self.password)?;
        Ok(())
    }
}

/// 저장소용 사용자 (비밀번호 해시 포함, 응답으로 그대로 내보내지 않음).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: i64,
    pub login_id: String,
    pub password_hash: String,
    #[serde(default)]
    pub nickname: Option<String>,
    #[serde(with = "naive_datetime")]
    pub created_at: DateTime<Utc>,
    /// 승인 상태 (`pending`/`approved`/`rejected`). 가입하면 `pending`이다.
    pub status: String,
    /// 관리자 플래그. DB에서 직접 지정한다.
    pub is_admin: bool,
}

impl User {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 공개용 사용자 정보 (비밀번호 해시 없음).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserPublic {
    pub id: i64,
    pub login_id: String,
    #[serde(default)]
    pub nickname: Option<String>,
    #[serde(with = "naive_datetime")]
    pub created_at: DateTime<Utc>,
}

impl UserPublic {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 회원가입 응답. 신규·기존 ID를 구분하지 않는다 (계정 열거 방지).
/// 가입하면 `pending`이라 토큰은 주지 않는다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignupResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub message: String,
}

impl SignupResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 관리자용 사용자 한 줄 (대기 목록).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminUserItem {
    pub id: i64,
    pub login_id: String,
    #[serde(default)]
    pub nickname: Option<String>,
    pub status: String,
    #[serde(with = "naive_datetime")]
    pub created_at: DateTime<Utc>,
}

/// 로그인 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub access_token: String,
    #[serde(default = "default_token_type")]
    pub token_type: String,
}

impl LoginResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 내 정보 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub user: UserPublic,
}

impl MeResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 로그아웃 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogoutResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    #[serde(default = "default_logout_message")]
    pub message: String,
}

fn default_logout_message() -> String {
    "로그아웃했습니다.".to_string()
}

impl LogoutResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 회원탈퇴 결과. 계정과 저장된 모든 사용자 정보를 함께 지운다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WithdrawAccountResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    #[serde(default)]
    pub deleted_medications: i64,
    #[serde(default)]
    pub deleted_visits: i64,
    #[serde(default)]
    pub deleted_memos: i64,
    #[serde(default)]
    pub deleted_consents: i64,
    #[serde(default)]
    pub deleted_conversations: i64,
    #[serde(default)]
    pub deleted_analysis_photos: i64,
}

impl WithdrawAccountResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

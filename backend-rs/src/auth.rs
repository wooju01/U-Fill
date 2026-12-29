//! 비밀번호 해싱(bcrypt)과 JWT 발급·검증. Python `core/security.py`의 대응이다.
//!
//! 동작을 그대로 옮겼다: bcrypt `$2b$` 해시·검증, HS256 토큰, 클레임
//! (`sub`·`sid`·`iat`·`exp`·`login_at` 정수), 없는 계정용 더미 검증,
//! 슬라이딩 갱신(같은 `sid`·`login_at`으로 만료만 연장)과 절대 수명 규칙.
//! 비밀번호 72바이트 한계·가입/로그인 흐름은 서비스 단계(4단계)에서 붙인다.

use std::sync::LazyLock;

use chrono::{DateTime, Utc};
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};

use crate::repositories::{sessions::SessionsRepository, users::UsersRepository};

/// 슬라이딩 갱신 토큰을 담는 응답 헤더. Python `REFRESHED_TOKEN_HEADER`와 같다.
pub const REFRESHED_TOKEN_HEADER: &str = "X-Access-Token";

/// 비밀번호를 bcrypt 해시로 바꾼다 (원문은 어디에도 저장하지 않음).
/// Python `bcrypt.gensalt()` 기본값과 같은 비용 12를 쓴다.
pub fn hash_password(password: &str) -> String {
    bcrypt::hash(password, bcrypt::DEFAULT_COST).expect("해싱 실패")
}

/// 입력 비밀번호가 저장된 해시와 맞는지 확인한다.
/// Python처럼 해시가 깨졌을 때도 `false`를 돌린다 (예외를 던지지 않음).
pub fn verify_password(password: &str, password_hash: &str) -> bool {
    bcrypt::verify(password, password_hash).unwrap_or(false)
}

/// 존재하지 않는 계정으로 로그인해도 bcrypt 검증을 한 번 돌리기 위한 더미 해시.
/// 프로세스마다 한 번 만든다 (Python은 가져올 때 한 번 만든다).
static DUMMY_PASSWORD_HASH: LazyLock<String> =
    LazyLock::new(|| hash_password("u-fill-unknown-user-dummy"));

/// 없는 계정 로그인 시 호출한다. 결과는 버리고 검증 시간만 맞춘다.
pub fn verify_against_dummy(password: &str) {
    let _ = verify_password(password, &DUMMY_PASSWORD_HASH);
}

/// JWT 내용. Python `TokenClaims`와 같다.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenClaims {
    /// 사용자 id (문자열).
    pub subject: String,
    /// 세션(기기별 로그인) id.
    pub sid: String,
    /// 최초 로그인 시각. 슬라이딩 갱신 때 그대로 물려받아 절대 수명을 잰다.
    pub login_at: DateTime<Utc>,
}

/// 선로 위 토큰 모양. `login_at`은 Python처럼 정수로 저장한다.
#[derive(Debug, Serialize, Deserialize)]
struct WireClaims {
    sub: String,
    sid: String,
    iat: i64,
    exp: i64,
    login_at: i64,
}

/// 로그인 토큰(JWT, HS256)을 만든다.
/// `login_at`이 없으면 지금을 최초 로그인으로 찍는다.
pub fn create_access_token(
    subject: &str,
    sid: &str,
    secret_key: &str,
    expires_minutes: u64,
    login_at: Option<DateTime<Utc>>,
) -> String {
    let now = Utc::now();
    let first = login_at.unwrap_or(now);
    let claims = WireClaims {
        sub: subject.to_string(),
        sid: sid.to_string(),
        iat: now.timestamp(),
        exp: now.timestamp() + expires_minutes as i64 * 60,
        login_at: first.timestamp(),
    };
    let key = EncodingKey::from_secret(secret_key.as_bytes()).expect("JWT 비밀키 오류");
    jsonwebtoken::encode(&Header::default(), &claims, &key).expect("토큰 발급 실패")
}

/// 토큰을 검증하고 내용을 돌려준다.
/// 유효하지 않거나 `sid`·`login_at`이 없으면(구 토큰) `None`이다.
/// 만료(`exp`) 검사는 Python(PyJWT 기본값)과 같이 켜 둔다.
pub fn decode_access_token(token: &str, secret_key: &str) -> Option<TokenClaims> {
    let key = DecodingKey::from_secret(secret_key.as_bytes()).ok()?;
    let data = jsonwebtoken::decode::<serde_json::Value>(
        token,
        &key,
        &Validation::new(jsonwebtoken::Algorithm::HS256),
    )
    .ok()?;
    let payload = data.claims;
    let subject = payload.get("sub")?.as_str()?;
    let sid = payload.get("sid")?.as_str()?;
    // Python `_as_utc`와 같다: 숫자만 받고, 선로(JSON)에는 숫자만 오간다.
    let login_at = payload.get("login_at")?.as_i64()?;
    let login_at = DateTime::from_timestamp(login_at, 0)?;
    Some(TokenClaims {
        subject: subject.to_string(),
        sid: sid.to_string(),
        login_at,
    })
}

/// 절대 수명 규칙: 최초 로그인부터 일정 시간이 지나면 재로그인이 필요하다.
/// Python `verify_access_token`의 검사를 그대로 옮겼다.
pub fn session_expired(login_at: DateTime<Utc>, now: DateTime<Utc>, absolute_hours: u64) -> bool {
    now - login_at > chrono::Duration::hours(absolute_hours as i64)
}

/// 검증된 로그인 사용자·세션. 라우터는 이걸로 사용자를 구분한다.
/// Python `dependencies.AuthContext`와 같다.
#[derive(Debug, Clone)]
pub struct AuthContext {
    pub user: crate::schemas::auth::UserPublic,
    pub sid: String,
    pub login_at: DateTime<Utc>,
    /// 관리자 여부. 승인 API 경계에서 쓴다 (응답에는 내보내지 않음).
    pub is_admin: bool,
}

/// Bearer 토큰을 검증하고 현재 로그인 사용자·세션을 돌려준다.
/// 없거나 유효하지 않으면 401 오류다 (Python `verify_access_token`).
pub async fn authenticate(
    state: &crate::state::AppState,
    token: &str,
) -> Result<AuthContext, crate::errors::AppError> {
    use crate::errors::AppError;
    let claims = decode_access_token(token, &state.settings.jwt_secret_key)
        .ok_or_else(AppError::invalid_token)?;
    let user_id: i64 = claims
        .subject
        .parse()
        .map_err(|_| AppError::invalid_token())?;
    let user = if state.use_mock_db() {
        state
            .mem
            .users
            .lock()
            .expect("잠금 오류")
            .get_by_id(user_id)
    } else {
        let pool = state.pool.clone().expect("SQL 풀이 있어야 한다");
        crate::repositories::users::SqlUsersRepository::new(pool)
            .get_by_id(user_id)
            .await
            .map_err(|_| AppError::internal())?
    };
    let Some(user) = user else {
        return Err(AppError::invalid_token());
    };
    if session_expired(
        claims.login_at,
        Utc::now(),
        state.settings.jwt_absolute_lifetime_hours,
    ) {
        return Err(AppError::session_expired());
    }
    let revoked = if state.use_mock_db() {
        state
            .mem
            .sessions
            .lock()
            .expect("잠금 오류")
            .is_revoked(&claims.sid)
    } else {
        let pool = state.pool.clone().expect("SQL 풀이 있어야 한다");
        crate::repositories::sessions::SqlSessionsRepository::new(pool)
            .is_revoked(&claims.sid)
            .await
            .map_err(|_| AppError::internal())?
    };
    if revoked {
        return Err(AppError::revoked_token());
    }
    // 발급 뒤 상태가 바뀌었으면(승인 취소·거절) 토큰도 무효다. 로그인 게이트와 이중 방어.
    if user.status != "approved" {
        return Err(AppError::invalid_token());
    }
    Ok(AuthContext {
        user: crate::schemas::auth::UserPublic {
            id: user.id,
            login_id: user.login_id,
            nickname: user.nickname,
            created_at: user.created_at,
        },
        sid: claims.sid,
        login_at: claims.login_at,
        is_admin: user.is_admin,
    })
}

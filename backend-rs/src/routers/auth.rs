//! 가입·로그인·내 정보·로그아웃·탈퇴. Python `routers/auth.py`의 대응이다.
//!
//! `/api/v1/auth/*`는 라우팅 차원에서 공개다. 대신 토큰이 필요한 3개
//! (내 정보·로그아웃·탈퇴)는 핸들러가 직접 Bearer를 검사해 401을 낸다
//! (Python `auth_context_dep`과 동일). 가입·로그인은 토큰 없이 돈다.

use axum::{
    extract::State,
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header::AUTHORIZATION},
    response::Json,
    routing::{get, post},
};
use serde_json::Value;
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::{self, AuthContext},
    errors::AppError,
    schemas::{
        auth::{
            LoginResponse, LogoutResponse, MeResponse, SignupResponse, WithdrawAccountResponse,
        },
        common::default_disclaimer,
    },
    services::{
        self,
        repos::{
            AnalysisPhotos, CareVisits, ChatHistory, Consents, DateMemos, Medications, Sessions,
            Users,
        },
    },
    state::AppState,
    validate as v,
};

/// 흔한 비밀번호 (유출 목록 상위). 길이와 별개로 가입·로그인을 막는다.
const COMMON_PASSWORDS: &[&str] = &[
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

/// 비밀번호 정책 (가입·로그인 공통). Python `_check_password_bytes`와 같다.
fn password_policy(field: &str, value: &str, input: Value) -> Option<Value> {
    if value.len() > 72 {
        return Some(value_error(
            field,
            input,
            "비밀번호는 72바이트 이하로 입력하세요.",
        ));
    }
    if value
        .chars()
        .any(|ch| (ch as u32) < 32 || (ch as u32) == 127)
    {
        return Some(value_error(
            field,
            input,
            "비밀번호에 제어문자를 쓸 수 없습니다.",
        ));
    }
    if COMMON_PASSWORDS.contains(&value.to_lowercase().as_str()) {
        return Some(value_error(
            field,
            input,
            "너무 흔한 비밀번호입니다. 다른 비밀번호를 사용하세요.",
        ));
    }
    None
}

fn value_error(field: &str, input: Value, message: &str) -> Value {
    serde_json::json!({
        "type": "value_error",
        "loc": ["body", field],
        "msg": format!("Value error, {message}"),
        "input": input,
        "ctx": {"error": message},
    })
}

/// 문자열 필드 한 개를 검사한다 (없음·형식·길이 순서, Pydantic과 동일).
fn check_str(body: &Value, field: &str, min: usize, max: usize) -> Vec<Value> {
    let mut out = Vec::new();
    let raw = body.get(field);
    let Some(text) = raw.and_then(|x| x.as_str()) else {
        if raw.is_none() {
            out.push(v::missing(
                v::bloc(field),
                v::redact_input(field, Value::Null),
            ));
        } else {
            out.push(serde_json::json!({
                "type": "string_type",
                "loc": ["body", field],
                "msg": "Input should be a valid string",
                "input": v::redact_input(field, raw.cloned().unwrap_or(Value::Null)),
            }));
        }
        return out;
    };
    let input = v::redact_input(field, Value::String(text.to_string()));
    if text.len() < min {
        out.push(v::string_too_short(v::bloc(field), input.clone(), min));
    } else if text.len() > max {
        out.push(v::string_too_long(v::bloc(field), input.clone(), max));
    } else if field == "password"
        && let Some(detail) = password_policy(field, text, input)
    {
        out.push(detail);
    }
    out
}

/// 가입 본문을 검사한다. 필드 순서대로 오류를 모은다 (Pydantic과 동일).
fn validate_signup(body: &Value) -> Result<(String, String, Option<String>), AppError> {
    let mut details = Vec::new();
    details.extend(check_str(body, "login_id", 3, 50));
    details.extend(check_str(body, "password", 8, 100));
    let nickname = match body.get("nickname") {
        None | Some(Value::Null) => None,
        Some(Value::String(nick)) => {
            if nick.len() > 50 {
                details.push(v::string_too_long(
                    v::bloc("nickname"),
                    Value::String(nick.clone()),
                    50,
                ));
            }
            Some(nick.clone())
        }
        Some(other) => {
            details.push(serde_json::json!({
                "type": "string_type",
                "loc": ["body", "nickname"],
                "msg": "Input should be a valid string",
                "input": other.clone(),
            }));
            None
        }
    };
    if let Some(err) = v::invalid_if_any(details) {
        return Err(err);
    }
    Ok((
        body["login_id"].as_str().expect("검사 통과").to_string(),
        body["password"].as_str().expect("검사 통과").to_string(),
        nickname,
    ))
}

/// 로그인 본문을 검사한다.
fn validate_login(body: &Value) -> Result<(String, String), AppError> {
    let mut details = Vec::new();
    details.extend(check_str(body, "login_id", 1, 50));
    details.extend(check_str(body, "password", 1, 100));
    if let Some(err) = v::invalid_if_any(details) {
        return Err(err);
    }
    Ok((
        body["login_id"].as_str().expect("검사 통과").to_string(),
        body["password"].as_str().expect("검사 통과").to_string(),
    ))
}

fn repos(
    state: &AppState,
) -> (
    Users,
    Sessions,
    Medications,
    CareVisits,
    DateMemos,
    Consents,
    ChatHistory,
    AnalysisPhotos,
) {
    if state.use_mock_db() {
        (
            Users::Mock(state.mem.users.clone()),
            Sessions::Mock(state.mem.sessions.clone()),
            Medications::Mock(state.mem.medications.clone()),
            CareVisits::Mock(state.mem.care_visits.clone()),
            DateMemos::Mock(state.mem.date_memos.clone()),
            Consents::Mock(state.mem.consents.clone()),
            ChatHistory::Mock(state.mem.chat_history.clone()),
            AnalysisPhotos::Mock(state.mem.analysis_photos.clone()),
        )
    } else {
        let pool = state.pool.clone().expect("SQL 풀이 있어야 한다");
        (
            Users::Sql(crate::repositories::users::SqlUsersRepository::new(
                pool.clone(),
            )),
            Sessions::Sql(crate::repositories::sessions::SqlSessionsRepository::new(
                pool.clone(),
            )),
            Medications::Sql(
                crate::repositories::medications::SqlMedicationsRepository::new(pool.clone()),
            ),
            CareVisits::Sql(
                crate::repositories::care_visits::SqlCareVisitsRepository::new(pool.clone()),
            ),
            DateMemos::Sql(
                crate::repositories::date_memos::SqlDateMemosRepository::new(pool.clone()),
            ),
            Consents::Sql(crate::repositories::consents::SqlConsentsRepository::new(
                pool.clone(),
            )),
            ChatHistory::Sql(
                crate::repositories::chat_history::SqlChatHistoryRepository::new(pool.clone()),
            ),
            AnalysisPhotos::Sql(
                crate::repositories::analysis_photos::SqlAnalysisPhotosRepository::new(pool),
            ),
        )
    }
}

/// 토큰이 필요한 auth 엔드포인트용. Bearer를 직접 검사한다.
async fn authed(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(AuthContext, HeaderMap), AppError> {
    let token = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| !t.is_empty())
        .ok_or_else(AppError::unauthorized)?;
    let ctx = auth::authenticate(state, token).await?;
    // 슬라이딩: 같은 세션으로 만료만 연장해 응답 헤더로 돌린다.
    let fresh = auth::create_access_token(
        &ctx.user.id.to_string(),
        &ctx.sid,
        &state.settings.jwt_secret_key,
        state.settings.jwt_expire_minutes,
        Some(ctx.login_at),
    );
    let mut map = HeaderMap::new();
    if let (Ok(name), Ok(value)) = (
        auth::REFRESHED_TOKEN_HEADER.parse::<HeaderName>(),
        fresh.parse::<HeaderValue>(),
    ) {
        map.insert(name, value);
    }
    Ok((ctx, map))
}

/// 가입. 201과 사용자 정보를 돌린다.
async fn signup(
    State(state): State<AppState>,
    crate::rate_limit::Ip(ip): crate::rate_limit::Ip,
    body: Json<Value>,
) -> Result<(StatusCode, Json<SignupResponse>), AppError> {
    state.rate_limiter.check("signup", &ip)?;
    let value: &Value = &body;
    let (login_id, password, nickname) = validate_signup(value)?;
    let (users, _, _, _, _, _, _, _) = repos(&state);
    services::auth::signup(&users, &login_id, &password, nickname).await?;
    Ok((
        StatusCode::CREATED,
        Json(SignupResponse {
            disclaimer: default_disclaimer(),
            message: "신청을 접수했습니다. 관리자 승인 후 로그인할 수 있습니다.".to_string(),
        }),
    ))
}

/// 로그인. 토큰과 사용자 정보를 돌린다.
async fn login(
    State(state): State<AppState>,
    crate::rate_limit::Ip(ip): crate::rate_limit::Ip,
    body: Json<Value>,
) -> Result<Json<LoginResponse>, AppError> {
    state.rate_limiter.check("login", &ip)?;
    let value: &Value = &body;
    let (login_id, password) = validate_login(value)?;
    let (users, _, _, _, _, _, _, _) = repos(&state);
    let (user, token) = services::auth::login(
        &users,
        &login_id,
        &password,
        &state.settings.jwt_secret_key,
        state.settings.jwt_expire_minutes,
    )
    .await?;
    let _ = user;
    Ok(Json(LoginResponse {
        disclaimer: default_disclaimer(),
        access_token: token,
        token_type: "bearer".to_string(),
    }))
}

/// 내 정보.
async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<(StatusCode, HeaderMap, Json<MeResponse>), AppError> {
    let (ctx, refresh) = authed(&state, &headers).await?;
    Ok((
        StatusCode::OK,
        refresh,
        Json(MeResponse {
            disclaimer: default_disclaimer(),
            user: ctx.user,
        }),
    ))
}

/// 로그아웃. 세션을 폐기한다.
async fn logout(
    State(state): State<AppState>,
    crate::rate_limit::Ip(ip): crate::rate_limit::Ip,
    headers: HeaderMap,
) -> Result<(StatusCode, HeaderMap, Json<LogoutResponse>), AppError> {
    state.rate_limiter.check("logout", &ip)?;
    let (ctx, refresh) = authed(&state, &headers).await?;
    let (_, sessions, _, _, _, _, _, _) = repos(&state);
    services::auth::logout(&sessions, &ctx.sid).await?;
    Ok((
        StatusCode::OK,
        refresh,
        Json(LogoutResponse {
            disclaimer: default_disclaimer(),
            message: "로그아웃했습니다.".to_string(),
        }),
    ))
}

/// 탈퇴. 계정과 저장된 모든 사용자 정보를 함께 지운다.
async fn withdraw(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<(StatusCode, HeaderMap, Json<WithdrawAccountResponse>), AppError> {
    let (ctx, refresh) = authed(&state, &headers).await?;
    let (users, sessions, meds, visits, memos, consents, chat, photos) = repos(&state);
    let counts = services::auth::withdraw_account(
        &users,
        &meds,
        &visits,
        &memos,
        &consents,
        &chat,
        &sessions,
        ctx.user.id,
        &ctx.sid,
        &photos,
    )
    .await?;
    Ok((StatusCode::OK, refresh, Json(counts)))
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/auth/signup", post(signup))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/me", get(me).delete(withdraw))
        .route("/api/v1/auth/logout", post(logout))
}

/// 문서용 라우터. 아직 빈 껍데기다 (응답 모양은 픽스처가 보장한다).
pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

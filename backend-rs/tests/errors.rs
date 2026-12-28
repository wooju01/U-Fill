//! 오류 계약 테스트. `parity/fixtures.json`의 `error_*` 픽스처와 실제 HTTP 응답을 비교한다.
//!
//! 직접 만든 `ErrorBody`가 아니라 미들웨어·직렬화를 거친 진짜 응답으로 맞춘다.
//! 비교 제외 규칙은 픽스처와 같다: `request_id`는 매번 바뀌므로 `<VOLATILE>`로 바꿔 비교한다.

mod common;

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::StatusCode,
    middleware,
    routing::get,
};
use tower::ServiceExt;
use ufill::{
    app::{fallback_404, protect, request_id_middleware},
    errors::AppError,
    repositories::users::UsersRepository,
    state::AppState,
};

async fn trigger_unauthorized() -> Result<&'static str, AppError> {
    Err(AppError::unauthorized())
}

async fn trigger_not_found() -> Result<&'static str, AppError> {
    Err(AppError::not_found())
}

async fn trigger_validation() -> Result<&'static str, AppError> {
    // 검증 본문 형식은 2단계(스키마 검증)에서 붙인다. 여기서는 키·코드·상태·메시지를 맞춘다.
    let details = common::fixture("error_validation")["response"]["details"].clone();
    Err(AppError::validation(details))
}

async fn trigger_login_failed() -> Result<&'static str, AppError> {
    // 로그인 판정은 4단계에서 붙인다. 여기서는 형식(코드·상태·메시지)만 맞춘다.
    Err(AppError::new(
        "INVALID_CREDENTIALS",
        "아이디 또는 비밀번호가 올바르지 않습니다.",
        401,
    ))
}

async fn ok_protected() -> &'static str {
    "ok"
}

fn test_app() -> (Router, String) {
    let state = common::mock_state();
    // 진짜 사용자와 토큰을 만든다. 미들웨어가 실제로 검증하므로
    // 토큰 검사가 켜진 보호 라우터도 그대로 둔다.
    let user = {
        let mut users = state.mem.users.lock().expect("잠금 오류");
        let id = users.next_id();
        users.add(ufill::schemas::auth::User {
            id,
            login_id: "hong".to_string(),
            password_hash: "해시".to_string(),
            nickname: None,
            created_at: chrono::Utc::now(),
            status: "approved".to_string(),
            is_admin: false,
        })
    };
    let token = ufill::auth::create_access_token(
        &user.id.to_string(),
        "sid-1",
        &state.settings.jwt_secret_key,
        60,
        None,
    );
    let app = Router::<AppState>::new()
        .route("/t/unauthorized", get(trigger_unauthorized))
        .route("/t/not-found", get(trigger_not_found))
        .route("/t/validation", get(trigger_validation))
        .route("/t/login-failed", get(trigger_login_failed))
        .merge(protect(
            Router::new().route("/t/protected", get(ok_protected)),
            &state,
        ))
        .fallback(fallback_404)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            request_id_middleware,
        ))
        .with_state(state);
    (app, format!("Bearer {token}"))
}

async fn fetch(
    app: Router,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, serde_json::Value, Option<String>) {
    let mut builder = Request::builder().uri(uri);
    if let Some(token) = token {
        builder = builder.header("authorization", token);
    }
    let res = app
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let header_id = res
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_string());
    let body = to_bytes(res.into_body(), 1024 * 64).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap(), header_id)
}

#[tokio::test]
async fn unauthorized_matches_fixture_over_http() {
    let (app, _) = test_app();
    let (status, body, header_id) = fetch(app, "/t/unauthorized", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        common::scrub_request_id(body),
        common::expected("error_unauthenticated")
    );
    assert!(header_id.is_some_and(|v| !v.is_empty()));
}

#[tokio::test]
async fn protected_route_requires_login() {
    // 토큰 없이 보호 라우터 → 401 픽스처와 동일.
    let (app, _) = test_app();
    let (status, body, _) = fetch(app, "/t/protected", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        common::scrub_request_id(body),
        common::expected("error_unauthenticated")
    );
    // 토큰 있으면 통과 ("ok" 일반 텍스트).
    let (app, token) = test_app();
    let res = app
        .oneshot(
            Request::builder()
                .uri("/t/protected")
                .header("authorization", token)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn not_found_matches_fixture_over_http() {
    let (app, token) = test_app();
    let (status, body, _) = fetch(app, "/t/not-found", Some(&token)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        common::scrub_request_id(body),
        common::expected("error_not_found")
    );
}

#[tokio::test]
async fn unknown_path_matches_fixture_over_http() {
    // 픽스처와 같은 조건: 로그인 뒤 없는 경로 → 404.
    let (app, token) = test_app();
    let (status, body, _) = fetch(app, "/api/v1/nonexistent", Some(&token)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        common::scrub_request_id(body),
        common::expected("error_not_found")
    );
}

#[tokio::test]
async fn unknown_path_without_token_is_404() {
    // 없는 경로는 인증 검사를 거치지 않는다 (Python과 동일).
    let (app, _) = test_app();
    let (status, body, _) = fetch(app, "/api/v1/nonexistent", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "NOT_FOUND");
}

#[tokio::test]
async fn validation_shape_matches_fixture_over_http() {
    let (app, token) = test_app();
    let (status, body, _) = fetch(app, "/t/validation", Some(&token)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let body = common::scrub_request_id(body);
    assert_eq!(body, common::expected("error_validation"));
}

#[tokio::test]
async fn login_failed_shape_matches_fixture_over_http() {
    let (app, token) = test_app();
    let (status, body, _) = fetch(app, "/t/login-failed", Some(&token)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        common::scrub_request_id(body),
        common::expected("error_login_failed")
    );
}

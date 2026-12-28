//! 인증 API 패리티 테스트. `parity/fixtures.json`의 `auth_*`와 실제 HTTP 응답을 비교한다.

mod common;

use axum::http::StatusCode;

use common::{call, expected, login_header, scrub_request_id};

/// 가입·로그인·내 정보가 픽스처와 같다.
#[tokio::test]
async fn auth_signup_login_me_match_fixtures() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let body = serde_json::json!({"login_id": "parity", "password": "비밀번호1234"});
    let (status, raw) = call(&app, "POST", "/api/v1/auth/signup", None, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(scrub_request_id(raw), expected("auth_signup"));

    // 가입 직후는 pending이라 로그인 전에 승인한다.
    common::approve_user(&state, "parity").await;
    let (status, raw) = call(
        &app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({"login_id": "parity", "password": "비밀번호1234"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(scrub_request_id(raw.clone()), expected("auth_login"));

    let token = format!("Bearer {}", raw["access_token"].as_str().unwrap());
    let (status, raw) = call(&app, "GET", "/api/v1/auth/me", Some(&token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(scrub_request_id(raw), expected("auth_me"));
}

/// 로그아웃·탈퇴가 픽스처와 같다.
#[tokio::test]
async fn auth_logout_withdraw_match_fixtures() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let token = login_header(&state, &app, "parity2").await;
    let (status, raw) = call(&app, "POST", "/api/v1/auth/logout", Some(&token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(scrub_request_id(raw), expected("auth_logout"));

    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let token = login_header(&state, &app, "parity2").await;
    let (status, raw) = call(&app, "DELETE", "/api/v1/auth/me", Some(&token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(scrub_request_id(raw), expected("auth_withdraw"));
}

/// 가입 검증 오류가 픽스처와 한 글자까지 같다.
#[tokio::test]
async fn auth_signup_validation_matches_fixture() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let (status, raw) = call(
        &app,
        "POST",
        "/api/v1/auth/signup",
        None,
        Some(serde_json::json!({"login_id": "x"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(scrub_request_id(raw), expected("error_validation"));
}

/// 토큰 없이 내 정보를 보면 401이다.
#[tokio::test]
async fn auth_me_without_token_is_unauthorized() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let (status, raw) = call(&app, "GET", "/api/v1/auth/me", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        scrub_request_id(raw)["code"],
        serde_json::json!("UNAUTHORIZED")
    );
}

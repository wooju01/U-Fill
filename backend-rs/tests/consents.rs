//! 동의 API 패리티 테스트. `parity/fixtures.json`의 `consents_*`와 비교한다.

mod common;

use axum::http::StatusCode;

use common::{call, expected, login_header, scrub_request_id};

/// 동의서 조회·동의·철회가 픽스처와 같다.
#[tokio::test]
async fn consents_flow_matches_fixtures() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let token = login_header(&state, &app, "parity2").await;

    let (status, raw) = call(
        &app,
        "GET",
        "/api/v1/consents/health_info",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(scrub_request_id(raw), expected("consents_health"));

    let (status, raw) = call(
        &app,
        "POST",
        "/api/v1/consents/health_info",
        Some(&token),
        Some(serde_json::json!({"version": "2026-12-16"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(scrub_request_id(raw), expected("consents_agree"));

    let (status, raw) = call(
        &app,
        "DELETE",
        "/api/v1/consents/health_info",
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(scrub_request_id(raw), expected("consents_withdraw"));
}

/// 옛날 버전에 동의하면 422다.
#[tokio::test]
async fn consents_stale_version_matches_fixture() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let token = login_header(&state, &app, "parity2").await;
    let (status, raw) = call(
        &app,
        "POST",
        "/api/v1/consents/health_info",
        Some(&token),
        Some(serde_json::json!({"version": "2026-12-14"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(scrub_request_id(raw), expected("consents_agree_stale"));
}

/// 토큰 없이 동의서를 보면 401이다.
#[tokio::test]
async fn consents_without_token_is_unauthorized() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let (status, raw) = call(&app, "GET", "/api/v1/consents/health_info", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        scrub_request_id(raw)["code"],
        serde_json::json!("UNAUTHORIZED")
    );
}

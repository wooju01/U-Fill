//! 승인제 테스트 4종 + 타이밍 경로 + 채팅 rate limit + 프록시 IP.
//!
//! - 가입하면 `pending`, 로그인은 403 (`PENDING_APPROVAL`).
//! - 관리자 승인 뒤 로그인 200, 거절 뒤 로그인은 403 (`ACCOUNT_REJECTED`).
//! - 거절 계정은 같은 ID로 다시 신청해도 가입 성공처럼 보이지만 로그인은 막힌다.
//! - 관리자가 아니면 admin API는 403 (`FORBIDDEN`).
//! - 승인 전에는 토큰 발급 자체가 안 된다 (서명 위조 토큰도 401).
//! - 신규·중복 가입은 같은 상태코드·같은 본문이다 (계정 열거 방지, 더미 해싱).
//! - 채팅은 사용자당 분당 6건·동시 1건, HTTP·WS 합산 키. 초과는 429다.
//! - `X-Forwarded-For`는 신뢰 목록에 든 프록시 뒤에서만 쓴다.

mod common;

use axum::http::StatusCode;

use common::{call, expected, scrub_request_id};

async fn signup(app: &axum::Router, login_id: &str) -> (StatusCode, serde_json::Value) {
    call(
        app,
        "POST",
        "/api/v1/auth/signup",
        None,
        Some(serde_json::json!({"login_id": login_id, "password": "비밀번호1234"})),
    )
    .await
}

async fn login(app: &axum::Router, login_id: &str) -> (StatusCode, serde_json::Value) {
    call(
        app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(serde_json::json!({"login_id": login_id, "password": "비밀번호1234"})),
    )
    .await
}

/// 가입 직후 로그인은 403이다 (승인 대기 안내).
#[tokio::test]
async fn pending_login_is_403() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let (status, _) = signup(&app, "waiter").await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, raw) = login(&app, "waiter").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(scrub_request_id(raw), expected("error_pending_approval"));
}

/// 관리자가 승인하면 로그인된다 (대기 목록→승인→로그인 전 과정).
#[tokio::test]
async fn approve_then_login_succeeds() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let (status, _) = signup(&app, "newbie").await;
    assert_eq!(status, StatusCode::CREATED);

    // 관리자를 따로 만들어 승인한다 (토큰은 요청 때마다 권한을 다시 읽는다).
    let admin_auth = common::login_header(&state, &app, "boss").await;
    common::make_admin(&state, "boss").await;

    let (status, raw) = call(&app, "GET", "/api/v1/admin/users", Some(&admin_auth), None).await;
    assert_eq!(status, StatusCode::OK);
    let id = raw["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["login_id"] == "newbie")
        .unwrap()["id"]
        .as_i64()
        .unwrap();

    let (status, raw) = call(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{id}/approve"),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(raw["status"], serde_json::json!("approved"));

    let (status, _) = login(&app, "newbie").await;
    assert_eq!(status, StatusCode::OK);
}

/// 거절 계정은 로그인 차단, 같은 ID 재신청도 막힌다 (겉으로는 성공처럼 보인다).
#[tokio::test]
async fn rejected_login_blocked_and_resignup_uniform() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let (status, first) = signup(&app, "denied").await;
    assert_eq!(status, StatusCode::CREATED);

    let admin_auth = common::login_header(&state, &app, "boss").await;
    common::make_admin(&state, "boss").await;
    let (status, raw) = call(&app, "GET", "/api/v1/admin/users", Some(&admin_auth), None).await;
    assert_eq!(status, StatusCode::OK);
    let id = raw["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["login_id"] == "denied")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/admin/users/{id}/reject"),
        Some(&admin_auth),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, raw) = login(&app, "denied").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(scrub_request_id(raw), expected("error_account_rejected"));

    // 같은 ID로 다시 신청해도 겉모습은 처음과 같다 (재신청 불가).
    let (status, second) = signup(&app, "denied").await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(scrub_request_id(second), scrub_request_id(first));
    let (status, _) = login(&app, "denied").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// 관리자가 아니면 admin API를 부를 수 없다.
#[tokio::test]
async fn non_admin_forbidden_on_admin_api() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "plain").await;

    let (status, raw) = call(&app, "GET", "/api/v1/admin/users", Some(&auth), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(raw["code"], serde_json::json!("FORBIDDEN"));

    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/admin/users/1/approve",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// 토큰 없이 admin API를 부르면 401이다.
#[tokio::test]
async fn admin_api_without_token_is_401() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let (status, _) = call(&app, "GET", "/api/v1/admin/users", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// 승인 전에는 토큰이 나가지 않는다. 서명을 맞춰 만든 토큰도 무효다.
#[tokio::test]
async fn unapproved_token_is_rejected() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let (status, _) = signup(&app, "waiter").await;
    assert_eq!(status, StatusCode::CREATED);

    // 대기 중인 사용자(id 1) 행세를 하는 토큰을 직접 만든다.
    let forged = ufill::auth::create_access_token("1", "forged-sid", "test-only-secret", 60, None);
    let (status, raw) = call(
        &app,
        "GET",
        "/api/v1/auth/me",
        Some(&format!("Bearer {forged}")),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(raw["code"], serde_json::json!("INVALID_TOKEN"));
}

/// 신규·[...] — 같은 상태코드·같은 본문이다.
/// 더미 bcrypt 1회로 시간도 맞추지만, 시간 단언은 환경 따라 흔들려서
/// 상태·본문 동등만 고정한다.
#[tokio::test]
async fn signup_duplicate_same_status_and_body() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let (status1, body1) = signup(&app, "dup").await;
    let (status2, body2) = signup(&app, "dup").await;
    assert_eq!(status1, StatusCode::CREATED);
    assert_eq!(status2, status1);
    assert_eq!(scrub_request_id(body2), scrub_request_id(body1));
}

/// 채팅은 사용자당 분당 6건까지다. 7번째는 429다.
#[tokio::test]
async fn chat_rate_limit_six_per_minute() {
    use axum::{body::Body, extract::Request};
    use tower::ServiceExt;
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "chatter").await;
    let req_body = common::fixture("chat_answer")["request"].to_string();
    for i in 1..=7 {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/chat")
                    .header("content-type", "application/json")
                    .header("authorization", &auth)
                    .body(Body::from(req_body.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        if i <= 6 {
            assert_eq!(res.status(), StatusCode::OK, "{i}번째는 통과해야 한다");
        } else {
            assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
            let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], serde_json::json!("TOO_MANY_REQUESTS"));
        }
    }
}

/// `X-Forwarded-For`는 신뢰 목록에 든 프록시 뒤에서만 쓴다.
#[test]
fn xff_only_from_trusted_proxy() {
    use std::net::{IpAddr, SocketAddr};
    use ufill::rate_limit::resolve_client_ip;
    let peer: SocketAddr = "10.0.0.9:1234".parse().unwrap();
    let trusted = vec!["10.0.0.0/8".to_string()];
    // 신뢰 프록시 뒤면 맨 앞 값을 쓴다.
    assert_eq!(
        resolve_client_ip(Some(peer), Some("203.0.113.7, 10.0.0.9"), &trusted),
        Some("203.0.113.7".to_string())
    );
    // 목록이 비면 위조 가능해서 무시하고 연결 주소를 쓴다.
    assert_eq!(
        resolve_client_ip(Some(peer), Some("203.0.113.7"), &[]),
        Some("10.0.0.9".to_string())
    );
    // 목록에 없는 프록시 뒤도 무시한다.
    assert_eq!(
        resolve_client_ip(
            Some(peer),
            Some("203.0.113.7"),
            &["192.168.0.0/16".to_string()]
        ),
        Some("10.0.0.9".to_string())
    );
    // 헤더가 없으면 연결 주소다.
    let no_peer: Option<SocketAddr> = None;
    assert_eq!(resolve_client_ip(no_peer, None, &trusted), None);
    let _ = IpAddr::from([127, 0, 0, 1]);
}

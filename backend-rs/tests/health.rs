//! health 게이트: 서버를 띄우지 않고 라우터를 직접 두드려 픽스처와 비교한다.

mod common;

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::StatusCode,
};
use tower::ServiceExt;
use ufill::app::build_router;

#[tokio::test]
async fn health_matches_fixture() {
    let app = build_router(common::mock_state());
    let res = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    // 요청 ID는 응답 헤더로 돌려준다.
    let request_id = res
        .headers()
        .get("x-request-id")
        .expect("x-request-id 헤더")
        .to_str()
        .unwrap()
        .to_string();
    assert!(!request_id.is_empty());
    let body = to_bytes(res.into_body(), 1024 * 64).await.unwrap();
    let actual: serde_json::Value = serde_json::from_slice(&body).unwrap();

    let want = common::fixture("health")["response"].clone();
    assert_eq!(actual, want);
}

/// B 묶음: 보안 헤더가 모든 응답에 붙는다 (Caddy 대신 백엔드가 직접).
#[tokio::test]
async fn security_headers_present() {
    let app = build_router(common::mock_state());
    let res = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let headers = res.headers();
    assert_eq!(
        headers.get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert_eq!(headers.get("x-frame-options").unwrap(), "DENY");
    assert_eq!(headers.get("referrer-policy").unwrap(), "no-referrer");
    // HSTS는 HTTPS 종단(Caddy) 몫이라 넣지 않는다.
    assert!(headers.get("strict-transport-security").is_none());
}

/// B 묶음: `/docs`는 기본(꺼짐)에서 404, 켜면 200이다.
#[tokio::test]
async fn docs_gated_by_flag() {
    let app = build_router(common::mock_state());
    let res = app
        .oneshot(Request::builder().uri("/docs").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let mut state = common::mock_state();
    state.settings.enable_docs = true;
    let app = build_router(state);
    // 켜면 `/docs/` 본문 200, `/openapi.json` 200이다 (`/docs`는 303으로 넘긴다).
    for uri in ["/docs/", "/openapi.json"] {
        let res = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{uri}");
    }
}

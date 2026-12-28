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

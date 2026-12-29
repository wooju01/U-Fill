//! 4단계 기타 API: 일정·요약·조합 경고가 픽스처와 맞는지 본다.

mod common;

use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn 일정_시간대별로_묶는다() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "parity").await;
    let want = common::fixture("schedule");
    let (status, body) = common::call(
        &app,
        "POST",
        "/api/v1/schedule",
        Some(&auth),
        Some(want["request"].clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, want["response"]);
}

#[tokio::test]
async fn 요약_빈목록이면_안내한줄() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "parity").await;
    let want = common::fixture("summary");
    let (status, body) = common::call(&app, "GET", "/api/v1/summary", Some(&auth), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, want["response"]);
}

#[tokio::test]
async fn 조합경고_mock_판정과_설명() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "parity").await;
    let want = common::fixture("interactions_mock");
    let (status, body) = common::call(
        &app,
        "POST",
        "/api/v1/interactions",
        Some(&auth),
        Some(want["request"].clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, want["response"]);
}

#[tokio::test]
async fn 조합경고_설명없이_판정만() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "parity").await;
    let (status, body) = common::call(
        &app,
        "POST",
        "/api/v1/interactions",
        Some(&auth),
        Some(json!({"drug_ids": [1, 2, 3, 4], "explain": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["contraindications"].as_array().unwrap().len(), 1);
    assert!(body["explanation"].as_str().unwrap().contains("상의"));
}

#[tokio::test]
async fn 조합경고_약하나면_422() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "parity").await;
    let (status, body) = common::call(
        &app,
        "POST",
        "/api/v1/interactions",
        Some(&auth),
        Some(json!({"drug_ids": [1]})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let body = common::scrub_request_id(body);
    assert_eq!(body["code"], "VALIDATION_ERROR");
    assert_eq!(
        body["details"],
        json!([{
            "type": "too_short",
            "loc": ["body", "drug_ids"],
            "msg": "List should have at least 2 items after validation, not 1",
            "input": [1],
            "ctx": {"field_type": "List", "min_length": 2, "actual_length": 1},
        }])
    );
}

#[tokio::test]
async fn 조합경고_스물한개면_422() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "parity").await;
    let ids: Vec<i64> = (1..=21).collect();
    let (status, body) = common::call(
        &app,
        "POST",
        "/api/v1/interactions",
        Some(&auth),
        Some(json!({"drug_ids": ids})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let body = common::scrub_request_id(body);
    assert_eq!(body["code"], "VALIDATION_ERROR");
    assert_eq!(body["details"][0]["type"], "too_long");
    assert_eq!(
        body["details"][0]["msg"],
        "List should have at most 20 items after validation, not 21"
    );
}

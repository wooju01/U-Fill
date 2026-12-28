//! 약 정보 조회 4단계 테스트. `parity/fixtures.json`의 `drugs_*`·
//! `supplements_*`·`foods*`·`plant*` 픽스처와 실제 HTTP 응답을 비교한다.
//!
//! `test_app`(실제 라우터)에 로그인해 호출하고 상태·본문을 비교한다.

mod common;

use axum::http::StatusCode;

use common::{call, fixture, login_header, scrub_request_id};

/// 픽스처 하나를 실제 앱에 그대로 때려 비교한다.
/// 변동값(`request_id`·약 상세 `updated_at`)은 픽스처 표기대로 가린다.
async fn check_fixture(name: &str) {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = login_header(&state, &app, "hong").await;
    let f = fixture(name);
    let method = f["method"].as_str().expect("method가 있어야 한다");
    let path = f["path"].as_str().expect("path가 있어야 한다");
    let body = match &f["request"] {
        serde_json::Value::Null => None,
        other => Some(other.clone()),
    };
    let (status, actual) = call(&app, method, path, Some(&auth), body).await;
    assert_eq!(
        status.as_u16(),
        f["status"].as_u64().expect("status가 있어야 한다") as u16,
        "{name} 상태 코드"
    );
    let mut actual = scrub_request_id(actual);
    let mut want = scrub_request_id(f["response"].clone());
    for side in [&mut actual, &mut want] {
        if let Some(item) = side.get_mut("item")
            && item.get("updated_at").is_some()
        {
            item["updated_at"] = serde_json::Value::String("<VOLATILE>".to_string());
        }
    }
    assert_eq!(actual, want, "{name} 응답");
}

#[tokio::test]
async fn 사람약_목록이_픽스처와_같다() {
    check_fixture("drugs_human_list").await;
}

#[tokio::test]
async fn 동물약_목록이_픽스처와_같다() {
    check_fixture("drugs_animal_list").await;
}

#[tokio::test]
async fn 건강기능식품_목록이_픽스처와_같다() {
    check_fixture("supplements_list").await;
}

#[tokio::test]
async fn 건강기능식품_검색이_픽스처와_같다() {
    check_fixture("supplements_search").await;
}

#[tokio::test]
async fn 사람약_번호찾기가_픽스처와_같다() {
    check_fixture("drugs_human_ids").await;
}

#[tokio::test]
async fn 사람약_번호찾기_빈목록은_422다() {
    check_fixture("drugs_human_ids_422").await;
}

#[tokio::test]
async fn 사람약_이름풀이가_픽스처와_같다() {
    check_fixture("drugs_human_resolve").await;
}

#[tokio::test]
async fn 사람약_상세가_픽스처와_같다() {
    check_fixture("drugs_human_detail").await;
}

#[tokio::test]
async fn 동물약_상세가_픽스처와_같다() {
    check_fixture("drugs_animal_detail").await;
}

#[tokio::test]
async fn 건강기능식품_상세가_픽스처와_같다() {
    check_fixture("supplements_detail").await;
}

#[tokio::test]
async fn 사람약_병용금기는_501이다() {
    check_fixture("drugs_human_combo").await;
}

#[tokio::test]
async fn 음식주의가_픽스처와_같다() {
    check_fixture("foods_empty").await;
}

#[tokio::test]
async fn 식물약은_501이다() {
    check_fixture("plant_disabled").await;
}

#[tokio::test]
async fn 사람약_없는_번호는_404다() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = login_header(&state, &app, "hong").await;
    let (status, body) = call(&app, "GET", "/api/v1/drugs/human/9999", Some(&auth), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "NOT_FOUND");
    assert_eq!(body["message"], "약을 찾을 수 없습니다: 9999");
}

#[tokio::test]
async fn 풀리지_않는_이름은_id_없이_돌아온다() {
    // 4단계는 이름 정확 일치만 풀고 공공 API를 부르지 않는다.
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = login_header(&state, &app, "hong").await;
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/drugs/human/resolve",
        Some(&auth),
        Some(serde_json::json!({"name": "없는약zzzz"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["id"].is_null());
    assert_eq!(body["fetched"], false);
}

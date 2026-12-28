//! 통합 테스트 공용: mock 설정과 픽스처 읽기.

use std::collections::HashMap;

use ufill::{config::Settings, state::AppState};

/// 전부 mock 켠 최소 설정 (Python `conftest.py`와 같은 조건).
pub fn mock_vars() -> HashMap<String, String> {
    [
        (
            "DATABASE_URL",
            "postgresql+psycopg://test:test@localhost:5432/test",
        ),
        ("LLM_BASE_URL", "http://localhost:8080/v1"),
        ("JWT_SECRET_KEY", "test-only-secret"),
        ("EMBEDDING_DIM", "8"),
        ("REQUEST_TIMEOUT_SECONDS", "1"),
        ("MOCK_LLM", "true"),
        ("MOCK_EMBEDDING", "true"),
        ("MOCK_DRUG_DB", "true"),
        ("MOCK_WEB", "true"),
        ("MOCK_OCR", "true"),
        ("MOCK_PHARMACY", "true"),
        // 영업 판정 고정 시각 (화요일 낮 12시, 예시 약국·병원 전부 영업 중).
        // 낮·밤 어느 때 돌려도 근처약국·근처병원 픽스처와 같은 결과가 나온다.
        ("MOCK_NOW", "2026-12-22T12:00"),
        ("MOCK_VISION", "true"),
        ("USE_MOCK_DB", "true"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

pub fn mock_state() -> AppState {
    AppState::new_mock(Settings::from_map(&mock_vars(), false).unwrap())
}

/// 테스트용 승인. 가입(`pending`)한 계정을 `approved`로 바꾼다.
pub async fn approve_user(state: &AppState, login_id: &str) {
    use ufill::repositories::users::UsersRepository;
    let mut users = state.mem.users.lock().expect("잠금 오류");
    let user = users
        .get_by_login_id(login_id)
        .unwrap_or_else(|| panic!("가입되지 않은 아이디: {login_id}"));
    assert!(users.set_status(user.id, "approved"), "승인 실패");
}

/// 테스트용 관리자 지정 (승인 + 플래그).
pub async fn make_admin(state: &AppState, login_id: &str) {
    use ufill::repositories::users::UsersRepository;
    let mut users = state.mem.users.lock().expect("잠금 오류");
    let user = users
        .get_by_login_id(login_id)
        .unwrap_or_else(|| panic!("가입되지 않은 아이디: {login_id}"));
    assert!(users.set_status(user.id, "approved"), "승인 실패");
    assert!(users.set_admin(user.id, true), "관리자 지정 실패");
}

/// mock 앱. `build_router`로 실제 라우터를 올려 픽스처와 비교한다.
#[allow(dead_code)]
pub fn test_app() -> axum::Router {
    ufill::app::build_router(mock_state())
}

/// 가입·승인·로그인해서 Bearer 헤더를 만든다. 매번 새 앱 상태라 id는 1부터다.
/// 가입은 `pending`이라 테스트에서 승인한 뒤 로그인한다.
#[allow(dead_code)]
pub async fn login_header(
    state: &AppState,
    app: &axum::Router,
    login_id: &str,
) -> String {
    use axum::{
        body::{Body, to_bytes},
        extract::Request,
    };
    use tower::ServiceExt;
    let body = serde_json::json!({"login_id": login_id, "password": "비밀번호1234"}).to_string();
    let signup = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/signup")
        .header("content-type", "application/json")
        .body(Body::from(body.clone()))
        .unwrap();
    let res = app.clone().oneshot(signup).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::CREATED);
    approve_user(state, login_id).await;
    let login = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(login).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    let bytes = to_bytes(res.into_body(), 1024 * 64).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    format!("Bearer {}", value["access_token"].as_str().unwrap())
}

/// 요청을 보내고 (상태, 본문)을 돌려준다. 본문의 `request_id`는 그대로 둔다.
#[allow(dead_code)]
pub async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    auth: Option<&str>,
    body: Option<serde_json::Value>,
) -> (axum::http::StatusCode, serde_json::Value) {
    use axum::{body::Body, extract::Request};
    use tower::ServiceExt;
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = auth {
        builder = builder.header("authorization", token);
    }
    let req_body = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let res = app
        .clone()
        .oneshot(builder.body(req_body).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 256)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/// `parity/fixtures.json`에서 이름으로 픽스처를 꺼낸다.
pub fn fixture(name: &str) -> serde_json::Value {
    let raw = std::fs::read_to_string("../backend-rs/parity/fixtures.json")
        .or_else(|_| std::fs::read_to_string("backend-rs/parity/fixtures.json"))
        .expect("fixtures.json이 있어야 한다 (0단계 산출물)");
    let all: serde_json::Value = serde_json::from_str(&raw).unwrap();
    all.as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .unwrap_or_else(|| panic!("픽스처 {name}이 없다"))
        .clone()
}

/// 응답 본문을 픽스처와 비교할 수 있게 다듬는다.
/// `request_id`는 비교에서 뺀다 (성공 응답에는 없고 오류 응답에만 있다).
/// 시각·토큰 값은 재귀적으로 `<VOLATILE>`로 바꾼다 (0단계 제외 규칙).
/// (health 테스트 바이너리에서는 쓰지 않는다.)
#[allow(dead_code)]
pub fn scrub_request_id(mut body: serde_json::Value) -> serde_json::Value {
    if let Some(obj) = body.as_object_mut() {
        obj.remove("request_id");
    }
    scrub_volatile(&mut body);
    body
}

/// 시각·토큰 키를 재귀적으로 `<VOLATILE>`로 바꾼다.
fn scrub_volatile(body: &mut serde_json::Value) {
    match body {
        serde_json::Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                if matches!(
                    key.as_str(),
                    "created_at"
                        | "agreed_at"
                        | "updated_at"
                        | "fetched_at"
                        | "access_token"
                        | "job_id"
                ) {
                    *value = "<VOLATILE>".into();
                } else {
                    scrub_volatile(value);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                scrub_volatile(item);
            }
        }
        _ => {}
    }
}

/// 픽스처 응답을 비교 가능한 형태로 다듬는다. 실제 응답과 똑같이
/// `request_id`를 빼고 변동값을 가린다 (성공 응답엔 없고 오류 응답엔 있다).
#[allow(dead_code)]
pub fn expected(name: &str) -> serde_json::Value {
    scrub_request_id(fixture(name)["response"].clone())
}

/// 날짜 범위 응답은 오늘 기준으로 매일 바뀐다. 픽스처 비교 전에 고정값으로 바꾼다.
/// (Python·Rust 모두 "오늘-29일~오늘"로 계산하므로, 값 자체가 아니라 규칙을 믿는다.)
#[allow(dead_code)]
pub fn scrub_dates(mut body: serde_json::Value, today: &str, first: &str) -> serde_json::Value {
    if let Some(obj) = body.as_object_mut() {
        for (key, fixed) in [("last_date", today), ("first_date", first)] {
            if obj.contains_key(key) {
                obj.insert(key.to_string(), fixed.into());
            }
        }
    }
    body
}

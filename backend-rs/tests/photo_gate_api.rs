//! 사진 동시 상한 배선: 5개 입구가 같은 문을 지나가는지 실제 HTTP로 확인한다.
//!
//! 자리를 테스트에서 미리 잡아 두면(확정적, 시간 맞추기 없음) 사진 5종이
//! 429 `PHOTO_BUSY`로 돌아오고, 자리를 놓으면 다시 200이다.

mod common;

use axum::{body::Body, extract::Request};
use tower::ServiceExt;

/// 흰 100x100 PNG (`photo_api.rs`와 같은 바이트).
const PNG: [u8; 287] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 100, 0, 0, 0, 100, 8, 2,
    0, 0, 0, 255, 128, 2, 3, 0, 0, 0, 230, 73, 68, 65, 84, 120, 156, 237, 210, 177, 17, 0, 32, 12,
    3, 49, 96, 255, 157, 195, 10, 249, 94, 170, 93, 253, 249, 206, 204, 97, 231, 45, 119, 136, 213,
    120, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 214, 217, 251, 207, 241, 3, 197, 177, 156, 151, 206, 0, 0, 0, 0, 73, 69, 78, 68, 174,
    66, 96, 130,
];

/// 자리 1개·대기 0개인 상태. 테스트가 자리를 쥐면 사진 요청은 전부 429다.
fn gated_state() -> ufill::state::AppState {
    let mut vars = common::mock_vars();
    vars.insert("PHOTO_MAX_CONCURRENT".to_string(), "1".to_string());
    vars.insert("PHOTO_QUEUE_MAX".to_string(), "0".to_string());
    let settings = ufill::config::Settings::from_map(&vars, false).unwrap();
    assert_eq!(settings.photo_max_concurrent, 1);
    assert_eq!(settings.photo_queue_max, 0);
    let state = ufill::state::AppState::new_mock(settings);
    // 시작값 4가 상한 1로 평탄화된다.
    assert_eq!(state.photo_gate.current_limit(), 1);
    state
}

/// 로그인 + 건강정보 동의 헤더 (채팅 사진·봉투 분석은 동의가 있어야 한다).
async fn agreed_header(state: &ufill::state::AppState, app: &axum::Router) -> String {
    let auth = common::login_header(state, app, "gate").await;
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/consents/health_info")
        .header("authorization", &auth)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"version": "2026-12-29"}"#))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    auth
}

/// 사진 파일 한 장 + 글자 칸들의 multipart 본문.
fn multipart_body(boundary: &str, file_name: &str, texts: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{file_name}\"; filename=\"p.png\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .as_bytes(),
    );
    out.extend_from_slice(&PNG);
    out.extend_from_slice(b"\r\n");
    for (name, value) in texts {
        out.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

async fn post_raw(
    app: &axum::Router,
    uri: &str,
    auth: Option<&str>,
    content_type: &str,
    body: Vec<u8>,
) -> (axum::http::StatusCode, serde_json::Value) {
    let mut builder = Request::builder().method("POST").uri(uri);
    if let Some(auth) = auth {
        builder = builder.header("authorization", auth);
    }
    let req = builder
        .header("content-type", content_type)
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON이어야 한다");
    (status, body)
}

async fn post_photo(
    app: &axum::Router,
    uri: &str,
    auth: &str,
    file_name: &str,
    texts: &[(&str, &str)],
) -> (axum::http::StatusCode, serde_json::Value) {
    let boundary = "gate-boundary";
    post_raw(
        app,
        uri,
        Some(auth),
        &format!("multipart/form-data; boundary={boundary}"),
        multipart_body(boundary, file_name, texts),
    )
    .await
}

/// 자리 1개를 쥐면 사진 5종이 전부 429 `PHOTO_BUSY`다.
#[tokio::test]
async fn all_photo_entries_share_one_gate() {
    let state = gated_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let _held = state.photo_gate.enter().await.expect("유일한 자리");
    assert_eq!(state.photo_gate.available(), 0);
    let calls = [
        (
            "/api/v1/chat/photo",
            "image",
            vec![("question", "이 약 뭐야?")],
        ),
        ("/api/v1/ocr/envelope", "image", vec![]),
        ("/api/v1/ocr/envelope/stream", "image", vec![]),
        ("/api/v1/pills/look", "front", vec![]),
        ("/api/v1/pills/imprint", "front", vec![]),
    ];
    for (uri, file_name, texts) in calls {
        let (status, body) = post_photo(&app, uri, &auth, file_name, &texts).await;
        assert_eq!(status, axum::http::StatusCode::TOO_MANY_REQUESTS, "{uri}");
        assert_eq!(body["code"], "PHOTO_BUSY", "{uri}");
        assert!(
            body["message"].as_str().is_some_and(|m| !m.is_empty()),
            "{uri} 메시지가 있어야 한다"
        );
    }
}

/// 자리를 놓으면 사진 요청이 다시 200이다 (반납 확인).
#[tokio::test]
async fn released_permit_serves_again() {
    let state = gated_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    {
        let _held = state.photo_gate.enter().await.expect("유일한 자리");
        let (status, _) = post_photo(
            &app,
            "/api/v1/chat/photo",
            &auth,
            "image",
            &[("question", "이 약 뭐야?")],
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::TOO_MANY_REQUESTS);
    }
    assert_eq!(state.photo_gate.available(), 1, "자리가 돌아온다");
    let (status, body) = post_photo(
        &app,
        "/api/v1/chat/photo",
        &auth,
        "image",
        &[("question", "이 약 뭐야?")],
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(body.get("drugs").is_some(), "채팅 사진 응답 모양");
}

/// 문이 꽉 찼으면 로그인 전에도 429다 (인증·DB를 쓰기 전에 줄을 세운다).
#[tokio::test]
async fn gate_runs_before_auth() {
    let state = gated_state();
    let app = ufill::app::build_router(state.clone());
    let _held = state.photo_gate.enter().await.expect("유일한 자리");
    let boundary = "gate-boundary";
    let (status, body) = post_raw(
        &app,
        "/api/v1/chat/photo",
        None,
        &format!("multipart/form-data; boundary={boundary}"),
        multipart_body(boundary, "image", &[]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["code"], "PHOTO_BUSY");
}

/// 적응 문 상태. 시작 2·최대 8, 4xx 연타·성공 상승을 본다.
fn adaptive_state() -> ufill::state::AppState {
    let mut vars = common::mock_vars();
    vars.insert("PHOTO_INITIAL_CONCURRENT".to_string(), "2".to_string());
    let settings = ufill::config::Settings::from_map(&vars, false).unwrap();
    let state = ufill::state::AppState::new_mock(settings);
    assert_eq!(state.photo_gate.current_limit(), 2);
    state
}

/// 4xx 연타에 상한이 내려가지 않고, 성공에는 오른다 (게이트 시뮬레이션).
#[tokio::test]
async fn bad_requests_leave_limit_alone() {
    let state = adaptive_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    // 성공 4건에 +1 (표본이 들어간다).
    for _ in 0..4 {
        let (status, _) = post_photo(&app, "/api/v1/ocr/envelope", &auth, "image", &[]).await;
        assert_eq!(status, axum::http::StatusCode::OK);
    }
    assert_eq!(state.photo_gate.current_limit(), 3);
    // 그림이 아닌 파일 8연타(400): 전부 400으로 돌아오고 상한은 그대로다.
    let boundary = "gate-boundary";
    let mut bad = Vec::new();
    bad.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"x.txt\"\r\nContent-Type: text/plain\r\n\r\nnot-an-image\r\n--{boundary}--\r\n"
        )
        .as_bytes(),
    );
    for _ in 0..8 {
        let (status, body) = post_raw(
            &app,
            "/api/v1/ocr/envelope",
            Some(&auth),
            &format!("multipart/form-data; boundary={boundary}"),
            bad.clone(),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::BAD_REQUEST, "{body}");
    }
    assert_eq!(
        state.photo_gate.current_limit(),
        3,
        "4xx 연타에 상한이 내려가면 안 된다"
    );
    assert_eq!(state.photo_gate.inflight(), 0, "자리가 남으면 안 된다");
}

#[test]
fn initial_computed_from_cores_when_unset() {
    // 시작 상한을 안 적으면 코어 수로 계산한다 (이 기기 16스레드면 4).
    let vars = common::mock_vars();
    let settings = ufill::config::Settings::from_map(&vars, false).unwrap();
    assert_eq!(settings.photo_initial_concurrent, None);
    let gate = ufill::photo_gate::PhotoGate::from_settings(&settings);
    let cores = std::thread::available_parallelism().unwrap().get();
    assert_eq!(
        gate.current_limit(),
        ufill::photo_gate::computed_initial(cores)
    );
    assert!((1..=8).contains(&gate.current_limit()));
}

#[test]
fn initial_env_overrides_computed() {
    // 직접 적으면 계산보다 우선하고, 범위를 벗어나면 자른다.
    let mut vars = common::mock_vars();
    vars.insert("PHOTO_INITIAL_CONCURRENT".to_string(), "6".to_string());
    let settings = ufill::config::Settings::from_map(&vars, false).unwrap();
    let gate = ufill::photo_gate::PhotoGate::from_settings(&settings);
    assert_eq!(gate.current_limit(), 6);

    vars.insert("PHOTO_INITIAL_CONCURRENT".to_string(), "99".to_string());
    let settings = ufill::config::Settings::from_map(&vars, false).unwrap();
    let gate = ufill::photo_gate::PhotoGate::from_settings(&settings);
    assert_eq!(gate.current_limit(), 8, "최대 8로 자른다");
}

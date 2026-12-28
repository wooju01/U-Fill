//! 실서버 검증 (로컬 llama-server 필요, 평소에는 돌리지 않는다).
//!
//! `cargo test --test live_verify -- --ignored`로만 실행한다.
//! `http://localhost:8080`에 llama.cpp 라우터가 떠 있고,
//! `medgemma2`·`qwen-vl`·`bge-m3` 프리셋을 불러올 수 있어야 한다.
//! GPU 없이 돌리면 의미가 없으니, 실행 전에 오프로드·속도를 확인한다.

mod common;

use std::collections::HashMap;

use axum::{body::Body, extract::Request};
use tower::ServiceExt;

/// 실서버용 설정: LLM·임베딩·비전만 실제로, 나머지는 예시(mock).
/// `LIVE_LLM_URL`이 있으면 그 주소를 쓴다 (기본 `http://localhost:8080/v1`).
fn live_vars() -> HashMap<String, String> {
    let base =
        std::env::var("LIVE_LLM_URL").unwrap_or("http://localhost:8080/v1".to_string());
    let vision = std::env::var("LIVE_VISION_MODEL").unwrap_or("qwen-vl".to_string());
    [
        (
            "DATABASE_URL".to_string(),
            "postgresql+psycopg://test:test@localhost:5432/test".to_string(),
        ),
        ("LLM_BASE_URL".to_string(), base),
        ("VISION_MODEL".to_string(), vision),
        ("JWT_SECRET_KEY".to_string(), "test-only-secret".to_string()),
        ("EMBEDDING_DIM".to_string(), "1024".to_string()),
        ("REQUEST_TIMEOUT_SECONDS".to_string(), "600".to_string()),
        ("MOCK_LLM".to_string(), "false".to_string()),
        ("MOCK_EMBEDDING".to_string(), "false".to_string()),
        ("MOCK_DRUG_DB".to_string(), "true".to_string()),
        ("MOCK_WEB".to_string(), "true".to_string()),
        ("MOCK_OCR".to_string(), "true".to_string()),
        ("MOCK_PHARMACY".to_string(), "true".to_string()),
        ("MOCK_VISION".to_string(), "false".to_string()),
        ("USE_MOCK_DB".to_string(), "true".to_string()),
    ]
    .into_iter()
    .collect()
}

fn live_state() -> ufill::state::AppState {
    ufill::state::AppState::new_mock(
        ufill::config::Settings::from_map(&live_vars(), true).unwrap(),
    )
}

async fn body_json(app: &axum::Router, req: Request) -> (axum::http::StatusCode, serde_json::Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    (status, serde_json::from_str(&text).unwrap_or(serde_json::Value::Null))
}

/// C방식 증상 질문 1건: 실모델 답이 200과 빈 답이 아닌지로만 본다.
#[tokio::test]
#[ignore]
async fn live_채팅_증상질문() {
    let state = live_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "livechat").await;
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/chat")
        .header("content-type", "application/json")
        .header("authorization", auth)
        .body(Body::from(
            r#"{"messages": [{"role": "user", "content": "머리가 아픈데 무슨 약을 먹어야 해?"}]}"#,
        ))
        .unwrap();
    let (status, body) = body_json(&app, req).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let answer = body["reply"].as_str().unwrap_or("");
    assert!(!answer.is_empty(), "실모델 답이 비어 있음: {body}");
}

/// 흰 100x100 PNG (합성 입력, 7단계 방침: OCR·비전 입력 동등성 검증용).
const PNG: [u8; 287] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13,
    73, 72, 68, 82, 0, 0, 0, 100, 0, 0, 0, 100,
    8, 2, 0, 0, 0, 255, 128, 2, 3, 0, 0, 0,
    230, 73, 68, 65, 84, 120, 156, 237, 210, 177, 17, 0,
    32, 12, 3, 49, 96, 255, 157, 195, 10, 249, 94, 170,
    93, 253, 249, 206, 204, 97, 231, 45, 119, 136, 213, 120,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    214, 217, 251, 207, 241, 3, 197, 177, 156, 151, 206, 0,
    0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn multipart_file(boundary: &str, filename: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    out.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"front\"; filename=\"{filename}\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .as_bytes(),
    );
    out.extend_from_slice(&PNG);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
}

/// 알약 3단계 실사진(합성) 1건: 겉모습→각인→후보가 실비전 서버로 도는지 본다.
#[tokio::test]
#[ignore]
async fn live_알약_3단계() {
    let state = live_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "livepill").await;
    // 사진 분석은 건강정보 동의가 있어야 한다.
    let consent = Request::builder()
        .method("POST")
        .uri("/api/v1/consents/health_info")
        .header("authorization", &auth)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"version": "2026-12-16"}"#))
        .unwrap();
    let (status, body) = body_json(&app, consent).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    let boundary = "live-boundary";
    for uri in ["/api/v1/pills/look", "/api/v1/pills/imprint"] {
        let req = Request::builder()
            .method("POST")
            .uri(uri)
            .header("authorization", &auth)
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(multipart_file(boundary, "front.png")))
            .unwrap();
        let (status, body) = body_json(&app, req).await;
        assert_eq!(status, axum::http::StatusCode::OK, "{uri}: {body}");
    }

    // ③ 후보: AI 없이 낱알식별 정보로 찾는다.
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/pills/candidates")
        .header("authorization", &auth)
        .header("content-type", "application/json")
        .body(Body::from(
            r#"{"front": {"shape": "원형", "color": "흰색", "line": "-", "form": "정제"}}"#,
        ))
        .unwrap();
    let (status, body) = body_json(&app, req).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
}

/// watch 실기동: 떠 있는 실서버(8080)를 Rust가 살았다고 보고,
/// 시작이 "이미 떠 있음"으로 끝나며 아무것도 새로 띄우지 않는지 본다.
#[tokio::test]
#[ignore]
async fn live_watch_실기동() {
    let dir = std::env::temp_dir().join(format!("ufill-live-watch-{}", std::process::id()));
    let paths = ufill::llm_server::paths(&dir);
    assert!(ufill::llm_server::is_healthy("http://localhost:8080").await);
    assert_eq!(ufill::llm_server::running_pid(&paths), None);
    let state = live_state();
    let msg = ufill::llm_server::start_server(&state.settings, &paths).await;
    assert_eq!(msg, "이미 떠 있음", "실서버를 건드리지 않아야 한다: {msg}");
    let _ = std::fs::remove_dir_all(&dir);
}

//! 8-1 채팅 HTTP 패리티: mock LLM으로 Python과 같은 응답을 내는지 본다.
//!
//! 픽스처(`chat_models`·`chat_answer`·`chat_stream`)는 Python mock 설정으로
//! 캡처한 그대로다. 매번 바뀌는 값(`chat_id`·생각 시간)은 비교에서 뺀다.
//! Python 테스트처럼 규칙 스위치는 끈다 (`LOOSE_RULES=false`).

mod common;

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::StatusCode,
};
use tower::ServiceExt;
use ufill::services::chat_tools::set_loose_rules;

/// 변동값을 `<VOLATILE>`로 바꾼다. `chat_id`(uuid7 난수)와
/// `seconds`(생각 시간, reasoning 블록만)는 매번 다르다.
fn scrub(mut body: serde_json::Value) -> serde_json::Value {
    match &mut body {
        serde_json::Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                if key == "chat_id" || key == "seconds" {
                    *value = "<VOLATILE>".into();
                } else {
                    scrub_in_place(value);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                scrub_in_place(item);
            }
        }
        _ => {}
    }
    body
}

fn scrub_in_place(body: &mut serde_json::Value) {
    *body = scrub(body.take());
}

fn strict() {
    // Python `tests/conftest.py`의 autouse와 같이 푼 규칙을 끈다.
    set_loose_rules(false);
}

async fn body_text(res: axum::response::Response) -> (StatusCode, String) {
    let status = res.status();
    let bytes = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn chat_models_matches_fixture() {
    strict();
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    // 모델 목록도 로그인이 필요하다 (전역 로그인 확인 안에 있다).
    let auth = common::login_header(&state, &app, "testuser").await;
    let (status, text) = body_text(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/chat/models")
                    .header("authorization", auth)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let actual: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual, common::fixture("chat_models")["response"]);
}

#[tokio::test]
async fn chat_answer_matches_fixture() {
    strict();
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "testuser").await;
    let req = common::fixture("chat_answer")["request"].clone();
    let (status, text) = body_text(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/chat")
                    .header("content-type", "application/json")
                    .header("authorization", auth)
                    .body(Body::from(req.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let actual: serde_json::Value = serde_json::from_str(&text).unwrap();
    let want = common::fixture("chat_answer")["response"].clone();
    assert_eq!(scrub(actual), scrub(want));
}

#[tokio::test]
async fn chat_stream_matches_fixture() {
    strict();
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "testuser").await;
    let req = common::fixture("chat_stream")["request"].clone();
    let (status, text) = body_text(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/chat/stream")
                    .header("content-type", "application/json")
                    .header("authorization", auth)
                    .body(Body::from(req.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let lines: Vec<serde_json::Value> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut v: serde_json::Value = serde_json::from_str(line).unwrap();
            v = scrub(v);
            v
        })
        .collect();
    let want: Vec<serde_json::Value> = common::fixture("chat_stream")["response"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| scrub(v.clone()))
        .collect();
    assert_eq!(lines, want);
}

/// 검증 실패 모양이 Pydantic과 같은지 본다 (대표 3종: 없음·마지막 말·역할).
#[tokio::test]
async fn chat_validation_matches_python() {
    strict();
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "testuser").await;
    let cases = [
        (
            serde_json::json!({}),
            serde_json::json!([{
                "type": "missing",
                "loc": ["body", "messages"],
                "msg": "Field required",
                "input": {},
            }]),
        ),
        (
            serde_json::json!({"messages": [
                {"role": "user", "content": "a"},
                {"role": "assistant", "content": "b"},
            ]}),
            serde_json::json!([{
                "type": "value_error",
                "loc": ["body", "messages"],
                "msg": "Value error, 마지막 메시지는 사용자 질문이어야 합니다.",
                "input": [{"role": "user", "content": "a"}, {"role": "assistant", "content": "b"}],
                "ctx": {"error": "마지막 메시지는 사용자 질문이어야 합니다."},
            }]),
        ),
        (
            serde_json::json!({"messages": [{"role": "x", "content": "a"}]}),
            serde_json::json!([{
                "type": "literal_error",
                "loc": ["body", "messages", 0, "role"],
                "msg": "Input should be 'user' or 'assistant'",
                "input": "x",
                "ctx": {"expected": "'user' or 'assistant'"},
            }]),
        ),
    ];
    for (req, details) in cases {
        let (status, text) = body_text(
            app.clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/chat")
                        .header("content-type", "application/json")
                        .header("authorization", auth.clone())
                        .body(Body::from(req.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{req}");
        let actual: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(actual["details"], details, "{req}");
    }
}

/// 모델 목록도 로그인이 필요하다.
#[tokio::test]
async fn chat_models_needs_login() {
    strict();
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let (status, _) = common::call(&app, "GET", "/api/v1/chat/models", None, None).await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED);
}

/// llama 서버에 닿지 않아도 '모름'으로 보고 모두 고를 수 있게 둔다.
#[tokio::test]
async fn chat_models_unknown_llama_means_available() {
    use ufill::{config::Settings, state::AppState};
    strict();
    let mut vars = common::mock_vars();
    vars.insert("MOCK_LLM".to_string(), "false".to_string());
    vars.insert(
        "LLM_BASE_URL".to_string(),
        "http://127.0.0.1:9/v1".to_string(),
    );
    let state = AppState::new_mock(Settings::from_map(&vars, false).unwrap());
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "testuser").await;
    let (status, body) = common::call(&app, "GET", "/api/v1/chat/models", Some(&auth), None).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let models = body["models"].as_array().unwrap();
    assert!(
        models
            .iter()
            .all(|m| m["available"] == serde_json::json!(true))
    );
}

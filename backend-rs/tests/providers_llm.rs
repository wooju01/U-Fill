//! llama 계열 제공자 (채팅·임베딩·OCR·vision) mock 경로 단위 테스트 + 실서버 라이브 테스트.
//!
//! mock 테스트는 항상 돈다. 라이브 테스트 2개는 `#[ignore]`라서 일반 실행에서는 건너뛰고,
//! 실서버가 켜져 있을 때만 `LIVE_LLM=1`과 함께 명시적으로 돈다.
//! 모델 로드·언로드 같은 서버 상태 변경은 하지 않고, 짧은 타임아웃으로 채팅 1회·임베딩 1회만 부른다.

use std::collections::HashMap;

use serde_json::json;
use ufill::{
    config::Settings,
    providers::{embedding, http, llm, ocr, vision},
};

/// 전부 mock 켠 최소 설정.
fn mock_vars() -> HashMap<String, String> {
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
        ("MOCK_OCR", "true"),
        ("MOCK_VISION", "true"),
        ("USE_MOCK_DB", "true"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

fn mock_settings() -> Settings {
    Settings::from_map(&mock_vars(), false).expect("mock 설정")
}

/// 실서버용 짧은 타임아웃 설정. 모델 상태 변경은 하지 않는다.
fn live_settings() -> Settings {
    let mut vars = mock_vars();
    for key in ["MOCK_LLM", "MOCK_EMBEDDING", "MOCK_OCR", "MOCK_VISION"] {
        vars.insert(key.to_string(), "false".to_string());
    }
    vars.insert(
        "LLM_BASE_URL".to_string(),
        "http://127.0.0.1:8080/v1".to_string(),
    );
    vars.insert("REQUEST_TIMEOUT_SECONDS".to_string(), "20".to_string());
    vars.insert("EMBEDDING_DIM".to_string(), "1024".to_string());
    Settings::from_map(&vars, false).expect("라이브 설정")
}

#[tokio::test]
async fn mock_chat_returns_mock_answer() {
    let provider = llm::make_llm(&mock_settings(), None);
    let got = provider
        .chat("체계", &[llm::ChatTurn::user("두통약 알려줘")])
        .await
        .expect("mock 채팅");
    assert!(got.contains("[mock 답변]"), "got: {got}");
    assert!(got.contains("두통약 알려줘"), "got: {got}");
    assert!(got.contains("첫 질문"), "got: {got}");
}

#[tokio::test]
async fn mock_chat_marks_follow_up_turn() {
    let provider = llm::make_llm(&mock_settings(), None);
    let got = provider
        .chat(
            "체계",
            &[
                llm::ChatTurn::user("첫 질문이야"),
                llm::ChatTurn::assistant("첫 답이야"),
                llm::ChatTurn::user("뒤에 물은 거야"),
            ],
        )
        .await
        .expect("mock 채팅");
    assert!(got.contains("지난 대화 참고"), "got: {got}");
}

#[tokio::test]
async fn mock_generate_keeps_user_head() {
    let provider = llm::make_llm(&mock_settings(), None);
    let got = provider
        .generate("체계", "사용자 질문 본문")
        .await
        .expect("mock 생성");
    assert_eq!(got, "[mock 설명] 사용자 질문 본문");
}

#[tokio::test]
async fn mock_embedding_dim_and_deterministic() {
    let provider = embedding::make_embedding(&mock_settings());
    assert!(provider.is_mock());
    let texts = vec!["해열진통정".to_string(), "항응고정".to_string()];
    let first = provider.embed(&texts).await.expect("mock 임베딩");
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|v| v.len() == 8), "8차원");
    let second = provider.embed(&texts).await.expect("mock 임베딩");
    assert_eq!(first, second, "같은 문장은 같은 벡터");
    assert_ne!(first[0], first[1], "다른 문장은 다른 벡터");
}

#[tokio::test]
async fn mock_ocr_returns_fixed_lines() {
    let provider = ocr::make_ocr(&mock_settings());
    let lines = provider
        .extract_lines("가짜 사진".as_bytes())
        .await
        .expect("mock OCR");
    assert!(
        lines.iter().any(|l| l.contains("예시약국")),
        "lines: {lines:?}"
    );
    let envelope = ocr::make_envelope_ocr(&mock_settings());
    let lines = envelope
        .extract_lines("가짜 사진".as_bytes())
        .await
        .expect("mock 봉투 OCR");
    assert!(
        lines.iter().any(|l| l.contains("복약안내")),
        "lines: {lines:?}"
    );
}

#[tokio::test]
async fn mock_vision_returns_example_pill() {
    let provider = vision::make_vision(&mock_settings());
    let look = provider
        .read_pill("가짜 사진".as_bytes())
        .await
        .expect("mock vision");
    assert_eq!(look.imprint, "EX");
    assert_eq!(look.shape, "장방형");
    assert_eq!(look.form, "정제");
}

#[test]
fn status_error_marks_context_full() {
    let err = http::status_error(
        "http://127.0.0.1:8080/v1/chat/completions",
        Some("medgemma2"),
        400,
        "prompt too long for context window n_ctx",
    );
    assert_eq!(err.code, "LLM_CONTEXT_FULL");
    assert_eq!(err.status, 502);
}

#[test]
fn with_stage_adds_stage_once() {
    let err = http::status_error("http://x/v1", Some("m"), 500, "boom");
    let staged = http::with_stage(err, "2단계 계획");
    assert_eq!(
        staged.details.as_ref().expect("details")["stage"],
        json!("2단계 계획")
    );
    assert!(staged.message.contains("2단계 계획"), "{}", staged.message);
    // 이미 있는 단계는 바꾸지 않는다.
    let again = http::with_stage(staged, "다른 단계");
    assert_eq!(
        again.details.as_ref().expect("details")["stage"],
        json!("2단계 계획")
    );
}

#[test]
fn html_to_lines_joins_table_cells() {
    let lines = ocr::html_to_lines(
        "<div>해열진통정</div><table><tr><td>아침</td><td>1정</td></tr></table>",
    );
    assert_eq!(lines, vec!["해열진통정", "아침 | 1정"]);
}

#[test]
fn to_look_maps_english_to_korean() {
    let look = vision::to_look(&json!({
        "form": "tablet",
        "shape": "oblong",
        "colors": ["white", "white"],
        "imprint": " EX ",
        "score_line": "single",
        "unknown_extra": true,
    }));
    assert_eq!(look.imprint, "EX");
    assert_eq!(look.shape, "장방형");
    assert_eq!(look.color, "하양");
    assert_eq!(look.line, "-");
    assert_eq!(look.form, "정제");
    // 모르는 값은 버린다.
    let look = vision::to_look(&json!({
        "form": "syrup",
        "shape": "star",
        "colors": [],
        "imprint": "",
        "score_line": "diagonal",
    }));
    assert_eq!(look.form, "");
    assert_eq!(look.shape, "");
}

/// 실서버 채팅 1회. `LIVE_LLM=1 cargo test -- --ignored live_`로만 돈다.
#[tokio::test]
#[ignore]
async fn live_chat_once() {
    if std::env::var("LIVE_LLM").as_deref() != Ok("1") {
        return;
    }
    let provider = llm::make_llm(&live_settings(), None);
    let got = provider
        .chat("한 줄로 답하세요.", &[llm::ChatTurn::user("안녕")])
        .await
        .expect("실서버 채팅 1회");
    assert!(!got.is_empty(), "빈 답");
}

/// 실서버 임베딩 1회. `LIVE_LLM=1 cargo test -- --ignored live_`로만 돈다.
#[tokio::test]
#[ignore]
async fn live_embedding_once() {
    if std::env::var("LIVE_LLM").as_deref() != Ok("1") {
        return;
    }
    let provider = embedding::make_embedding(&live_settings());
    let vectors = provider
        .embed(&["해열진통정".to_string()])
        .await
        .expect("실서버 임베딩 1회");
    assert_eq!(vectors.len(), 1);
    assert_eq!(vectors[0].len(), 1024);
}

#[tokio::test]
async fn mock_chat_json_stream_matches_base_fallback() {
    // enum 노출: mock은 chat_json(None) → 빈 조각 하나 (Python base와 같음).
    let provider = llm::make_llm(&mock_settings(), None);
    let turns = [llm::ChatTurn::user("계획")];
    let schema = json!({"type": "object"});
    assert_eq!(
        provider
            .chat_json("s", &turns, &schema, None, false)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        provider
            .chat_json_stream("s", &turns, &schema, None)
            .await
            .unwrap(),
        vec![String::new()]
    );
    assert_eq!(
        provider
            .chat_json_stream_parts("s", &turns, &schema, None)
            .await
            .unwrap(),
        vec![("answer".to_string(), String::new())]
    );
}

#[tokio::test]
async fn live_chat_json_no_think_sends_zero_budget() {
    // no_think 공개 인자: 생각을 켜고 예산 0을 붙여 보낸다. 스텁이 받은 본문으로 확인한다.
    use std::io::{Read, Write};
    let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let seen_in = seen.clone();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("스텁 서버");
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().take(2) {
            let mut stream = match stream {
                Ok(s) => s,
                Err(_) => continue,
            };
            let mut buf = vec![0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let raw = String::from_utf8_lossy(&buf[..n]).to_string();
            if let Some(pos) = raw.find("\r\n\r\n") {
                *seen_in.lock().unwrap() = raw[pos + 4..].to_string();
            }
            let body = r#"{"choices": [{"message": {"content": "{\"a\": 1}"}}]}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body,
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    let live = llm::LlamaCppLlm::new(&url, "", 5.0, 192, 0, 0, 0.0);
    let turns = [llm::ChatTurn::user("계획")];
    let schema = json!({"type": "object"});
    let got = live
        .chat_json("s", &turns, &schema, None, true)
        .await
        .unwrap();
    assert_eq!(got, Some(json!({"a": 1})));
    let sent: serde_json::Value = serde_json::from_str(&seen.lock().unwrap()).unwrap();
    assert_eq!(sent["thinking_budget_tokens"], json!(0));
    assert_eq!(sent["chat_template_kwargs"]["enable_thinking"], json!(true));
    // no_think 없으면 예산 키를 붙이지 않는다.
    live.chat_json("s", &turns, &schema, None, false)
        .await
        .unwrap();
    let sent: serde_json::Value = serde_json::from_str(&seen.lock().unwrap()).unwrap();
    assert!(sent.get("thinking_budget_tokens").is_none(), "{sent}");
}

/// B 묶음: 업스트림 오류 본문은 클라이언트에 내보내지 않고 상태만 남긴다.
#[test]
fn status_error_hides_body_keeps_status() {
    let err = http::status_error("http://x/v1?key=비밀키", Some("m"), 500, "boom");
    let details = err.details.as_ref().expect("details");
    assert_eq!(details["http_status"], json!(500));
    assert!(details.get("body").is_none(), "{details}");
}

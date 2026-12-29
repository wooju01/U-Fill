//! infra C 포팅 (`llm_server` watch·`vision_model` 기본값·think 예산) 단위 테스트.
//!
//! Python `backend/app/core/llm_server.py`(watch·revive)·`core/config.py`·
//! `providers/llm/llamacpp.py`(think 예산)와 바꿈 없이 옮겼는지 본다.
//! 실서버·DB 없이 돈다. 생각 요청 본문 모양은 로컬 되받이(loopback) 기록으로 본다.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{Value, json};
use ufill::config::Settings;
use ufill::llm_server::{
    DOWN_CHECKS, HUNG_CHECKS, RETRY_MAX_SECONDS, RETRY_SECONDS, WATCH_SECONDS, is_llama,
    next_retry_secs, stopped_file, watch, watch_threshold,
};
use ufill::prompts::loader::{load_packs, render_ini};
use ufill::providers::llm::{ChatTurn, LlamaCppLlm};

/// 겹치지 않는 임시 폴더를 만든다.
fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ufill-infra-c-{}-{}-{tag}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("시각을 읽지 못함")
            .as_nanos(),
    ));
    std::fs::create_dir_all(&dir).expect("임시 폴더를 만들지 못함");
    dir
}

/// 최소 테스트 설정 (mock만 바꾼다).
fn test_vars() -> HashMap<String, String> {
    [
        (
            "DATABASE_URL",
            "postgresql+psycopg://test:test@localhost:5432/test",
        ),
        // 남이 8080에 서버를 띄워도 흔들리지 않게 닫힌 포트를 쓴다.
        ("LLM_BASE_URL", "http://localhost:1/v1"),
        ("JWT_SECRET_KEY", "test-only-secret"),
        ("EMBEDDING_DIM", "8"),
        ("REQUEST_TIMEOUT_SECONDS", "1"),
        ("USE_MOCK_DB", "true"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

#[test]
fn watch_intervals_match_python() {
    // Python `WATCH_SECONDS = 10.0`, `DOWN_CHECKS = 2`, `HUNG_CHECKS = 10`,
    // `RETRY_SECONDS = 30.0`, `RETRY_MAX_SECONDS = 600.0` 그대로.
    assert_eq!(WATCH_SECONDS, 10.0);
    assert_eq!(DOWN_CHECKS, 2);
    assert_eq!(HUNG_CHECKS, 10);
    assert_eq!(RETRY_SECONDS, 30.0);
    assert_eq!(RETRY_MAX_SECONDS, 600.0);
    // 멈춤(프로세스는 있는데 답이 없을 때)은 넉넉히, 꺼짐은 바로 본다.
    assert_eq!(watch_threshold(false), DOWN_CHECKS);
    assert_eq!(watch_threshold(true), HUNG_CHECKS);
}

#[test]
fn watch_backoff_doubles_to_cap() {
    // Python `retry = min(retry * 2, RETRY_MAX_SECONDS)` 그대로.
    assert_eq!(next_retry_secs(30.0), 60.0);
    assert_eq!(next_retry_secs(300.0), 600.0);
    assert_eq!(next_retry_secs(600.0), 600.0);
    assert_eq!(next_retry_secs(1000.0), 600.0);
}

#[test]
fn stopped_file_lives_next_to_pid() {
    // Python `_stopped_file() = STATE_DIR / "stopped"` 자리: pid·로그와 같은 폴더.
    let dir = temp_dir("stopped");
    let root = dir.join("repo");
    let state = ufill::llm_server::paths(&root);
    assert_eq!(stopped_file(&state), state.state_dir.join("stopped"));
    assert_eq!(
        stopped_file(&state).parent(),
        state.pid_file.parent(),
        "pid 파일과 같은 폴더여야 한다",
    );
    std::fs::remove_dir_all(&dir).expect("임시 폴더를 지우지 못함");
}

#[test]
fn stop_then_start_clears_stopped_mark() {
    // `stop`으로 일부러 끈 표시는 `start`가 지운다 (watch가 다시 켜지 않게).
    let dir = temp_dir("stopstart");
    let root = dir.join("repo");
    let state = ufill::llm_server::paths(&root);
    std::fs::create_dir_all(&state.state_dir).expect("상태 폴더를 만들지 못함");
    assert_eq!(
        ufill::llm_server::stop_server(&state),
        "우리가 띄운 llama 서버가 없음 (직접 켠 서버는 그 터미널에서 끄세요)"
    );
    assert!(
        stopped_file(&state).is_file(),
        "stop 뒤에는 꺼짐 표시가 남아야 한다"
    );
    // 실서버 없이 `start`의 표시 지우기만 본다: 스크립트가 없어 바로 돌아온다.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("런타임을 만들지 못함");
    let vars = test_vars();
    let settings = Settings::from_map(&vars, false).expect("테스트 설정을 읽지 못함");
    let msg = rt.block_on(ufill::llm_server::start_server(&settings, &state));
    assert!(msg.starts_with("스크립트가 없음"), "got: {msg}");
    assert!(
        !stopped_file(&state).exists(),
        "start 뒤에는 꺼짐 표시가 지워져야 한다"
    );
    std::fs::remove_dir_all(&dir).expect("임시 폴더를 지우지 못함");
}

#[test]
fn foreign_pid_is_not_llama() {
    // 다른 프로그램의 번호는 건드리지 않는다 (pid 1은 llama가 아니다).
    let dir = temp_dir("isllama");
    let state = ufill::llm_server::paths(&dir.join("repo"));
    assert!(!is_llama(1, &state));
    std::fs::remove_dir_all(&dir).expect("임시 폴더를 지우지 못함");
}

#[test]
fn mock_mode_watch_does_nothing() {
    // AI를 mock으로 쓰면 지켜보기를 띄우지 않는다 (Python `watch`와 같음).
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("런타임을 만들지 못함");
    rt.block_on(async {
        let dir = temp_dir("watchmock");
        let state = ufill::llm_server::paths(&dir.join("repo"));
        let mut vars = test_vars();
        vars.insert("MOCK_LLM".to_string(), "true".to_string());
        vars.insert("MOCK_EMBEDDING".to_string(), "true".to_string());
        let settings = Settings::from_map(&vars, false).expect("테스트 설정을 읽지 못함");
        let handle = watch(&settings, &state);
        assert!(!handle.is_stopped());
        handle.stop();
        assert!(handle.is_stopped());
        std::fs::remove_dir_all(&dir).expect("임시 폴더를 지우지 못함");
    });
}

#[test]
fn vision_model_defaults_to_qwen35() {
    // Python `vision_model: str = "qwen35"` 그대로. 적어 주면 그 값이 이긴다.
    let settings = Settings::from_map(&test_vars(), false).expect("테스트 설정을 읽지 못함");
    assert_eq!(settings.vision_model, "qwen35");
    let mut vars = test_vars();
    vars.insert("VISION_MODEL".to_string(), "custom-model".to_string());
    let settings = Settings::from_map(&vars, false).expect("테스트 설정을 읽지 못함");
    assert_eq!(settings.vision_model, "custom-model");
}

/// 로컬 되받이: 요청 본문을 기록하고 OpenAI 형식 JSON 답을 돌려준다.
async fn capture_stub() -> (String, tokio::task::JoinHandle<Vec<u8>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("대기 소켓을 열지 못함");
    let addr = listener.local_addr().expect("주소를 읽지 못함");
    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("연결을 받지 못함");
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut buf = vec![0u8; 65536];
        let mut got = Vec::new();
        let mut content_len = None;
        loop {
            let n = socket.read(&mut buf).await.expect("읽지 못함");
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&got);
            if content_len.is_none()
                && let Some(pos) = text.find("\r\n\r\n")
            {
                for line in text[..pos].lines() {
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:")
                        && let Ok(len) = v.trim().parse::<usize>()
                    {
                        content_len = Some(pos + 4 + len);
                    }
                }
            }
            if let Some(total) = content_len
                && got.len() >= total
            {
                break;
            }
        }
        let body = br#"{"choices":[{"message":{"content":"{\"kind\": \"x\"}"}}]}"#;
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket
            .write_all(reply.as_bytes())
            .await
            .expect("머리글을 쓰지 못함");
        socket.write_all(body).await.expect("본문을 쓰지 못함");
        got
    });
    (format!("http://{addr}/v1"), handle)
}

fn stub_client(base_url: &str, think_budget: u32) -> LlamaCppLlm {
    LlamaCppLlm::new(base_url, "stub-model", 10.0, 512, think_budget, 0, 0.0)
}

#[test]
fn think_request_carries_budget() {
    // 생각하는 모델은 예산을 그대로, 생각하지 않는 모델·0 예산은 예산 0을 보낸다.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("런타임을 만들지 못함");
    rt.block_on(async {
        let schema = json!({"type": "object"});
        let turns = vec![ChatTurn::user("정리해줘")];
        for (model_budget, call_budget, want) in
            [(256u32, 128u32, 128u32), (0, 128, 0), (256, 0, 0)]
        {
            let (base_url, handle) = capture_stub().await;
            let client = stub_client(&base_url, model_budget);
            let got = client
                .chat_json_think("체계", &turns, &schema, call_budget, None)
                .await
                .expect("호출 실패");
            assert_eq!(
                got,
                Some(json!({"kind": "x"})),
                "model_budget: {model_budget}"
            );
            let raw = handle.await.expect("기록을 받지 못함");
            let text = String::from_utf8_lossy(&raw);
            let body: Value =
                serde_json::from_str(text.split("\r\n\r\n").nth(1).expect("본문이 없음"))
                    .expect("JSON 본문이 아님");
            assert_eq!(
                body.get("thinking_budget_tokens").and_then(Value::as_u64),
                Some(u64::from(want)),
                "model_budget: {model_budget}, call_budget: {call_budget}\n{body}"
            );
            assert_eq!(
                body.get("chat_template_kwargs"),
                Some(&json!({"enable_thinking": true})),
                "model_budget: {model_budget}, call_budget: {call_budget}"
            );
        }
    });
}

#[test]
fn mock_chat_json_think_stays_none() {
    // mock은 JSON 강제 답이 없어 호출하는 쪽이 규칙 기반으로 대신 정한다 (생각 안 함).
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("런타임을 만들지 못함");
    rt.block_on(async {
        let mut vars = test_vars();
        vars.insert("MOCK_LLM".to_string(), "true".to_string());
        let settings = Settings::from_map(&vars, false).expect("테스트 설정을 읽지 못함");
        let llm = ufill::providers::llm::make_llm(&settings, None);
        let got = llm
            .chat_json_think("체계", &[ChatTurn::user("정리해줘")], &json!({}), 128, None)
            .await
            .expect("mock 호출 실패");
        assert_eq!(got, None);
    });
}

/// 저장소 맨 위 `models.jsonc`를 찾는다.
fn models_file() -> PathBuf {
    for candidate in ["../models.jsonc", "models.jsonc", "../../models.jsonc"] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return path;
        }
    }
    panic!("저장소 맨 위 models.jsonc를 찾지 못했어요");
}

#[test]
fn ini_is_generated_from_models_jsonc() {
    // `scripts/llm-models.ini`는 직접 고치지 않고 `models.jsonc`에서 만든다.
    // 저장소 루트에서 `python3 scripts/ensure_models.py`의 render 단계와 같은 글인지 본다.
    let models = models_file();
    let root = models.parent().expect("상위 폴더가 없음");
    let ini_path = root.join("scripts").join("llm-models.ini");
    let packs = load_packs(&models).expect("묶음을 읽지 못함");
    assert!(packs.contains_key("qwen35"), "qwen35 묶음이 있어야 한다");
    assert!(
        !packs.contains_key("qwen-vl"),
        "qwen-vl은 qwen35로 바뀌어야 한다"
    );
    assert!(
        packs.contains_key("bge-reranker"),
        "bge-reranker 묶음이 있어야 한다"
    );
    assert!(
        packs.contains_key("qwen35-pill"),
        "dev 시험 묶음(qwen35-pill)이 있어야 한다 (로컬 파일이라 없는 PC에서는 ensure가 건너뜀)"
    );
    let rendered = render_ini(&packs).expect("ini를 만들지 못함");
    let on_disk = std::fs::read_to_string(&ini_path).expect("ini 파일을 읽지 못함");
    assert_eq!(
        rendered, on_disk,
        "ini가 models.jsonc와 어긋난다 — ini를 직접 고치지 말고 다시 만드세요"
    );
}

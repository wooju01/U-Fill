//! llama 서버 관리(`llm_server`) 단위 테스트.
//!
//! Python `backend/app/core/llm_server.py`와 바꿈 없이 옮겼는지 본다.
//! 실기동 1회는 `#[ignore]`로 둔다 (`LIVE_LLM_SERVER=1`일 때만 돈다).

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{Value, json};
use ufill::config::Settings;
use ufill::llm_server::{
    TUNE_STEPS, TunePlan, autostart, is_limit_error, paths, port_of, read_local_file, ready_key,
    root_url, running_pid, stop_server, tune_plan, wanted_models, write_local_file,
};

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

/// 겹치지 않는 임시 폴더를 만든다.
fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ufill-llm-server-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("시각을 읽지 못함")
            .as_nanos(),
        tag,
    ));
    std::fs::create_dir_all(&dir).expect("임시 폴더를 만들지 못함");
    dir
}

/// 최소 테스트 설정 (mock만 바꾼다).
fn test_settings(mock_llm: bool, mock_embedding: bool) -> Settings {
    let vars: HashMap<String, String> = [
        (
            "DATABASE_URL",
            "postgresql+psycopg://test:test@localhost:5432/test",
        ),
        ("LLM_BASE_URL", "http://localhost:8080/v1"),
        ("JWT_SECRET_KEY", "test-only-secret"),
        ("EMBEDDING_DIM", "8"),
        ("REQUEST_TIMEOUT_SECONDS", "1"),
        ("MOCK_LLM", if mock_llm { "true" } else { "false" }),
        (
            "MOCK_EMBEDDING",
            if mock_embedding { "true" } else { "false" },
        ),
        ("USE_MOCK_DB", "true"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    Settings::from_map(&vars, false).expect("테스트 설정을 읽지 못함")
}

#[test]
fn tune_steps_order() {
    // Python `TUNE_STEPS = (999, 32, 16, 8, 4, 0)` 그대로.
    assert_eq!(TUNE_STEPS, [999, 32, 16, 8, 4, 0]);
}

#[test]
fn root_url_strips_v1_and_localhost() {
    // `/v1`을 떼고 `localhost`는 `127.0.0.1`로 바꾼다.
    assert_eq!(
        root_url("http://localhost:8080/v1"),
        "http://127.0.0.1:8080"
    );
    assert_eq!(
        root_url("http://127.0.0.1:8080/v1"),
        "http://127.0.0.1:8080"
    );
    assert_eq!(root_url("http://127.0.0.1:18099"), "http://127.0.0.1:18099");
}

#[test]
fn port_of_defaults_to_8080() {
    assert_eq!(port_of("http://localhost:8080/v1"), 8080);
    assert_eq!(port_of("http://127.0.0.1:18099"), 18099);
    assert_eq!(port_of("http://127.0.0.1"), 8080);
}

#[test]
fn tune_plan_variants() {
    // `gpu: true`는 전부부터 조금씩, 직접 지정 없음.
    assert_eq!(
        tune_plan(&json!({"gpu": true}), false, true),
        TunePlan::Tune {
            candidates: vec![999, 32, 16, 8, 4, 0],
            committed: false,
        }
    );
    // `n-gpu-layers` 직접 지정은 그 값부터 낮은 단계만.
    assert_eq!(
        tune_plan(&json!({"n-gpu-layers": 16}), false, true),
        TunePlan::Tune {
            candidates: vec![16, 8, 4, 0],
            committed: true,
        }
    );
    // 목록에 없는 값(28)이어도 그 값부터 낮은 단계만.
    assert_eq!(
        tune_plan(&json!({"n-gpu-layers": 28}), false, true),
        TunePlan::Tune {
            candidates: vec![28, 16, 8, 4, 0],
            committed: true,
        }
    );
    // 이미 조절됨·파일 없음·CPU만.
    assert_eq!(
        tune_plan(&json!({"gpu": true}), true, true),
        TunePlan::AlreadyTuned
    );
    assert_eq!(
        tune_plan(&json!({"file-path": "~/x.gguf"}), false, false),
        TunePlan::FileMissing
    );
    assert_eq!(
        tune_plan(&json!({"gpu": false}), false, true),
        TunePlan::CpuOnly
    );
    assert_eq!(tune_plan(&json!({}), false, true), TunePlan::CpuOnly);
}

#[test]
fn wanted_models_skips_mock_parts() {
    let order: Vec<String> = ["bge-m3", "surya", "medgemma2"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    // 둘 다 실물이면 순서 그대로 (중복 없이).
    assert_eq!(
        wanted_models(&test_settings(false, false), &order),
        order.iter().map(|s| s.to_string()).collect::<Vec<_>>()
    );
    // 임베딩만 mock이면 첫 모델을 뺀다.
    assert_eq!(
        wanted_models(&test_settings(false, true), &order),
        vec!["surya".to_string(), "medgemma2".to_string()]
    );
    // 채팅만 mock이면 임베딩만 남는다.
    assert_eq!(
        wanted_models(&test_settings(true, false), &order),
        vec!["bge-m3".to_string()]
    );
    // 둘 다 mock이면 빈 목록.
    assert!(wanted_models(&test_settings(true, true), &order).is_empty());
}

#[test]
fn ready_key_format() {
    // Python `_ready_key`와 같은 자리: `{주소} {모델들} {묶음 시각} {기계별 시각}`.
    let key = ready_key(
        "http://localhost:8080/v1",
        &["bge-m3".to_string(), "medgemma2".to_string()],
        100,
        200,
    );
    assert_eq!(key, "http://127.0.0.1:8080 bge-m3 medgemma2 100 200");
}

#[test]
fn is_limit_error_cases() {
    // 거부(429 + 본문)는 true, 성공·다른 오류는 false.
    assert!(is_limit_error(429, "model limit reached, try again later"));
    assert!(is_limit_error(503, "Model Limit Reached"));
    assert!(!is_limit_error(200, "model limit reached"));
    assert!(!is_limit_error(500, "internal error"));
    assert!(!is_limit_error(429, "busy"));
}

#[test]
fn local_file_roundtrip() {
    // 주석·꼬리 쉼표가 있는 기계별 파일을 읽고·쓰고·버린다.
    let dir = temp_dir("local");
    let path = dir.join("models.local.jsonc");
    std::fs::write(
        &path,
        "{\n  // 기계별 조절값\n  \"models\": {\n    \"a\": {\"server\": {\"options\": {\"n-gpu-layers\": 32,},},},\n  },\n}\n",
    )
    .expect("기계별 파일을 쓰지 못함");
    let models = read_local_file(&path);
    assert_eq!(
        models["a"]["server"]["options"]["n-gpu-layers"],
        Value::from(32)
    );
    // 조절값 기록: `gpu` 약식은 빠지고 레이어가 남는다.
    write_local_file(&path, "b", 16);
    let models = read_local_file(&path);
    assert_eq!(
        models["b"]["server"]["options"]["n-gpu-layers"],
        Value::from(16)
    );
    assert!(models["b"]["server"]["options"].get("gpu").is_none());
    // 없는 파일은 빈 칸표.
    assert!(read_local_file(&dir.join("없음.jsonc")).is_empty());
    std::fs::remove_dir_all(&dir).expect("임시 폴더를 지우지 못함");
}

#[test]
fn preload_order_matches_repo_models() {
    // 저장소 `models.jsonc`의 preload 순서: 임베딩 → 같이 쓰는 모델 → 기본 채팅.
    let order = ufill::prompts::loader::preload_order(&models_file()).expect("순서를 읽지 못함");
    let (chat, embed) =
        ufill::prompts::loader::model_defaults(&models_file()).expect("기본값을 읽지 못함");
    assert_eq!(order.first().expect("첫 모델이 없음"), &embed);
    assert_eq!(order.last().expect("마지막 모델이 없음"), &chat);
}

#[test]
fn stale_pid_file_is_cleaned() {
    // 죽은 번호가 적힌 pid 파일은 지우고 None을 돌려준다.
    let dir = temp_dir("pid");
    let root = dir.join("repo");
    let state = paths(&root);
    std::fs::create_dir_all(&state.state_dir).expect("상태 폴더를 만들지 못함");
    std::fs::write(&state.pid_file, "1").expect("pid 파일을 쓰지 못함");
    assert_eq!(running_pid(&state), None);
    assert!(!state.pid_file.exists());
    // 우리가 띄운 서버가 없으면 끄기도 그 취지만 알린다.
    assert_eq!(
        stop_server(&state),
        "우리가 띄운 llama 서버가 없음 (직접 켠 서버는 그 터미널에서 끄세요)"
    );
    std::fs::remove_dir_all(&dir).expect("임시 폴더를 지우지 못함");
}

/// 실기동: 빈 포트(18099)에 가장 작은 텍스트 모델 하나를 띄워 `server_up` 확인 후 반드시 끈다.
///
/// 사용자 라우터(8080)는 건드리지 않는다. 무거운 모델 금지: HF 캐시의 Qwen2.5-0.5B를 쓴다.
/// `LIVE_LLM_SERVER=1`일 때만 돈다.
#[tokio::test]
#[ignore]
async fn live_llm_server_boots_smallest_model() {
    if std::env::var("LIVE_LLM_SERVER").as_deref() != Ok("1") {
        return;
    }
    let exe = find_llama_server().expect("llama-server가 PATH에 있어야 한다");
    let model = smallest_cached_text_model().expect("HF 캐시에 Qwen2.5-0.5B gguf가 있어야 한다");
    let port = 18099u16;
    let mut child = tokio::process::Command::new(&exe)
        .args([
            "--model",
            &model,
            "--alias",
            "live-test",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(false)
        .spawn()
        .expect("llama-server를 띄우지 못함");

    // 떨어져도 반드시 끈다.
    struct Guard<'a> {
        child: &'a mut tokio::process::Child,
    }
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            let _ = self.child.start_kill();
        }
    }
    let root = format!("http://127.0.0.1:{port}");
    let mut up = false;
    for _ in 0..40 {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        if ufill::providers::http::server_up(&root).await {
            up = true;
            break;
        }
        if child.try_wait().expect("자식 상태를 묻지 못함").is_some() {
            break;
        }
    }
    {
        let _guard = Guard { child: &mut child };
        assert!(up, "빈 포트 {port}에서 가장 작은 모델이 켜지지 않았어요");
        assert!(
            ufill::providers::http::server_up(&root).await,
            "server_up이 켜진 서버를 보지 못했어요"
        );
    }
    // 끈 뒤에는 응답이 없어야 한다.
    for _ in 0..20 {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        if !ufill::providers::http::server_up(&root).await {
            return;
        }
    }
    panic!("llama-server를 껐는데도 {port}에 응답이 있어요");
}

/// PATH에서 `llama-server`를 찾는다.
fn find_llama_server() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join("llama-server");
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().to_string());
        }
    }
    None
}

/// HF 캐시에서 가장 작은 텍스트 모델 gguf를 찾는다 (Qwen2.5-0.5B 우선).
fn smallest_cached_text_model() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let hub = PathBuf::from(home).join(".cache/huggingface/hub");
    let mut found: Vec<(u64, String)> = Vec::new();
    for model_dir in ["models--Qwen--Qwen2.5-0.5B-Instruct-GGUF"] {
        let snapshots = hub.join(model_dir).join("snapshots");
        let Ok(entries) = std::fs::read_dir(&snapshots) else {
            continue;
        };
        for rev in entries.flatten() {
            let Ok(files) = std::fs::read_dir(rev.path()) else {
                continue;
            };
            for file in files.flatten() {
                let path = file.path();
                if path.extension().and_then(|e| e.to_str()) != Some("gguf") {
                    continue;
                }
                if let Ok(meta) = file.metadata() {
                    found.push((meta.len(), path.to_string_lossy().to_string()));
                }
            }
        }
    }
    found.sort_by_key(|(size, _)| *size);
    found.into_iter().next().map(|(_, path)| path)
}

// ---------- 묶음 5 A18: 시작 때 자동 실행 ----------

#[tokio::test]
async fn autostart_skips_when_all_mock() {
    // AI를 전부 mock으로 쓰면 서버를 띄우지 않는다 (뒤에서 돌리기 모드도 같음).
    let settings = test_settings(true, true);
    let dir = temp_dir("autostart-mock");
    let msg = autostart(&settings, &paths(&dir), false).await;
    assert_eq!(msg, "mock이라 건너뜀");
}

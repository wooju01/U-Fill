//! llama.cpp 라우터 서버(`scripts/start_llm.sh`)를 띄우고·확인하고·끈다.
//!
//! Python `backend/app/core/llm_server.py`의 Rust 대응이다.
//! 함수·상수·안내 문구 이름은 Python과 같게 둔다.
//!
//! - 백엔드가 켜질 때 AI를 실제로 쓰면(`MOCK_LLM`·`MOCK_EMBEDDING` 중 하나가 false)
//!   꺼져 있을 때만 띄운다. 따로 켜는 설정은 없다 — 이미 떠 있으면(직접 켠 서버) 그대로 쓴다.
//! - 백엔드가 꺼져도 llama 서버는 끄지 않는다
//!   (`--reload`로 백엔드가 다시 켜질 때마다 모델을 다시 올리면 수십 초씩 걸림).
//! - 백엔드가 켜져 있는 동안 llama 서버가 꺼지거나 멈추면 다시 켠다(`watch`).
//!   `stop`으로 일부러 끈 것은 켜지 않는다.
//! - 상태 파일은 저장소의 `.llm/`에 둔다: `llama-server.pid`(번호), `llama-server.log`(출력),
//!   `stopped`(`stop`으로 끈 표시). git에는 올리지 않는다.
//! - 띄운 뒤 쓸 모델들을 VRAM에 맞게 조절하고(`models.jsonc` 순서대로 전부(999)부터 낮춰 올리기,
//!   결과는 `models.local.jsonc`) 미리 올린다. 임베딩 → 같이 쓰는 채팅 모델 → 기본 채팅 모델 순이다.
//! - 서버 상태 확인은 `providers::http::server_up`을 쓴다 (별도 `server_up`을 두지 않음).
//! - 서버 프로세스 관리는 tokio 프로세스로 한다 (새 의존성 없이 `tokio::process`).
//! - Windows 분기는 코드로만 둔다. Windows에서 실행 검증하지 않음
//!   (POSIX `start_new_session`에 대응하는 표준 분리가 Unix에만 있어,
//!   Unix도 세션 분리가 아닌 `kill_on_drop(false)`으로 남긴다 — 아래 `start_server` 주석 참고).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::config::Settings;
use crate::prompts::loader::{load_packs, loads_jsonc, preload_order, render_ini};
use crate::providers::http::server_up;

/// VRAM에 맞게 낮춰 가는 단계: 전부 → 조금씩 → CPU만.
/// llama-server엔 자동 맞춤이 없어서 직접 낮춘다.
pub const TUNE_STEPS: [i64; 6] = [999, 32, 16, 8, 4, 0];
/// 모델 올리기를 기다리는 동안 몇 초마다 진행 상황을 로그에 남길지
/// (서버가 바이트 단위 진행률을 안 줘서 경과 시간으로 알림).
pub const HEARTBEAT_SECONDS: f64 = 15.0;
/// 상태 확인 한 번의 제한 시간 (초).
pub const HEALTH_TIMEOUT_SECS: f64 = 2.0;
/// 미리 올리기: llama 서버가 켜지기를 기다리는 시간 (초).
pub const WAIT_SERVER_SECONDS: u64 = 120;
/// 미리 올리기: 모델 하나를 받고 올리기를 기다리는 시간 (초, 몇 GB를 받을 수 있음).
pub const WAIT_MODEL_SECONDS: u64 = 60 * 60;
/// 미리 올리기: 서버를 다시 묻는 간격 (초).
pub const POLL_SECONDS: f64 = 3.0;
/// 한 번에 올리는 모델 수 (`--models-max`). 한 번에 하나만 올리므로
/// 마지막에 올린 기본 채팅 모델이 메모리에 남아 첫 질문을 바로 받는다.
pub const MODELS_MAX_DEFAULT: &str = "1";
/// 켜져 있는 동안 지켜보기(watch): 확인 간격 (초).
pub const WATCH_SECONDS: f64 = 10.0;
/// 꺼진 것으로 볼 연속 실패 수.
pub const DOWN_CHECKS: u32 = 2;
/// 프로세스는 있는데 답이 없을 때 멈춘 것으로 볼 연속 실패 수
/// (약 2분 — 바빠서 늦는 것과 가리려고 넉넉히).
pub const HUNG_CHECKS: u32 = 10;
/// 다시 켜도 안 살아나면 이만큼씩 늘려 가며 쉰다 (계속 띄우기를 되풀이하지 않게) (초).
pub const RETRY_SECONDS: f64 = 30.0;
/// 다시 켜기 실패 뒤 쉴 시간 상한 (초).
pub const RETRY_MAX_SECONDS: f64 = 600.0;

/// 저장소 기준 llama 서버 관련 경로들. `root`는 저장소 맨 위
/// (Python `ROOT` = `backend/app/core/llm_server.py`의 세 단계 위와 같은 자리).
#[derive(Debug, Clone)]
pub struct LlmPaths {
    pub root: PathBuf,
    pub state_dir: PathBuf,
    pub pid_file: PathBuf,
    pub log_file: PathBuf,
    pub ready_file: PathBuf,
    pub presets: PathBuf,
    pub script: PathBuf,
    pub models_file: PathBuf,
    pub models_local_file: PathBuf,
}

/// 저장소 맨 위 기준으로 경로들을 만든다.
pub fn paths(root: &Path) -> LlmPaths {
    let state_dir = root.join(".llm");
    LlmPaths {
        root: root.to_path_buf(),
        pid_file: state_dir.join("llama-server.pid"),
        log_file: state_dir.join("llama-server.log"),
        ready_file: state_dir.join("models-ready"),
        presets: root.join("scripts").join("llm-models.ini"),
        script: root.join("scripts").join("start_llm.sh"),
        models_file: root.join("models.jsonc"),
        models_local_file: root.join("models.local.jsonc"),
        state_dir,
    }
}

/// PATH에서 실행 파일을 찾는다 (Python `shutil.which` 자리).
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            // Windows는 `.exe`를 붙여 찾는다. Windows에서 실행 검증하지 않음.
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

/// `'http://127.0.0.1:8080/v1'` → `'http://127.0.0.1:8080'` (health는 /v1 밖에 있다).
/// llama 서버는 127.0.0.1에만 열린다. localhost는 IPv6(::1)로 먼저 붙어 응답이 없을 수 있다.
pub fn root_url(base_url: &str) -> String {
    let (scheme, rest) = base_url.split_once("://").unwrap_or(("http", base_url));
    let authority = rest.split('/').next().unwrap_or(rest);
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) && !p.is_empty() => {
            (h.trim_matches(['[', ']']), p.to_string())
        }
        _ => (
            authority.trim_matches(['[', ']']),
            port_of(base_url).to_string(),
        ),
    };
    let host = if host == "localhost" {
        "127.0.0.1"
    } else {
        host
    };
    format!("{scheme}://{host}:{port}")
}

/// base URL의 포트 (없으면 8080).
pub fn port_of(base_url: &str) -> u16 {
    let rest = base_url
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(base_url);
    let authority = rest.split('/').next().unwrap_or(rest);
    if let Some((_, port)) = authority.rsplit_once(':')
        && let Ok(n) = port.parse::<u16>()
    {
        return n;
    }
    8080
}

/// 서버가 살아 있는지 (`/health`가 200인지).
pub async fn is_healthy(base_url: &str) -> bool {
    server_up(&root_url(base_url)).await
}

/// 번호의 프로세스가 살아 있는지. Unix는 `kill -0`(신호를 보내지 않고 있는지만 본다).
pub fn alive(pid: u32) -> bool {
    if cfg!(windows) {
        return alive_windows(pid);
    }
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Windows는 `kill -0`을 못 믿어서 프로세스 목록에서 찾는다.
/// Windows에서 실행 검증하지 않음.
#[cfg(windows)]
fn alive_windows(pid: u32) -> bool {
    // tasklist에서 해당 번호가 보이면 살아 있는 것으로 본다.
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()),
        Err(_) => false,
    }
}

/// Unix에서 쓰지 않는 자리 (cfg로만 둔다).
#[cfg(not(windows))]
fn alive_windows(_pid: u32) -> bool {
    false
}

/// 우리가 띄운 llama 서버 번호 (살아 있을 때만). 죽었으면 pid 파일을 지운다.
pub fn running_pid(paths: &LlmPaths) -> Option<u32> {
    let text = std::fs::read_to_string(&paths.pid_file).ok()?;
    let pid: u32 = text.trim().parse().ok()?;
    if alive(pid) {
        return Some(pid);
    }
    let _ = std::fs::remove_file(&paths.pid_file);
    None
}

/// `stop`으로 일부러 껐다는 표시. 있으면 watch가 다시 켜지 않는다 (`start`가 지운다).
/// Python `_stopped_file`과 같음.
pub fn stopped_file(paths: &LlmPaths) -> PathBuf {
    paths.state_dir.join("stopped")
}

/// 끈다. 우리가 띄운 서버가 없으면 그 취지만 돌려준다.
fn kill_server(paths: &LlmPaths) -> String {
    let Some(pid) = running_pid(paths) else {
        return "우리가 띄운 llama 서버가 없음 (직접 켠 서버는 그 터미널에서 끄세요)".to_string();
    };
    if cfg!(windows) {
        // TerminateProcess는 정리 기회를 안 줘서 자식(모델별 서버)이 남는다 — 트리째 끈다.
        // Windows에서 실행 검증하지 않음.
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    } else {
        // 기본 신호(SIGTERM)로 끈다.
        let _ = std::process::Command::new("kill")
            .args([pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = std::fs::remove_file(&paths.pid_file);
    format!("끔 (pid {pid})")
}

/// 일부러 끈다. watch가 다시 켜지 않게 표시를 남긴다. Python `stop`과 같음.
pub fn stop_server(paths: &LlmPaths) -> String {
    let result = kill_server(paths);
    if std::fs::create_dir_all(&paths.state_dir).is_err() {
        return format!("{result} (꺼짐 표시는 남기지 못함)");
    }
    if std::fs::write(stopped_file(paths), "").is_err() {
        return format!("{result} (꺼짐 표시는 남기지 못함)");
    }
    result
}

/// 꺼져 있으면 띄우고 무엇을 했는지 한 줄로 돌려준다. 이미 떠 있으면 그대로 둔다.
///
/// Python처럼 백엔드(또는 `--reload` 감시 프로세스)가 꺼져도 같이 꺼지지 않게 떼어 놓는다.
/// `libc` 없이 세션 분리(`start_new_session`)를 못 하므로 `kill_on_drop(false)`으로 남기고
/// 자식으로 딸려 죽는 환경에서는 `scripts/start_llm.sh`를 직접 띄우라고 안내한다 (주석 명시).
/// 로그는 `.llm/llama-server.log`에 덧붙인다.
pub async fn start_server(settings: &Settings, paths: &LlmPaths) -> String {
    let _ = std::fs::remove_file(stopped_file(paths));
    if is_healthy(&settings.llm_base_url).await {
        return "이미 떠 있음".to_string();
    }
    if let Some(pid) = running_pid(paths) {
        // 띄운 지 얼마 안 돼 아직 health에 답하지 않는 중
        // (--reload로 백엔드가 곧바로 다시 켜진 경우).
        return format!("켜지는 중 (pid {pid})");
    }
    if cfg!(windows) {
        return start_windows(settings, paths).await;
    }
    if !paths.script.is_file() {
        return format!("스크립트가 없음: {}", paths.script.display());
    }
    if std::fs::create_dir_all(&paths.state_dir).is_err() {
        return format!("상태 폴더를 만들지 못함: {}", paths.state_dir.display());
    }
    let mut child = tokio::process::Command::new("bash");
    child
        .arg(paths.script.as_os_str())
        .current_dir(&paths.root)
        .env("LLM_PORT", port_of(&settings.llm_base_url).to_string())
        .stdin(Stdio::null())
        .stdout(log_file_stdio(&paths.log_file))
        .stderr(log_file_stdio(&paths.log_file));
    child.kill_on_drop(false);
    match child.spawn() {
        Ok(child) => {
            let Some(id) = child.id() else {
                return "띄웠으나 번호를 알 수 없음".to_string();
            };
            if std::fs::write(&paths.pid_file, id.to_string()).is_err() {
                return format!(
                    "띄웠으나 pid 파일을 쓰지 못함: {}",
                    paths.pid_file.display()
                );
            }
            format!("띄움 (pid {id}, 로그 {})", log_name(paths))
        }
        Err(e) => format!("띄우기 실패: {e}"),
    }
}

/// 로그 파일을 자식의 출력으로 쓴다 (stdout·stderr 모두 덧붙임).
fn log_file_stdio(path: &Path) -> Stdio {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null())
}

/// Windows: llama-server를 PATH에서 찾아 직접 띈다. `start_llm.ps1`과 같은 인자.
/// Windows에서 실행 검증하지 않음.
#[cfg(windows)]
async fn start_windows(settings: &Settings, paths: &LlmPaths) -> String {
    use std::os::windows::process::CommandExt as _;

    let Some(exe) = find_on_path("llama-server") else {
        return "llama-server가 없음 — winget install llama.cpp (설치 후 터미널을 다시 여세요)"
            .to_string();
    };
    if std::fs::create_dir_all(&paths.state_dir).is_err() {
        return format!("상태 폴더를 만들지 못함: {}", paths.state_dir.display());
    }
    let models_max =
        std::env::var("LLM_MODELS_MAX").unwrap_or_else(|_| MODELS_MAX_DEFAULT.to_string());
    let mut child = tokio::process::Command::new(exe);
    child
        .args([
            "--models-preset",
            &paths.presets.to_string_lossy().to_string(),
            "--models-max",
            &models_max,
            "--host",
            "127.0.0.1",
            "--port",
            &port_of(&settings.llm_base_url).to_string(),
        ])
        .current_dir(&paths.root)
        .stdin(Stdio::null())
        .stdout(log_file_stdio(&paths.log_file))
        .stderr(log_file_stdio(&paths.log_file));
    // 콘솔 없이 떼어 놓는다 — 백엔드가 꺼져도 같이 꺼지지 않게
    // (POSIX의 start_new_session과 같은 역할).
    const DETACHED_PROCESS: u32 = 0x00000008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x00020000;
    child.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    child.kill_on_drop(false);
    match child.spawn() {
        Ok(child) => {
            let Some(id) = child.id() else {
                return "띄웠으나 번호를 알 수 없음".to_string();
            };
            if std::fs::write(&paths.pid_file, id.to_string()).is_err() {
                return format!(
                    "띄웠으나 pid 파일을 쓰지 못함: {}",
                    paths.pid_file.display()
                );
            }
            format!("띄움 (pid {id}, 로그 {})", log_name(paths))
        }
        Err(e) => format!("띄우기 실패: {e}"),
    }
}

/// Unix 빌드에서 쓰지 않는 자리 (cfg로만 둔다).
#[cfg(not(windows))]
async fn start_windows(settings: &Settings, paths: &LlmPaths) -> String {
    let _ = (settings, paths);
    "Windows에서만 동작함".to_string()
}

/// 현재 상태 한 줄 (`{주소} {응답함|응답 없음}` + 우리가 띄운 서버 번호).
pub async fn status_text(settings: &Settings, paths: &LlmPaths) -> String {
    let health = if is_healthy(&settings.llm_base_url).await {
        "응답함"
    } else {
        "응답 없음"
    };
    let base = format!("{} {health}", root_url(&settings.llm_base_url));
    match running_pid(paths) {
        Some(pid) => format!("{base}, 우리가 띄운 서버 pid {pid}"),
        None => base,
    }
}

/// 로그 경로 짧은 표시 (`STATE_DIR`이 저장소 밖이면 전체 경로).
pub fn log_name(paths: &LlmPaths) -> String {
    match paths.log_file.strip_prefix(&paths.root) {
        Ok(rel) => rel.display().to_string(),
        Err(_) => paths.log_file.display().to_string(),
    }
}

/// 파일 수정 시각 (초). 없으면 0.
pub fn mtime(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 미리 올리기를 다시 할지 정하는 표시: 주소·모델 이름·모델 묶음 파일 수정 시각.
pub fn ready_key(base_url: &str, models: &[String], models_mtime: u64, local_mtime: u64) -> String {
    format!(
        "{} {} {models_mtime} {local_mtime}",
        root_url(base_url),
        models.join(" "),
    )
}

/// `ready_key`를 파일 시각까지 읽어 만든다.
pub fn ready_key_for(settings: &Settings, models: &[String], paths: &LlmPaths) -> String {
    ready_key(
        &settings.llm_base_url,
        models,
        mtime(&paths.models_file),
        mtime(&paths.models_local_file),
    )
}

/// 기계별 조절 파일(`models.local.jsonc`)을 읽는다. 없거나 모양이 다르면 빈 칸표.
pub fn read_local_file(path: &Path) -> Map<String, Value> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return Map::new(),
    };
    match loads_jsonc(&text) {
        Ok(data) => data
            .get("models")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default(),
        Err(_) => Map::new(),
    }
}

/// 조절된 값을 기계별 파일에 남긴다 (git에 올리지 않음, `models.jsonc`는 손대지 않음).
/// 같이 그때 기계 전체 메모리도 적는다 — 기계가 바뀌면 다음 시작 때 조절값을 무시하고 다시 잰다.
pub fn write_local_file(path: &Path, name: &str, layers: i64) {
    let mut data = match std::fs::read_to_string(path) {
        Ok(text) => loads_jsonc(&text).unwrap_or(Value::Object(Map::new())),
        Err(_) => Value::Object(Map::new()),
    };
    if !data.is_object() {
        data = Value::Object(Map::new());
    }
    let Value::Object(root) = &mut data else {
        return;
    };
    let models = root
        .entry("models".to_string())
        .or_insert(Value::Object(Map::new()));
    let Some(models) = models.as_object_mut() else {
        return;
    };
    let entry = models
        .entry(name.to_string())
        .or_insert(Value::Object(Map::new()));
    let Some(entry) = entry.as_object_mut() else {
        return;
    };
    let server = entry
        .entry("server".to_string())
        .or_insert(Value::Object(Map::new()));
    let Some(server) = server.as_object_mut() else {
        return;
    };
    let options = server
        .entry("options".to_string())
        .or_insert(Value::Object(Map::new()));
    let Some(options) = options.as_object_mut() else {
        return;
    };
    options.remove("gpu");
    options.insert(
        "n-gpu-layers".to_string(),
        Value::Number(serde_json::Number::from(layers)),
    );
    if let Some(ram) = system_ram_total() {
        root.insert("system".to_string(), serde_json::json!({"ram_total": ram}));
    }
    let text = serde_json::to_string_pretty(&data).unwrap_or_else(|_| "{}".to_string()) + "\n";
    if std::fs::write(path, text).is_err() {
        tracing::warn!("조절값을 기록하지 못함: {}", path.display());
    }
}

/// 물리 메모리 전체 바이트 수 (macOS·Linux). 모르면 None (Windows도 None).
pub fn system_ram_total() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
                return Some(kb * 1024);
            }
        }
        None
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        // Windows는 메모리 조회를 하지 않는다. Windows에서 실행 검증하지 않음.
        None
    }
}

/// 조절값을 버린다 (다음 조절 때 다시 잰다). 올리기 실패한 모델의 낡은 값을 버릴 때 쓴다.
pub fn drop_tuned(path: &Path, names: &[String]) {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return,
    };
    let mut data = match loads_jsonc(&text) {
        Ok(data) => data,
        Err(_) => return,
    };
    let Some(models) = data.get_mut("models").and_then(|v| v.as_object_mut()) else {
        return;
    };
    let dropped: Vec<String> = names
        .iter()
        .filter(|n| models.contains_key(n.as_str()))
        .cloned()
        .collect();
    for name in &dropped {
        models.remove(name);
    }
    if dropped.is_empty() {
        return;
    }
    let text = serde_json::to_string_pretty(&data).unwrap_or_else(|_| "{}".to_string()) + "\n";
    if std::fs::write(path, text).is_ok() {
        tracing::info!("조절값 버림 (다음에 다시 조절): {}", dropped.join(", "));
    }
}

/// 짧은 진단용 HTTP 클라이언트 (실패하면 None 자리에 맞는 기본값을 쓴다).
fn probe_client(timeout_secs: f64) -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs_f64(timeout_secs.max(0.1)))
        .build()
        .ok()
}

/// 라우터 `/models`의 `data` 목록. 묻지 못하면 None.
async fn models_data(root: &str, timeout_secs: f64) -> Option<Vec<Value>> {
    let client = probe_client(timeout_secs)?;
    let res = client.get(format!("{root}/models")).send().await.ok()?;
    if res.status() != reqwest::StatusCode::OK {
        return None;
    }
    let body: Value = res.json().await.ok()?;
    body.get("data")?.as_array().cloned()
}

/// llama 라우터의 모델 상태 (`'loaded'`·`'loading'`·`'unloaded'` …).
/// 목록에 없거나 묻지 못하면 None.
pub async fn model_state(root: &str, model: &str) -> Option<String> {
    let data = models_data(root, 10.0).await?;
    data.iter().find_map(|item| {
        if item.get("id").and_then(Value::as_str) == Some(model) {
            item.get("status")
                .and_then(|s| s.get("value"))
                .and_then(Value::as_str)
                .map(str::to_string)
        } else {
            None
        }
    })
}

/// 라우터가 자식 실패를 알렸는지 (`unloaded` + `status.failed`).
/// 낡은 표시일 수 있어 `loading`을 본 뒤에만 믿는다.
pub async fn model_failed(root: &str, model: &str) -> bool {
    let Some(data) = models_data(root, 10.0).await else {
        return false;
    };
    data.iter().any(|item| {
        item.get("id").and_then(Value::as_str) == Some(model)
            && item
                .get("status")
                .and_then(|s| s.get("failed"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
    })
}

/// llama 라우터가 내놓는 모델 이름들 (`scripts/llm-models.ini` 섹션 등). 묻지 못하면 None.
pub async fn served_models(base_url: &str) -> Option<HashSet<String>> {
    let data = models_data(&root_url(base_url), 5.0).await?;
    Some(
        data.iter()
            .filter_map(|item| item.get("id").and_then(Value::as_str).map(str::to_string))
            .collect(),
    )
}

/// llama 서버가 켜지기를 기다린다.
async fn wait_server(base_url: &str) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(WAIT_SERVER_SECONDS);
    while tokio::time::Instant::now() < deadline {
        if is_healthy(base_url).await {
            return true;
        }
        tokio::time::sleep(Duration::from_secs_f64(POLL_SECONDS)).await;
    }
    false
}

/// 같은 라우터에서 지금 `loading` 중인 다른 모델들. 묻지 못하면 빈 목록(차단 없음으로 본다).
async fn other_loading_models(root: &str, model: &str) -> Vec<String> {
    let Some(data) = models_data(root, 10.0).await else {
        return Vec::new();
    };
    data.iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?;
            if id == model {
                return None;
            }
            if item
                .get("status")
                .and_then(|s| s.get("value"))
                .and_then(Value::as_str)
                == Some("loading")
            {
                Some(id.to_string())
            } else {
                None
            }
        })
        .collect()
}

/// `POST /models/load` 거부 중 'model limit reached'류인지. 상태코드+본문으로 본다.
pub fn is_limit_error(status: u16, body: &str) -> bool {
    if status < 400 {
        return false;
    }
    let low = body.to_lowercase();
    low.contains("model limit") || low.contains("limit reached") || low.contains("try again later")
}

/// 모델을 올린다(파일이 없으면 llama 서버가 받는다).
/// 이미 올라가 있거나 받는 중이면 기다리기만 한다.
/// `paths`는 자식 현황(`model_processes`)을 물을 때 쓴다.
pub async fn ensure_model(root: &str, model: &str, paths: &LlmPaths) -> bool {
    let state = model_state(root, model).await;
    if state.as_deref() == Some("loaded") {
        return true;
    }
    if state.is_none() {
        tracing::warn!(
            "llama 서버 모델 목록에 '{model}'가 없음 — models.jsonc의 models 이름을 확인하세요"
        );
        return false;
    }
    let started = tokio::time::Instant::now();
    let deadline = started + Duration::from_secs(WAIT_MODEL_SECONDS);
    let mut seen_loading = state.as_deref() == Some("loading");
    let mut logged_waiting: HashSet<String> = HashSet::new();
    let mut last_beat = Duration::ZERO;
    // 다른 모델 로딩 때문에 기다린 시간. 60초 조기 실패 판정에서 뺀다.
    let mut blocked = Duration::ZERO;
    let mut need_post = !seen_loading;
    if need_post {
        tracing::info!(
            "모델 '{model}' 준비 시작 (처음이면 Hugging Face에서 받느라 몇 분 걸릴 수 있음)"
        );
    }
    while need_post {
        // POST 전에 다른 모델이 loading 중이면 끝날 때까지 기다렸다가 요청한다 (전체 상한 공유).
        let cur = model_state(root, model).await;
        if cur.as_deref() == Some("loaded") {
            tracing::info!(
                "모델 '{model}' 준비됨 ({:.0}초)",
                started.elapsed().as_secs_f64()
            );
            return true;
        }
        if cur.as_deref() == Some("loading") {
            seen_loading = true;
            break;
        }
        let others = other_loading_models(root, model).await;
        if !others.is_empty() {
            for other in &others {
                if logged_waiting.insert(other.clone()) {
                    tracing::info!("모델 '{other}'가 로딩 중이라 '{model}' 올리기를 기다림");
                }
            }
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!(
                    "모델 '{model}' 준비가 {}분 안에 끝나지 않음",
                    WAIT_MODEL_SECONDS / 60
                );
                return false;
            }
            heartbeat(root, model, started, &mut last_beat, None).await;
            tokio::time::sleep(Duration::from_secs_f64(POLL_SECONDS)).await;
            blocked += Duration::from_secs_f64(POLL_SECONDS);
            continue;
        }
        let (status, body) = post_load(root, model).await;
        if is_limit_error(status, &body) {
            // 겹침으로 거부됨 — 다른 모델 로딩이 끝나면 다시 요청한다 (전체 상한 공유).
            tracing::info!(
                "모델 '{model}' 올리기가 거부됨(다른 모델 로딩 중) — 로딩이 끝나면 다시 요청함"
            );
            if other_loading_models(root, model).await.is_empty() {
                // 로딩 중인 모델이 없는데도 거부되면 바로 돌지 않고 한 간격 쉰다.
                if tokio::time::Instant::now() >= deadline {
                    tracing::warn!(
                        "모델 '{model}' 준비가 {}분 안에 끝나지 않음",
                        WAIT_MODEL_SECONDS / 60
                    );
                    return false;
                }
                tokio::time::sleep(Duration::from_secs_f64(POLL_SECONDS)).await;
            }
            continue;
        }
        if !(200..300).contains(&status) {
            tracing::warn!("모델 '{model}' 올리기 요청 실패: HTTP {status}");
            return false;
        }
        need_post = false;
    }
    let mut peak_rss_mb: u64 = 0;
    while tokio::time::Instant::now() < deadline {
        let state = model_state(root, model).await;
        if let Some(child) = model_processes(None, paths).get(model) {
            peak_rss_mb = peak_rss_mb.max(child.rss_mb);
        }
        if state.as_deref() == Some("loaded") {
            ready_log(model, started, peak_rss_mb);
            return true;
        }
        if state.as_deref() == Some("loading") {
            seen_loading = true;
        } else {
            let others = other_loading_models(root, model).await;
            if !others.is_empty() {
                for other in &others {
                    if logged_waiting.insert(other.clone()) {
                        tracing::info!("모델 '{other}'가 로딩 중이라 '{model}' 올리기를 기다림");
                    }
                }
            } else if seen_loading && model_failed(root, model).await {
                // 라우터가 자식 실패를 바로 알림 (unloaded + failed) — 60초를 기다리지 않는다.
                fail_log(model, state.as_deref(), peak_rss_mb, true);
                return false;
            } else if seen_loading || started.elapsed() - blocked > Duration::from_secs(60) {
                // 아무것도 로딩 중이 아닌데 대상이 60초 넘게 loading에 안 들어가면 그만둔다.
                fail_log(model, state.as_deref(), peak_rss_mb, false);
                return false;
            }
            if !others.is_empty() {
                heartbeat(root, model, started, &mut last_beat, Some(peak_rss_mb)).await;
                tokio::time::sleep(Duration::from_secs_f64(POLL_SECONDS)).await;
                blocked += Duration::from_secs_f64(POLL_SECONDS);
                continue;
            }
        }
        heartbeat(root, model, started, &mut last_beat, Some(peak_rss_mb)).await;
        tokio::time::sleep(Duration::from_secs_f64(POLL_SECONDS)).await;
    }
    tracing::warn!(
        "모델 '{model}' 준비가 {}분 안에 끝나지 않음",
        WAIT_MODEL_SECONDS / 60
    );
    false
}

/// `POST {root}/models/load` → (상태코드, 본문). 묻지 못하면 (0, 빈 글).
async fn post_load(root: &str, model: &str) -> (u16, String) {
    let Some(client) = probe_client(30.0) else {
        return (0, String::new());
    };
    let res = client
        .post(format!("{root}/models/load"))
        .json(&serde_json::json!({"model": model}))
        .send()
        .await;
    match res {
        Ok(res) => {
            let status = res.status().as_u16();
            let body = res.text().await.unwrap_or_default();
            (status, body)
        }
        Err(e) => {
            // 겹침 거부가 응답에 실려 올 수 있다 (Python의 HTTPError.response 자리).
            (0, e.to_string())
        }
    }
}

/// 경과 알림 (15초마다).
async fn heartbeat(
    _root: &str,
    model: &str,
    started: tokio::time::Instant,
    last_beat: &mut Duration,
    peak_rss_mb: Option<u64>,
) {
    if started.elapsed() - *last_beat >= Duration::from_secs_f64(HEARTBEAT_SECONDS) {
        *last_beat = started.elapsed();
        let secs = last_beat.as_secs_f64();
        match peak_rss_mb {
            Some(rss) => tracing::info!("모델 '{model}' 준비 중 ({secs:.0}초, RSS {rss}MB)"),
            None => tracing::info!("모델 '{model}' 준비 중 ({secs:.0}초)"),
        }
    }
}

/// 준비됨 알림.
fn ready_log(model: &str, started: tokio::time::Instant, peak_rss_mb: u64) {
    let secs = started.elapsed().as_secs_f64();
    if peak_rss_mb > 0 {
        tracing::info!("모델 '{model}' 준비됨 ({secs:.0}초, RSS {peak_rss_mb}MB)");
    } else {
        tracing::info!("모델 '{model}' 준비됨 ({secs:.0}초)");
    }
}

/// 이번 실행에서 올릴 모델 목록 (preload 순서대로, mock 부분은 뺀다).
pub fn wanted_models(settings: &Settings, order: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = order.iter();
    let embed = rest.next();
    if !settings.is_mock("embedding")
        && let Some(first) = embed
    {
        out.push(first.clone());
    }
    if !settings.is_mock("llm") {
        for name in rest {
            if !out.contains(name) {
                out.push(name.clone());
            }
        }
    }
    out
}

/// models-ready 표시가 맞고 마지막 모델이 라우터에 올라가 있을 때만 true.
///
/// 한 번에 하나만 올리므로(`--models-max 1`) 끝난 뒤 남는 건 마지막(기본 채팅) 모델뿐이다.
/// 재부팅 등으로 라우터가 비었으면 false를 돌려 다시 올린다.
pub async fn ready_ok(settings: &Settings, models: &[String], paths: &LlmPaths) -> bool {
    let key = match std::fs::read_to_string(&paths.ready_file) {
        Ok(text) => text.trim().to_string(),
        Err(_) => return false,
    };
    if key != ready_key_for(settings, models, paths) {
        return false;
    }
    if !is_healthy(&settings.llm_base_url).await {
        return false;
    }
    let Some(data) = models_data(&root_url(&settings.llm_base_url), 10.0).await else {
        return false;
    };
    let mut loaded: HashSet<String> = HashSet::new();
    for item in &data {
        if item
            .get("status")
            .and_then(|s| s.get("value"))
            .and_then(Value::as_str)
            != Some("loaded")
        {
            continue;
        }
        if let Some(id) = item.get("id").and_then(Value::as_str) {
            loaded.insert(id.to_string());
        }
        if let Some(aliases) = item.get("aliases").and_then(Value::as_array) {
            for alias in aliases {
                if let Some(name) = alias.as_str() {
                    loaded.insert(name.to_string());
                }
            }
        }
    }
    models.last().is_some_and(|last| loaded.contains(last))
}

/// 쓸 모델들을 미리 올린다(파일이 없으면 받음). 목록을 비우면 `models.jsonc` 순서대로.
///
/// 순서: 임베딩 → 같이 쓰는 모델(받아 두기만) → 기본 채팅 모델. 한 번에 하나만 올리므로
/// 마지막에 올린 기본 채팅 모델이 메모리에 남아 첫 질문을 바로 받는다.
pub async fn preload(settings: &Settings, paths: &LlmPaths, models: Option<Vec<String>>) -> String {
    let order = match preload_order(&paths.models_file) {
        Ok(order) => order,
        Err(e) => return format!("모델 순서를 읽지 못함: {}", e.message),
    };
    let wanted = match models {
        Some(list) => wanted_models(settings, &list),
        None => wanted_models(settings, &order),
    };
    preload_inner(settings, paths, &wanted).await.0
}

/// 미리 올리고 (결과 문장, 실패한 모델)을 돌려준다. `ensure`의 재시도가 실패 목록을 쓴다.
async fn preload_inner(
    settings: &Settings,
    paths: &LlmPaths,
    models: &[String],
) -> (String, Vec<String>) {
    if models.is_empty() {
        return ("mock이라 건너뜀".to_string(), Vec::new());
    }
    if ready_ok(settings, models, paths).await {
        return ("이미 준비됨".to_string(), Vec::new());
    }
    if !wait_server(&settings.llm_base_url).await {
        return ("llama 서버가 응답하지 않아 건너뜀".to_string(), Vec::new());
    }
    let root = root_url(&settings.llm_base_url);
    let mut failed = Vec::new();
    for model in models {
        if !ensure_model(&root, model, paths).await {
            failed.push(model.clone());
        }
    }
    if !failed.is_empty() {
        return (format!("준비 못 함: {}", failed.join(", ")), failed);
    }
    if std::fs::create_dir_all(&paths.state_dir).is_err() {
        return ("준비됐으나 표시를 남기지 못함".to_string(), Vec::new());
    }
    let key = ready_key_for(settings, models, paths);
    if std::fs::write(&paths.ready_file, key).is_err() {
        return ("준비됐으나 표시를 남기지 못함".to_string(), Vec::new());
    }
    (format!("준비됨: {}", models.join(", ")), Vec::new())
}

/// 한 모델의 조절 계획.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunePlan {
    /// 이미 조절됨 (기계별 파일에 있음).
    AlreadyTuned,
    /// 로컬 파일(`file-path`) 모델인데 파일이 없음 — 레이어를 낮춰도 소용없음.
    FileMissing,
    /// CPU만 (GPU를 안 켬).
    CpuOnly,
    /// 낮춰 가며 시도. `committed`는 `n-gpu-layers` 직접 지정 여부
    /// (직접 지정은 첫 후보 그대로면 "지정값 그대로").
    Tune {
        candidates: Vec<i64>,
        committed: bool,
    },
}

/// 모델 묶음의 서버 옵션으로 조절 계획을 정한다.
/// `known`은 기계별 파일에 이미 있음, `file_exists`는 `file-path` 파일이 있음.
pub fn tune_plan(options: &Value, known: bool, file_exists: bool) -> TunePlan {
    if known {
        return TunePlan::AlreadyTuned;
    }
    if options.get("file-path").is_some() && !file_exists {
        return TunePlan::FileMissing;
    }
    if options.get("gpu").and_then(Value::as_bool) == Some(true) {
        return TunePlan::Tune {
            candidates: TUNE_STEPS.to_vec(),
            committed: false,
        };
    }
    if let Some(explicit) = options.get("n-gpu-layers").and_then(strict_nonneg_int) {
        let mut candidates = vec![explicit];
        candidates.extend(TUNE_STEPS.iter().copied().filter(|s| *s < explicit));
        return TunePlan::Tune {
            candidates,
            committed: true,
        };
    }
    TunePlan::CpuOnly
}

/// 0 이상 정수만 받는다 (`bool`은 제외).
fn strict_nonneg_int(value: &Value) -> Option<i64> {
    let n = value.as_i64()?;
    if n >= 0 { Some(n) } else { None }
}

/// `~`로 시작하는 경로를 홈으로 푼다 (Python `os.path.expanduser` 자리).
fn expand_user(text: &str) -> String {
    if (text == "~" || text.starts_with("~/"))
        && let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        return format!("{home}{}", &text[1..]);
    }
    text.to_string()
}

/// ini를 만들 묶음 복사본: 해당 모델만 레이어 수 직접 지정 (`gpu` 약식은 뺀다). 받는 곳은 그대로 둔다.
fn packs_with_layers(packs: &Map<String, Value>, name: &str, layers: i64) -> Map<String, Value> {
    let mut out = packs.clone();
    if let Some(pack) = out.get_mut(name).and_then(|v| v.as_object_mut()) {
        let server = pack
            .entry("server".to_string())
            .or_insert(Value::Object(Map::new()));
        if let Some(server) = server.as_object_mut() {
            let options = server
                .entry("options".to_string())
                .or_insert(Value::Object(Map::new()));
            if let Some(options) = options.as_object_mut() {
                options.remove("gpu");
                options.insert(
                    "n-gpu-layers".to_string(),
                    Value::Number(serde_json::Number::from(layers)),
                );
            }
        }
    }
    out
}

/// ini를 쓴다.
fn write_presets(paths: &LlmPaths, packs: &Map<String, Value>) -> Result<(), String> {
    let text = render_ini(packs).map_err(|e| format!("ini를 만들지 못함: {}", e.message))?;
    std::fs::write(&paths.presets, text)
        .map_err(|e| format!("ini를 쓰지 못함 ({}): {e}", paths.presets.display()))
}

/// ini를 바꿨으니 서버를 껐다 켠다. 못 띄우면 false.
async fn restart_server(settings: &Settings, paths: &LlmPaths) -> bool {
    stop_server(paths);
    start_server(settings, paths).await;
    wait_server(&settings.llm_base_url).await
}

/// 모델마다 VRAM에 맞는 GPU 레이어 수를 정한다. 전부(999)부터 조금씩 낮춰 올리고, 되면 기계별 파일에 남긴다.
///
/// 이미 조절된 모델·GPU를 안 켠 모델은 건너뛴다. 전부(999)로 된 값도 남겨 다음부터 건너뛴다.
/// 로컬 파일(`file-path`) 모델은 파일이 없으면 바로 실패로 적는다 (레이어를 낮춰도 소용없기 때문).
/// 올리다가 넘치면 서버는 살아 있고 올리기만 실패하므로 안전하다.
pub async fn tune(settings: &Settings, paths: &LlmPaths, models: Option<Vec<String>>) -> String {
    let packs = match load_packs(&paths.models_file) {
        Ok(packs) => packs,
        Err(e) => return format!("모델 묶음을 읽지 못함: {}", e.message),
    };
    let order = match preload_order(&paths.models_file) {
        Ok(order) => order,
        Err(e) => return format!("모델 순서를 읽지 못함: {}", e.message),
    };
    let names = models.unwrap_or(order);
    let local = read_local_file(&paths.models_local_file);
    let recorded_ram = loads_jsonc_local_ram(&paths.models_local_file);
    let current_ram = system_ram_total();
    // 기계가 바뀌면 조절값을 무시하고 다시 잰다.
    let known_models: HashSet<&str> =
        if recorded_ram.is_some() && current_ram.is_some() && recorded_ram != current_ram {
            if let (Some(before), Some(now)) = (recorded_ram, current_ram) {
                tracing::info!(
                    "기계 메모리가 달라짐 (기록 {}GB → 지금 {}GB) — 조절값을 무시하고 다시 잰다",
                    before / 1024 / 1024 / 1024,
                    now / 1024 / 1024 / 1024,
                );
            }
            HashSet::new()
        } else {
            local.keys().map(String::as_str).collect()
        };
    let mut results = Vec::new();
    for name in &names {
        let options = packs
            .get(name)
            .and_then(|p| p.get("server"))
            .and_then(|s| s.get("options"));
        let file_exists = options
            .and_then(|o| o.get("file-path"))
            .and_then(Value::as_str)
            .is_none_or(|p| {
                let expanded = expand_user(p);
                Path::new(&expanded).exists()
            });
        // 기계가 바뀐 경우 `local`에는 있어도 `known_models`에는 없어 다시 잰다.
        let plan = tune_plan(
            options.unwrap_or(&Value::Null),
            known_models.contains(name.as_str()),
            file_exists,
        );
        match plan {
            TunePlan::AlreadyTuned => {
                results.push(format!("{name}: 이미 조절됨"));
            }
            TunePlan::FileMissing => {
                results.push(format!("{name}: 파일 없음"));
            }
            TunePlan::CpuOnly => {
                results.push(format!("{name}: CPU만"));
            }
            TunePlan::Tune {
                candidates,
                committed,
            } => {
                let first = candidates.first().copied().unwrap_or(0);
                let mut tuned: Option<i64> = None;
                let mut dead = false;
                for layers in candidates {
                    tracing::info!("모델 '{name}' 조절: GPU 레이어 {layers} 시도");
                    let varied = packs_with_layers(&packs, name, layers);
                    if write_presets(paths, &varied).is_err() {
                        results.push(format!("{name}: ini를 쓰지 못함"));
                        dead = true;
                        break;
                    }
                    if !restart_server(settings, paths).await {
                        results.push(format!("{name}: 서버를 못 띄움"));
                        dead = true;
                        break;
                    }
                    if ensure_model(&root_url(&settings.llm_base_url), name, paths).await {
                        tuned = Some(layers);
                        break;
                    }
                    tracing::info!("모델 '{name}' 레이어 {layers} 실패 → 낮춰서 다시 시도");
                }
                if dead {
                    // 서버를 못 띄움은 이미 적었다.
                } else if let Some(layers) = tuned {
                    if committed && layers == first {
                        results.push(format!("{name}: 지정값 그대로"));
                    } else if layers == 999 {
                        write_local_file(&paths.models_local_file, name, 999);
                        results.push(format!("{name}: 전부 GPU로"));
                    } else {
                        write_local_file(&paths.models_local_file, name, layers);
                        results.push(format!("{name}: {layers}개 레이어로 조절됨"));
                    }
                } else {
                    results.push(format!("{name}: 올리기 실패"));
                }
            }
        }
    }
    results.join("\n")
}

/// 기계별 파일에 적힌 전체 메모리 (`system.ram_total`). 없으면 None.
fn loads_jsonc_local_ram(path: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(path).ok()?;
    loads_jsonc(&text)
        .ok()?
        .get("system")?
        .get("ram_total")?
        .as_u64()
}

/// 백엔드 실행 전 준비: ini 만들기 + 모델 확인·받기. 조절이 필요한 모델은 VRAM에 맞게 낮춰 둔다.
///
/// 이미 준비됐으면(READY 표시가 맞으면) 조절·올리기를 통째로 건너뛴다.
pub async fn ensure(settings: &Settings, paths: &LlmPaths) -> String {
    let packs = match load_packs(&paths.models_file) {
        Ok(packs) => packs,
        Err(e) => return format!("모델 묶음을 읽지 못함: {}", e.message),
    };
    if let Err(e) = write_presets(paths, &packs) {
        return e;
    }
    start_server(settings, paths).await;
    let order = match preload_order(&paths.models_file) {
        Ok(order) => order,
        Err(e) => return format!("모델 순서를 읽지 못함: {}", e.message),
    };
    let models = wanted_models(settings, &order);
    if models.is_empty() {
        return "mock이라 건너뜀".to_string();
    }
    if ready_ok(settings, &models, paths).await {
        return "이미 준비됨".to_string();
    }
    let tuned = tune(settings, paths, Some(models.clone())).await;
    let (ready, failed) = preload_inner(settings, paths, &models).await;
    if failed.is_empty() {
        return format!("{tuned}\n{ready}");
    }
    // 낡은 조절값으로 실패하면 버리고 한 번만 다시 잰다 (같은 실행에서 바로 회복).
    drop_tuned(&paths.models_local_file, &failed);
    tracing::info!("올리기 실패한 모델을 다시 조절한다: {}", failed.join(", "));
    let tuned2 = tune(settings, paths, Some(models.clone())).await;
    let (ready2, _) = preload_inner(settings, paths, &models).await;
    format!("{tuned}\n{tuned2}\n{ready2}")
}

/// `models.jsonc`가 바뀌었으면 ini를 다시 만든다. 내용은 같으면 손대지 않는다.
///
/// jsonc만 고치고 ensure를 잊은 채 백엔드를 켜도 서버가 옛날 설정으로 뜨는 일을 막는다.
/// 무겁지 않아서(주석 몇 줄 읽기) 매 시작 때 해도 된다. 실패해도 백엔드는 켠다.
pub fn sync_presets(paths: &LlmPaths) {
    let packs = match load_packs(&paths.models_file) {
        Ok(packs) => packs,
        Err(e) => {
            tracing::warn!(
                "llama 프리셋 동기화 실패 — scripts/ensure_models.py를 직접 실행하세요: {}",
                e.message
            );
            return;
        }
    };
    let text = match render_ini(&packs) {
        Ok(text) => text,
        Err(e) => {
            tracing::warn!(
                "llama 프리셋 동기화 실패 — scripts/ensure_models.py를 직접 실행하세요: {}",
                e.message
            );
            return;
        }
    };
    let same = std::fs::read_to_string(&paths.presets)
        .map(|old| old == text)
        .unwrap_or(false);
    if !same && let Err(e) = std::fs::write(&paths.presets, text) {
        tracing::warn!(
            "llama 프리셋 동기화 실패 — scripts/ensure_models.py를 직접 실행하세요: {e}"
        );
        return;
    }
    if !same {
        tracing::info!("llama 프리셋 다시 만듦 (models.jsonc 변경)");
    }
}

/// 백엔드 시작 때 부른다. AI를 mock으로 쓰면 아무것도 하지 않는다.
///
/// `wait_for_models`가 true면 모델 조절(VRAM 맞춤)까지 다 끝날 때까지 기다렸다가 돌아온다
/// (서버가 뜨기 전에 준비를 끝낼 때). false면 뒤에서 조절·받는다.
/// Python은 llama-server가 없을 때 프로세스를 끝내지만(`sys.exit`),
/// Rust 라이브러리는 종료 문구만 돌려주고 끝내기는 호출하는 쪽에 맡긴다.
/// 뒤에서 돌릴 때는 `tokio::spawn`으로 띄운다 (Python 데몬 스레드 자리).
pub async fn autostart(settings: &Settings, paths: &LlmPaths, wait_for_models: bool) -> String {
    if settings.is_mock("llm") && settings.is_mock("embedding") {
        return "mock이라 건너뜀".to_string();
    }
    sync_presets(paths);
    if !is_healthy(&settings.llm_base_url).await {
        if find_on_path("llama-server").is_none() {
            return "종료: llama-server가 없음 — macOS: brew install llama.cpp / Windows: winget install llama.cpp (직접 깔았으면 PATH 확인)".to_string();
        }
        let msg = start_server(settings, paths).await;
        tracing::info!("llama 서버 자동 실행: {msg}");
    }
    if wait_for_models {
        tracing::info!("모델 준비: {}", ensure(settings, paths).await);
    } else {
        // 기본 모델은 뒤에서 받고 올린다 (몇 GB를 받는 동안 백엔드 시작을 붙잡지 않게).
        let owned = settings.clone();
        let paths = paths.clone();
        tokio::spawn(async move {
            tracing::info!("기본 모델 미리 올리기: {}", ensure(&owned, &paths).await);
        });
    }
    "자동 실행 확인함".to_string()
}

/// 그 번호가 정말 llama 서버인지. 컴퓨터를 다시 켜면 예전 번호를 다른 프로그램이 쓸 수 있어
/// 끄기 전에 확인한다. Python `_is_llama`와 같음.
pub fn is_llama(pid: u32, paths: &LlmPaths) -> bool {
    let text = if cfg!(windows) {
        // Windows에서 실행 검증하지 않음.
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output();
        match out {
            Ok(out) => String::from_utf8_lossy(&out.stdout).to_string(),
            Err(_) => return false,
        }
    } else {
        let out = std::process::Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "command="])
            .output();
        match out {
            Ok(out) => String::from_utf8_lossy(&out.stdout).to_string(),
            Err(_) => return false,
        }
    };
    if text.contains("llama") {
        return true;
    }
    paths
        .script
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| text.contains(name))
}

/// 꺼진 llama 서버를 다시 띄우고 기본 채팅 모델을 올린다. 서버가 답하면 true.
/// Python `_revive`와 같음.
pub async fn revive(settings: &Settings, paths: &LlmPaths) -> bool {
    let pid = running_pid(paths);
    if let Some(id) = pid {
        if is_llama(id, paths) {
            tracing::warn!(
                "llama 서버가 응답하지 않아 끄고 다시 켬: {}",
                kill_server(paths)
            );
        } else {
            // 다른 프로그램의 번호 — 건드리지 않고 표시만 지운다.
            let _ = std::fs::remove_file(&paths.pid_file);
        }
    }
    tracing::warn!(
        "llama 서버가 꺼져 있어 다시 켬: {}",
        start_server(settings, paths).await
    );
    if !wait_server(&settings.llm_base_url).await {
        return false;
    }
    let order = match preload_order(&paths.models_file) {
        Ok(order) => order,
        Err(e) => {
            tracing::warn!("모델 순서를 읽지 못해 미리 올리기를 건너뜀: {}", e.message);
            return true;
        }
    };
    let models = wanted_models(settings, &order);
    // 마지막(기본 채팅) 모델만 올린다 — 나머지는 이미 받아 두었고 쓸 때 라우터가 올린다.
    if let Some(last) = models.last() {
        ensure_model(&root_url(&settings.llm_base_url), last, paths).await;
    }
    true
}

/// 다시 켜야 하는 연속 실패 수. 프로세스는 있는데 답이 없을 때(멈춤)는 넉넉히 본다.
/// Python `_watch_loop`의 `HUNG_CHECKS if pid and _is_llama(pid) else DOWN_CHECKS` 자리.
pub fn watch_threshold(running_is_llama: bool) -> u32 {
    if running_is_llama {
        HUNG_CHECKS
    } else {
        DOWN_CHECKS
    }
}

/// 다시 켜기 실패 뒤 쉴 시간 (계속 띄우기를 되풀이하지 않게 두 배씩, 상한까지).
/// Python `retry = min(retry * 2, RETRY_MAX_SECONDS)` 자리.
pub fn next_retry_secs(retry: f64) -> f64 {
    (retry * 2.0).min(RETRY_MAX_SECONDS)
}

/// 지켜보기 중단 손잡이. Python `watch`가 돌려주는 `threading.Event` 자리.
#[derive(Debug, Clone)]
pub struct WatchHandle {
    stop: Arc<AtomicBool>,
}

impl WatchHandle {
    /// 지켜보기를 멈춘다. 이미 멈췄으면 아무 일도 안 한다.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// 멈췄는지.
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// 멈춤 표시를 보며 잔다. 멈추면 true.
async fn sleep_or_stop(secs: f64, stop: &AtomicBool) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs_f64(secs.max(0.0));
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        tokio::time::sleep(remaining.min(Duration::from_secs(1))).await;
        if stop.load(Ordering::Relaxed) {
            return true;
        }
    }
    stop.load(Ordering::Relaxed)
}

/// 켜져 있는 동안 llama 서버를 지켜보다가 꺼지면 다시 켠다 (Python `_watch_loop`와 같음).
async fn watch_loop(settings: Settings, paths: LlmPaths, stop: Arc<AtomicBool>) {
    let mut failures: u32 = 0;
    let mut retry = RETRY_SECONDS;
    loop {
        tokio::time::sleep(Duration::from_secs_f64(WATCH_SECONDS)).await;
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if is_healthy(&settings.llm_base_url).await {
            failures = 0;
            retry = RETRY_SECONDS;
            continue;
        }
        if stopped_file(&paths).exists() {
            // 일부러 끈 것이라 켜져 있는 백엔드가 다시 켜지 않게.
            failures = 0;
            continue;
        }
        failures += 1;
        let hung = running_pid(&paths).is_some_and(|id| is_llama(id, &paths));
        if failures < watch_threshold(hung) {
            continue;
        }
        failures = 0;
        if revive(&settings, &paths).await {
            tracing::info!("llama 서버가 다시 켜짐");
            continue;
        }
        tracing::warn!(
            "llama 서버를 다시 켜지 못함 — {retry:.0}초 뒤 다시 시도 (로그 {})",
            log_name(&paths)
        );
        if sleep_or_stop(retry, &stop).await {
            return;
        }
        retry = next_retry_secs(retry);
    }
}

/// 백엔드가 켜져 있는 동안 llama 서버를 지켜보다가 꺼지면 다시 켠다. 돌려준 손잡이로 멈춘다.
///
/// AI를 mock으로 쓰면 아무것도 하지 않고 손잡이만 돌려준다 (Python `watch`와 같음).
/// `main`의 lifespan에서 켜고 끌 때 쓴다 (배선은 호출하는 쪽에서).
pub fn watch(settings: &Settings, paths: &LlmPaths) -> WatchHandle {
    let handle = WatchHandle {
        stop: Arc::new(AtomicBool::new(false)),
    };
    if settings.is_mock("llm") && settings.is_mock("embedding") {
        return handle;
    }
    let stop = handle.stop.clone();
    let settings = settings.clone();
    let paths = paths.clone();
    tokio::spawn(async move { watch_loop(settings, paths, stop).await });
    handle
}

/// `ps` 한 줄 (pid·ppid·rss·vsz·etime·명령).
#[derive(Debug, Clone)]
struct PsRow {
    pid: u32,
    ppid: u32,
    rss_mb: u64,
    vsz_mb: u64,
    etime: String,
    command: String,
}

/// ps로 프로세스 목록. 없거나 실패하면 빈 목록.
/// Windows는 ps가 없어 손자 감시를 건너뜀 (Windows에서 실행 검증하지 않음).
fn ps_table() -> Vec<PsRow> {
    if cfg!(windows) {
        return Vec::new();
    }
    let out = std::process::Command::new("ps")
        .args(["-ax", "-o", "pid=,ppid=,rss=,vsz=,etime=,command="])
        .output();
    let Ok(out) = out else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let mut rows = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        // 앞 다섯 칸(pid·ppid·rss·vsz·etime) 뒤는 명령 전체다.
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.len() < 6 {
            continue;
        }
        let (Ok(pid), Ok(ppid), Ok(rss), Ok(vsz)) = (
            words[0].parse::<u32>(),
            words[1].parse::<u32>(),
            words[2].parse::<u64>(),
            words[3].parse::<u64>(),
        ) else {
            continue;
        };
        rows.push(PsRow {
            pid,
            ppid,
            rss_mb: rss / 1024,
            vsz_mb: vsz / 1024,
            etime: words[4].to_string(),
            command: words[5..].join(" "),
        });
    }
    rows
}

/// 라우터의 모델별 자식 서버 현황 한 건.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelProc {
    pub pid: u32,
    pub rss_mb: u64,
    pub vsz_mb: u64,
    pub etime: String,
}

/// 라우터 자식(모델별 서버) 현황 {모델 id: 번호·RSS·VSZ}. `--alias`로 구분한다.
///
/// 손자프로세스 감시용: 우리가 직접 띄운 라우터의 자식만 본다. 못 찾으면 빈 칸표.
pub fn model_processes(router_pid: Option<u32>, paths: &LlmPaths) -> BTreeMap<String, ModelProc> {
    let pid = router_pid.or_else(|| running_pid(paths));
    let Some(pid) = pid else {
        return BTreeMap::new();
    };
    let mut found = BTreeMap::new();
    for row in ps_table() {
        if row.ppid != pid {
            continue;
        }
        let Some(alias) = alias_of(&row.command) else {
            continue;
        };
        found.insert(
            alias,
            ModelProc {
                pid: row.pid,
                rss_mb: row.rss_mb,
                vsz_mb: row.vsz_mb,
                etime: row.etime,
            },
        );
    }
    found
}

/// 명령줄의 `--alias 값`을 꺼낸다.
fn alias_of(command: &str) -> Option<String> {
    let mut words = command.split_whitespace();
    while let Some(word) = words.next() {
        if word == "--alias" {
            return words.next().map(str::to_string);
        }
        if let Some(value) = word.strip_prefix("--alias=") {
            return Some(value.to_string());
        }
    }
    None
}

/// 올라 있는 모델별 서버 현황 (손자프로세스). 없으면 그 취지만.
pub fn children(paths: &LlmPaths) -> String {
    let procs = model_processes(None, paths);
    if procs.is_empty() {
        return "실행 중인 모델 없음".to_string();
    }
    procs
        .iter()
        .map(|(name, p)| format!("{name}: pid {}, RSS {}MB", p.pid, p.rss_mb))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 올리기 실패 알림.
fn fail_log(model: &str, state: Option<&str>, peak_rss_mb: u64, router_failed: bool) {
    if router_failed {
        if peak_rss_mb > 0 {
            tracing::warn!(
                "모델 '{model}' 올리기 실패 (라우터가 실패를 알림, 최대 RSS {peak_rss_mb}MB) — llama 서버 로그를 확인하세요"
            );
        } else {
            tracing::warn!(
                "모델 '{model}' 올리기 실패 (라우터가 실패를 알림, VRAM 부족 가능) — llama 서버 로그를 확인하세요"
            );
        }
    } else if peak_rss_mb > 0 {
        tracing::warn!(
            "모델 '{model}'를 올리지 못함 (상태 {}, 최대 RSS {peak_rss_mb}MB) — llama 서버 로그를 확인하세요",
            state.unwrap_or("알 수 없음")
        );
    } else {
        tracing::warn!(
            "모델 '{model}'를 올리지 못함 (상태 {}) — llama 서버 로그를 확인하세요",
            state.unwrap_or("알 수 없음")
        );
    }
}

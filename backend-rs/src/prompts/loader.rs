//! opencode식 `.jsonc` 모델 묶음 읽기 (파이썬 `backend/app/prompts/loader.py`를 옮김).
//!
//! jsonc = JSON + `//`·`/**/` 주석 + 꼬리 쉼표. 한 파일에 모델마다 프롬프트(공통과 다른 칸만) +
//! llama 서버 옵션(ini 섹션 대신)을 함께 둔다.
//! `models.jsonc` 경로는 하드코딩하지 않는다: 모든 로딩 함수가 경로를 인자로 받는다.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::errors::AppError;

use super::base::ChatPrompts;
use super::base::{FIELD_NAMES, build_prompts};
use super::common::COMMON;

/// `models.jsonc` 읽기가 어긋났을 때의 오류 (파이썬 `ValueError` 자리).
fn invalid(message: String) -> AppError {
    AppError::new("INVALID_MODELS_FILE", message, 500)
}

/// 파이썬 값의 `repr`에 맞춘 짧은 표시 (오류 문장용: `384`, `'이름'`, `True`).
fn py_repr(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => format!("'{s}'"),
        _ => value.to_string(),
    }
}

/// 주석과 꼬리 쉼표를 뗀 JSON을 돌려준다 (그 밖의 글자는 그대로 둔다).
/// 파이썬 `_TOKEN` 정규식과 같은 순서로 견준다: 문자열 → 주석 → 꼬리 쉼표.
/// (`regex` 없이 바이트로 훑는다. UTF-8 멀티바이트는 ASCII 경계와 겹치지 않아 안전하다.)
pub fn strip_jsonc(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                // 문자열: 닫는 따옴표까지 그대로 둔다 (탈출 `\"`·`\\` 포함).
                // 닫는 따옴표가 없으면 파이썬 정규식처럼 일반 글자로 둔다
                // (뒤의 `//`가 주석으로 읽힌다).
                let mut j = i + 1;
                while j < bytes.len() {
                    if bytes[j] == b'\\' {
                        j += 2;
                        continue;
                    }
                    if bytes[j] == b'"' {
                        break;
                    }
                    j += 1;
                }
                let closed = j < bytes.len();
                if !closed {
                    out.push(b'"');
                    i += 1;
                } else {
                    while i <= j {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                // `//` 주석: 줄 끝까지 버린다 (JSON은 빈칸에 상관없다).
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                // `/* */` 주석: 닫히지 않으면 파이썬처럼 `/*`를 일반 글자로 두고
                // 뒤도 계속 훑는다 (뒤의 문자열·주석이 그대로 읽힌다).
                let mut j = i + 2;
                while j + 1 < bytes.len() && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                    j += 1;
                }
                if j + 1 < bytes.len() {
                    i = j + 2;
                } else {
                    out.push(b'/');
                    i += 1;
                }
            }
            b',' => {
                // 꼬리 쉼표: 뒤에 빈칸만 두고 `}`·`]`가 오면 버린다.
                let mut j = i + 1;
                while j < bytes.len()
                    && (bytes[j] == b' '
                        || bytes[j] == b'\t'
                        || bytes[j] == b'\n'
                        || bytes[j] == b'\r')
                {
                    j += 1;
                }
                if j < bytes.len() && (bytes[j] == b'}' || bytes[j] == b']') {
                    i += 1;
                } else {
                    out.push(b',');
                    i += 1;
                }
            }
            _ => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).expect("입력은 UTF-8이다")
}

/// 주석·꼬리 쉼표가 있는 JSON 글을 읽는다.
pub fn loads_jsonc(text: &str) -> Result<Value, AppError> {
    serde_json::from_str(&strip_jsonc(text)).map_err(|e| invalid(format!("JSON 읽기 실패: {e}")))
}

/// `models.jsonc`의 models를 읽는다 {모델 이름: 묶음 내용}.
///
/// 같은 폴더의 `models.local.jsonc`가 있으면 기계별 조절값(`server.options`)을 덮어쓴다.
/// 조절값이 null이면 그 키를 지운다 (hf-repo를 file-path로 바꿀 때 씀).
/// 조절값에 `n-gpu-layers`가 있으면 base의 `gpu` 약식은 뺀다 (둘 다 있으면 오류가 나기 때문).
/// base에 없는 이름·빈 값은 무시한다.
/// (`serde_json::Map`은 파일 순서를 그대로 둔다: `render_ini`가 적은 순서대로 뽑는다.)
pub fn load_packs(path: &Path) -> Result<Map<String, Value>, AppError> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        invalid(format!(
            "모델 묶음을 읽지 못했어요 ({}): {e}",
            path.display()
        ))
    })?;
    let mut models = match loads_jsonc(&text)?.get("models") {
        Some(Value::Object(models)) if !models.is_empty() => models.clone(),
        _ => {
            return Err(invalid(
                "모델 묶음이 없음 (models.jsonc의 models를 확인하세요)".to_string(),
            ));
        }
    };
    let local_path = path
        .parent()
        .map(|dir| dir.join("models.local.jsonc"))
        .unwrap_or_else(|| Path::new("models.local.jsonc").to_path_buf());
    let local_text = match std::fs::read_to_string(&local_path) {
        Ok(text) => text,
        // 파일이 없으면 base 그대로 읽힌다 (파이썬 `OSError` 자리).
        Err(_) => return Ok(models),
    };
    let local_models = match loads_jsonc(&local_text)?.get("models") {
        Some(Value::Object(local)) => local.clone(),
        _ => return Ok(models),
    };
    for (name, pack) in &local_models {
        let pack_object = pack.as_object();
        let options = pack_object
            .and_then(|pack| pack.get("server"))
            .and_then(|server| server.get("options"))
            .and_then(|options| options.as_object());
        let Some(base) = models.get_mut(name) else {
            continue;
        };
        let Some(base_object) = base.as_object_mut() else {
            continue;
        };
        // 기계별로 미리 받기를 끄거나 켠다 (쓰지 않는 모델을 백엔드가 켜질 때 받지 않게).
        if let Some(preload) = pack_object
            .and_then(|pack| pack.get("preload"))
            .and_then(Value::as_bool)
        {
            base_object.insert("preload".to_string(), Value::Bool(preload));
        }
        let Some(options) = options else { continue };
        if options.is_empty() {
            continue;
        }
        let server = base_object
            .entry("server".to_string())
            .or_insert(Value::Object(Map::new()));
        let Some(server_object) = server.as_object_mut() else {
            continue;
        };
        let merged = server_object
            .entry("options".to_string())
            .or_insert(Value::Object(Map::new()));
        let Some(merged) = merged.as_object_mut() else {
            continue;
        };
        for (key, value) in options {
            // local null은 키 삭제 (hf-repo를 file-path로 바꿀 때 씀).
            if value.is_null() {
                merged.remove(key);
            } else {
                merged.insert(key.clone(), value.clone());
            }
        }
        if options.contains_key("n-gpu-layers") {
            merged.remove("gpu");
        }
    }
    Ok(models)
}

/// 세부 칸을 공통에 덮어쓴다. `{"replace": {"old", "new"}}`는 공통 문장 일부 바꾸기 (없으면 오류).
fn apply_overrides(
    common: &BTreeMap<String, String>,
    overrides: &Map<String, Value>,
) -> Result<BTreeMap<String, String>, AppError> {
    let mut unknown: Vec<&str> = overrides
        .keys()
        .map(|k| k.as_str())
        .filter(|k| !FIELD_NAMES.contains(k))
        .collect();
    unknown.sort_unstable();
    if !unknown.is_empty() {
        return Err(invalid(format!(
            "프롬프트 칸 이름이 아님: {}",
            unknown.join(", ")
        )));
    }
    let mut applied: BTreeMap<String, String> = common.clone();
    for (key, value) in overrides {
        match value {
            Value::String(text) => {
                applied.insert(key.clone(), text.clone());
            }
            Value::Object(_) => {
                let replace = value.get("replace");
                let (Some(old), Some(new)) = (
                    replace.and_then(|r| r.get("old")).and_then(|v| v.as_str()),
                    replace.and_then(|r| r.get("new")).and_then(|v| v.as_str()),
                ) else {
                    return Err(invalid(format!(
                        "{key}의 바꾸기 모양이 아님 (replace.old/new)"
                    )));
                };
                let base = common.get(key).cloned().unwrap_or_default();
                if !base.contains(old) {
                    let head: String = old.chars().take(40).collect();
                    return Err(invalid(format!("공통 {key}에 바꿀 문장이 없음: {head}…")));
                }
                applied.insert(key.clone(), base.replace(old, new));
            }
            _ => {
                return Err(invalid(format!("프롬프트 칸은 문자열이어야 해요: {key}")));
            }
        }
    }
    Ok(applied)
}

/// 정수만 받는다 (`bool`은 제외. 파이썬 `isinstance(value, bool)` 검사 자리).
fn strict_int(value: &Value) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return Some(n);
    }
    value.as_u64().and_then(|n| i64::try_from(n).ok())
}

/// jsonc 한 묶음을 프롬프트 묶음으로 만든다 (칸 이름 오타·필수값은 여기서 잡는다).
pub fn pack_to_prompts(name: &str, pack: &Value) -> Result<ChatPrompts, AppError> {
    let limit = pack
        .get("plan_observation_limit")
        .and_then(strict_int)
        .ok_or_else(|| invalid("모델 묶음에 없음: 'plan_observation_limit'".to_string()))?;
    let label = pack.get("label").and_then(|v| v.as_str()).unwrap_or("");
    let overrides = match pack.get("overrides") {
        None => Map::new(),
        Some(Value::Object(overrides)) => overrides.clone(),
        Some(_) => {
            return Err(invalid(format!("{name}의 overrides는 칸표여야 해요")));
        }
    };
    let applied = apply_overrides(&COMMON, &overrides)?;
    // `build_prompts`가 공통 채우기·칸 이름 검사를 맡는다.
    build_prompts(name, label, limit, applied)
}

/// 채팅 모델마다 생각 토큰 예산 {모델 이름: 토큰 수}. 적지 않으면 0 (생각 안 함).
///
/// `key`: `think_budget` (답 쓰기) 또는 `overview_think_budget` (항목별 정리의 칸 채우기).
pub fn load_think_budgets(path: &Path, key: &str) -> Result<BTreeMap<String, i64>, AppError> {
    let mut budgets = BTreeMap::new();
    for (name, pack) in load_packs(path)? {
        let value = match pack.get(key) {
            None => 0,
            Some(value) => match strict_int(value) {
                Some(n) if n >= 0 => n,
                _ => {
                    return Err(invalid(format!(
                        "{name}의 {key}은 0 이상의 정수여야 해요: {}",
                        py_repr(value)
                    )));
                }
            },
        };
        budgets.insert(name.clone(), value);
    }
    Ok(budgets)
}

/// 채팅 모델 묶음만 읽는다 {모델 이름: 프롬프트}. `chat: false`(임베딩 등)는 서버 옵션용이라 뺀다.
pub fn load_prompts(path: &Path) -> Result<BTreeMap<String, ChatPrompts>, AppError> {
    let mut prompts = BTreeMap::new();
    for (name, pack) in load_packs(path)? {
        let chat = pack.get("chat").and_then(|v| v.as_bool()).unwrap_or(true);
        if chat {
            prompts.insert(name.clone(), pack_to_prompts(&name, &pack)?);
        }
    }
    Ok(prompts)
}

/// 기본 채팅·임베딩 모델 이름 (`models.jsonc` 맨 위 `default_chat`·`default_embedding`).
pub fn model_defaults(path: &Path) -> Result<(String, String), AppError> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        invalid(format!(
            "모델 묶음을 읽지 못했어요 ({}): {e}",
            path.display()
        ))
    })?;
    let data = loads_jsonc(&text)?;
    let missing = |key: &str| invalid(format!("models.jsonc에 기본 모델이 없음: '{key}'"));
    let chat = data
        .get("default_chat")
        .and_then(|v| v.as_str())
        .ok_or_else(|| missing("default_chat"))?;
    let embedding = data
        .get("default_embedding")
        .and_then(|v| v.as_str())
        .ok_or_else(|| missing("default_embedding"))?;
    Ok((chat.to_string(), embedding.to_string()))
}

/// 백엔드 실행 전에 미리 받을 모델 순서: 임베딩 → 같이 쓰는 모델 → 기본 채팅 모델.
pub fn preload_order(path: &Path) -> Result<Vec<String>, AppError> {
    let packs = load_packs(path)?;
    let (chat_default, embed_default) = model_defaults(path)?;
    let mut names = vec![embed_default];
    // 기본 채팅 모델은 `preload`가 있어도 맨 뒤에 둔다 — 한 번에 하나만 올라가서
    // 마지막 모델이 메모리에 남아야 첫 질문을 바로 받는다.
    for (name, pack) in &packs {
        let preload = pack
            .get("preload")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if preload && !names.contains(name) && *name != chat_default {
            names.push(name.clone());
        }
    }
    names.push(chat_default);
    Ok(names)
}

/// ini 값으로 바꾼다 (ini는 `true`·`false` 소문자).
fn ini_value(value: &Value) -> String {
    match value {
        Value::Bool(true) => "true".to_string(),
        Value::Bool(false) => "false".to_string(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Null => "None".to_string(),
        _ => value.to_string(),
    }
}

/// `gpu` 값을 llama-server의 `n-gpu-layers` 숫자로 바꾼다.
fn gpu_layers(name: &str, value: &Value) -> Result<i64, AppError> {
    match value {
        Value::Bool(true) => Ok(999), // 전부 GPU로 (Metal·CUDA가 알아서 올린다)
        Value::Bool(false) => Ok(0),
        Value::String(text) if text.to_lowercase() == "full" => Ok(999),
        Value::String(text) if text.to_lowercase() == "cpu" => Ok(0),
        Value::Number(_) => match strict_int(value) {
            Some(n) if n >= 0 => Ok(n), // 레이어 수 직접 지정 (예: 28), 0은 CPU만
            _ => Err(invalid(format!(
                "{name}: gpu는 true(전부)·false(CPU만)·레이어 수(양의 정수) 중 하나를 쓰세요"
            ))),
        },
        _ => Err(invalid(format!(
            "{name}: gpu는 true(전부)·false(CPU만)·레이어 수(양의 정수) 중 하나를 쓰세요"
        ))),
    }
}

/// `~`로 시작하는 경로를 홈으로 푼다 (파이썬 `os.path.expanduser` 자리).
fn expand_user(text: &str) -> String {
    if (text == "~" || text.starts_with("~/"))
        && let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        return format!("{home}{}", &text[1..]);
    }
    text.to_string()
}

/// 서버 옵션을 ini용으로 바꾼다.
///
/// `file-path`(로컬 파일)는 llama-server의 `model`로, `gpu`(GPU 올리기)는
/// `n-gpu-layers`로 옮긴다. 아무것도 안 적으면 서버 기본값(CPU만)을 그대로 둔다.
fn server_options(name: &str, server: &Value) -> Result<Map<String, Value>, AppError> {
    let empty = Map::new();
    let options = server
        .get("options")
        .and_then(|v| v.as_object())
        .unwrap_or(&empty);
    let file_path = options.get("file-path");
    if file_path.is_some() && options.contains_key("hf-repo") {
        return Err(invalid(format!(
            "{name}: hf-repo와 file-path 중 하나만 쓰세요"
        )));
    }
    let gpu = options.get("gpu");
    if gpu.is_some() && options.contains_key("n-gpu-layers") {
        return Err(invalid(format!(
            "{name}: gpu와 n-gpu-layers 중 하나만 쓰세요"
        )));
    }
    // 파이썬처럼 뺀 키를 빼고(`file-path`·`gpu`), 나머지는 적은 순서대로 둔다.
    let mut rest = Map::new();
    for (key, value) in options {
        if key != "file-path" && key != "gpu" {
            rest.insert(key.clone(), value.clone());
        }
    }
    if let Some(gpu) = gpu {
        let layers = gpu_layers(name, gpu)?;
        rest.insert(
            "n-gpu-layers".to_string(),
            Value::Number(serde_json::Number::from(layers)),
        );
    }
    if let Some(exact) = rest.get("n-gpu-layers") {
        match strict_int(exact) {
            Some(n) if n >= 0 => {}
            _ => {
                return Err(invalid(format!(
                    "{name}: n-gpu-layers는 0 이상 정수여야 합니다"
                )));
            }
        }
    }
    let Some(path) = file_path else {
        return Ok(rest);
    };
    let path_text = match path {
        Value::String(s) => s.clone(),
        _ => ini_value(path),
    };
    let mut merged = Map::new();
    merged.insert("model".to_string(), Value::String(expand_user(&path_text)));
    merged.extend(rest);
    Ok(merged)
}

/// 모델 묶음들에서 llama-server 프리셋 ini 글을 만든다.
pub fn render_ini(packs: &Map<String, Value>) -> Result<String, AppError> {
    let mut lines = vec![
        "; llama-server 라우터 모드 프리셋 — 자동 생성됨. 직접 고치지 말고".to_string(),
        "; models.jsonc(저장소 맨 위)를 고친 뒤 scripts/ensure_models.py를 실행하세요.".to_string(),
        "version = 1".to_string(),
        String::new(),
        "[*]".to_string(),
        "; 이미 받은 HF 캐시 모델이 /models 목록에 중복으로 보이지 않게".to_string(),
        "dedup-cache-models = true".to_string(),
    ];
    // `serde_json::Map`은 파일 순서를 유지한다: 적은 순서 그대로 뽑는다.
    for (name, pack) in packs {
        let server = pack.get("server").unwrap_or(&Value::Null);
        lines.push(String::new());
        match server.get("note") {
            Some(Value::String(note)) => lines.push(format!("; {note}")),
            Some(Value::Array(notes)) => {
                for note in notes {
                    lines.push(format!("; {}", ini_value(note)));
                }
            }
            _ => {}
        }
        lines.push(format!("[{name}]"));
        for (key, value) in server_options(name, server)? {
            lines.push(format!("{key} = {}", ini_value(&value)));
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    Ok(out)
}

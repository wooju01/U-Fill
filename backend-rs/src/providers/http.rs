//! llama.cpp llama-server(OpenAI 호환 API) 공통 HTTP 코어.
//!
//! Python `providers/llamacpp_http.py`의 Rust 대응이다. 채팅·임베딩 클라이언트가 함께 쓴다.
//!
//! 연결 실패·타임아웃·서버 오류를 표준 오류(`AppError`)로 바꾼다.
//! '시간 초과'로 뭉뚱그리지 않고 왜 늦었는지 나눈다 (사양이 낮은 컴퓨터에서 자주 나서):
//! - LLM_LOADING       모델을 올리거나 내려받는 중 (라우터 /models 상태가 loading)
//! - LLM_SLOW_START    첫 글자가 오기 전에 시간 초과 — 프롬프트 처리에 오래 걸림
//! - LLM_STALLED       글자를 받다가 멈춤
//! - LLM_TIMEOUT       논스트림 요청이라 위 둘을 가릴 수 없음
//! - LLM_CRASHED       받는 중에 연결이 끊김 (메모리 부족일 수 있음)
//! - LLM_UNAVAILABLE   서버에 연결할 수 없음 (꺼져 있음, 또는 잠깐 끊김)
//! - LLM_CONTEXT_FULL  질문+자료가 모델 문맥 길이를 넘음 (400)
//!
//! details에 model·timeout_seconds·elapsed_seconds·received_chars와 상황(note)을 넣고,
//! 메시지 끝 괄호에 '모델 · 상황'을 붙인다. 어느 단계였는지는 서비스가 `with_stage`로 더한다
//! (Python `core.exceptions.error_stage`와 같은 자리).

use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::errors::AppError;

/// 진단(/health·/models)은 짧게만 묻는다 — 오류 메시지를 만드는 데 오래 걸리면 안 된다.
pub const PROBE_TIMEOUT_SECS: f64 = 2.0;
/// 느린 컴퓨터 안내 문구 (Python `_SLOW_HINT`와 같음).
pub const SLOW_HINT: &str = "컴퓨터가 느리면 backend/.env의 REQUEST_TIMEOUT_SECONDS를 늘려 보세요.";
/// 문맥 초과로 보는 응답 본문 단어 (Python `_CONTEXT_WORDS`와 같음).
pub const CONTEXT_WORDS: [&str; 4] = ["context", "n_ctx", "too long", "exceed"];

/// `'http://127.0.0.1:8080/v1/chat/completions'` → `'http://127.0.0.1:8080'`
/// (health·models는 /v1 밖에 있다). Python `_root`와 같음.
pub fn root_of(url: &str) -> String {
    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let host = after_scheme.split('/').next().unwrap_or(after_scheme);
    let scheme = url.split_once("://").map(|(s, _)| s).unwrap_or("http");
    format!("{scheme}://{host}")
}

/// base64 표준 인코딩. OCR·vision이 사진 바이트를 data URL로 만들 때 쓴다
/// (`base64` 상자가 의존성에 없어 직접 둔다).
pub fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let mut n: u32 = 0;
        for (i, &b) in chunk.iter().enumerate() {
            n |= u32::from(b) << (16 - 8 * i);
        }
        let pad = 3 - chunk.len();
        for i in 0..4 - pad {
            out.push(TABLE[((n >> (18 - 6 * i)) & 0x3f) as usize] as char);
        }
        for _ in 0..pad {
            out.push('=');
        }
    }
    out
}

fn client(timeout_secs: f64) -> Result<reqwest::Client, AppError> {
    // Python `httpx` 기본값처럼 리다이렉트를 따라가지 않는다 (호출자 중 리다이렉트가
    // 필요한 곳은 없다: llama·임베딩·리랭커·OCR은 로컬 서버, 네이버·위키는 직접 주소).
    reqwest::Client::builder()
        .timeout(Duration::from_secs_f64(timeout_secs.max(0.1)))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| AppError::internal())
}

/// 표준 오류 한 건. details에 url·model·note를 넣고 메시지 끝에 '(모델 · 상황)'을 붙인다
/// (Python `_error` + `add_context`와 같음).
fn error(
    code: &'static str,
    message: String,
    status: u16,
    url: &str,
    model: Option<&str>,
    note: &str,
    extra: Map<String, Value>,
) -> AppError {
    let mut details = Map::new();
    details.insert("url".to_string(), Value::String(url.to_string()));
    let mut parts: Vec<String> = Vec::new();
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        details.insert("model".to_string(), Value::String(m.to_string()));
        parts.push(m.to_string());
    }
    if !note.is_empty() {
        details.insert("note".to_string(), Value::String(note.to_string()));
        parts.push(note.to_string());
    }
    for (k, v) in extra {
        details.insert(k, v);
    }
    let message = if parts.is_empty() {
        message
    } else {
        format!("{message} ({})", parts.join(" · "))
    };
    AppError::new(code, message, status).with_details(Value::Object(details))
}

/// 시간 초과의 이유를 나눈다. received: 받은 글자 수 (스트리밍이 아니면 None).
/// Python `_timeout_error`와 같음.
async fn timeout_error(
    url: &str,
    model: Option<&str>,
    timeout_secs: f64,
    started: Instant,
    received: Option<usize>,
) -> AppError {
    let elapsed = started.elapsed().as_secs();
    let mut extra = Map::new();
    extra.insert("timeout_seconds".to_string(), Value::from(timeout_secs));
    extra.insert("elapsed_seconds".to_string(), Value::from(elapsed));
    if model_loading(&root_of(url), model).await {
        return error(
            "LLM_LOADING",
            "AI 모델을 불러오는 중이에요(처음이면 내려받는 중이라 몇 분 걸려요). 잠시 뒤에 다시 물어봐 주세요.".to_string(),
            503,
            url,
            model,
            "모델 준비 중",
            extra,
        );
    }
    match received {
        None => error(
            "LLM_TIMEOUT",
            format!("AI가 {timeout_secs}초 안에 답하지 않았어요. {SLOW_HINT}"),
            504,
            url,
            model,
            &format!("{elapsed}초 기다림"),
            extra,
        ),
        Some(0) => error(
            "LLM_SLOW_START",
            format!(
                "AI가 질문과 찾은 자료를 읽는 데 {timeout_secs}초가 넘게 걸려 멈췄어요. {SLOW_HINT}"
            ),
            504,
            url,
            model,
            &format!("{timeout_secs}초 동안 첫 글자 없음"),
            extra,
        ),
        Some(n) => {
            extra.insert("received_chars".to_string(), Value::from(n));
            error(
                "LLM_STALLED",
                format!("AI가 답을 쓰다가 {timeout_secs}초 넘게 멈췄어요. {SLOW_HINT}"),
                504,
                url,
                model,
                &format!("{n}자 받은 뒤 멈춤"),
                extra,
            )
        }
    }
}

/// 연결 오류: 처음부터 못 붙었으면 꺼져 있거나 잠깐 끊긴 것, 받는 중에 끊겼으면
/// 모델이 꺼진 것으로 본다. Python `_connection_error`와 같음.
async fn connection_error(
    url: &str,
    model: Option<&str>,
    err: &reqwest::Error,
    received: Option<usize>,
) -> AppError {
    if err.is_connect() && !server_up(&root_of(url)).await {
        return error(
            "LLM_UNAVAILABLE",
            "AI 서버에 연결할 수 없어요. 꺼져 있으면 scripts/start_llm.sh로 켜 주세요.".to_string(),
            503,
            url,
            model,
            "서버 꺼짐",
            Map::new(),
        );
    }
    if err.is_connect() {
        // 서버는 살아 있는데 연결을 못 함 — 잠깐 끊긴 것. 임베딩은 이 코드만 다시 시도한다.
        return error(
            "LLM_UNAVAILABLE",
            "AI 서버 연결이 잠깐 끊겼어요. 다시 시도해 주세요.".to_string(),
            503,
            url,
            model,
            "연결 실패",
            Map::new(),
        );
    }
    if model_loading(&root_of(url), model).await {
        return error(
            "LLM_LOADING",
            "AI 모델을 다시 불러오는 중이에요. 잠시 뒤에 다시 물어봐 주세요.".to_string(),
            503,
            url,
            model,
            "모델 준비 중",
            Map::new(),
        );
    }
    let received_chars = received.unwrap_or(0);
    let mut extra = Map::new();
    extra.insert("received_chars".to_string(), Value::from(received_chars));
    let note = match received {
        Some(n) if n > 0 => format!("{n}자 받은 뒤 끊김"),
        _ => "응답 전에 끊김".to_string(),
    };
    let message = if !server_up(&root_of(url)).await {
        "AI 서버가 답하는 중에 꺼졌어요. 메모리가 모자랐을 수 있어요 — 다른 프로그램을 닫고 llama 서버를 다시 켜 주세요."
    } else {
        "AI 모델이 답하는 중에 멈췄어요. 메모리가 모자랐을 수 있어요 — 다른 프로그램을 닫고 다시 시도해 주세요."
    };
    error(
        "LLM_CRASHED",
        message.to_string(),
        503,
        url,
        model,
        &note,
        extra,
    )
}

/// HTTP 상태 오류. Python `_status_error`와 같음.
/// 클라이언트 응답에는 본문을 빼고 `http_status`만 남긴다 (외부 응답문 노출 방지).
/// 본문은 서버 로그에만 남기고, URL은 쿼리(키가 실리는 자리)를 떼고 찍는다.
pub fn status_error(url: &str, model: Option<&str>, status: u16, body: &str) -> AppError {
    let mut extra = Map::new();
    extra.insert("http_status".to_string(), Value::from(status));
    let shown: String = body.chars().take(300).collect();
    let bare_url = url.split('?').next().unwrap_or(url);
    tracing::warn!("업스트림 오류 status={status} url={bare_url} body={shown}");
    if status == 400
        && CONTEXT_WORDS
            .iter()
            .any(|w| body.to_lowercase().contains(w))
    {
        return error(
            "LLM_CONTEXT_FULL",
            "질문과 찾은 자료가 AI가 한 번에 읽을 수 있는 길이를 넘었어요. 새 대화에서 짧게 물어봐 주세요."
                .to_string(),
            502,
            url,
            model,
            "문맥 길이 초과",
            extra,
        );
    }
    error(
        "LLM_ERROR",
        "AI 서버가 오류를 돌려줬어요.".to_string(),
        502,
        url,
        model,
        &format!("HTTP {status}"),
        extra,
    )
}

/// 라우터가 이 모델을 올리는(처음이면 내려받는) 중인지. 단독 서버이거나 물을 수 없으면 false.
/// Python `_model_loading`과 같음.
pub async fn model_loading(root: &str, model: Option<&str>) -> bool {
    let model = model.unwrap_or("");
    if model.is_empty() {
        return false;
    }
    let Ok(client) = client(PROBE_TIMEOUT_SECS) else {
        return false;
    };
    let Ok(res) = client.get(format!("{root}/models")).send().await else {
        return false;
    };
    if res.status() != reqwest::StatusCode::OK {
        return false;
    }
    let Ok(body) = res.json::<Value>().await else {
        return false;
    };
    body.get("data")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items.iter().any(|item| {
                item.get("id").and_then(Value::as_str) == Some(model)
                    && item
                        .get("status")
                        .and_then(|s| s.get("value"))
                        .and_then(Value::as_str)
                        == Some("loading")
            })
        })
}

/// 서버가 살아 있는지. Python `_server_up`과 같음.
pub async fn server_up(root: &str) -> bool {
    let Ok(client) = client(PROBE_TIMEOUT_SECS) else {
        return false;
    };
    client
        .get(format!("{root}/health"))
        .send()
        .await
        .is_ok_and(|res| res.status() == reqwest::StatusCode::OK)
}

/// 쿼리·헤더를 달아 GET하고 JSON 응답을 돌려준다.
/// Python `httpx.get(url, params, headers)` + `.json()` 자리 (네이버 백과).
pub async fn get_json(
    url: &str,
    params: &[(String, String)],
    headers: &[(String, String)],
    timeout_secs: f64,
) -> Result<Value, AppError> {
    let started = Instant::now();
    let client = client(timeout_secs)?;
    let mut req = client.get(url).query(params);
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let res = req.send().await;
    let res = match res {
        Ok(res) => res,
        Err(err) if err.is_timeout() => {
            return Err(timeout_error(url, None, timeout_secs, started, None).await);
        }
        Err(err) => return Err(connection_error(url, None, &err, None).await),
    };
    let status = res.status().as_u16();
    if status >= 400 {
        let body = res.text().await.unwrap_or_default();
        return Err(status_error(url, None, status, &body));
    }
    res.json::<Value>().await.map_err(|_| {
        error(
            "BAD_RESPONSE",
            "응답을 읽을 수 없습니다.".to_string(),
            502,
            url,
            None,
            "",
            Map::new(),
        )
    })
}

/// 리다이렉트를 따라가지 않는 공용 클라이언트 (SearXNG 전용). 한 번 만들어 계속 쓴다.
static NOFOLLOW_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();

fn nofollow_client() -> reqwest::Client {
    NOFOLLOW_CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("HTTP 클라이언트")
        })
        .clone()
}

/// 쿼리·헤더를 달아 GET하고 JSON 응답을 돌려준다. 리다이렉트(3xx)는 따라가지
/// 않고 오류로 돌리고, 본문은 받는 도중에 상한을 넘기면 끊는다 (SearXNG 전용.
/// 기존 `get_json` 호출자의 동작은 바꾸지 않는다).
pub async fn get_json_capped(
    url: &str,
    params: &[(String, String)],
    headers: &[(String, String)],
    timeout_secs: f64,
    max_bytes: usize,
) -> Result<Value, AppError> {
    let started = Instant::now();
    let mut req = nofollow_client()
        .get(url)
        .query(params)
        .timeout(Duration::from_secs_f64(timeout_secs.max(0.1)));
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let mut res = match req.send().await {
        Ok(res) => res,
        Err(err) if err.is_timeout() => {
            return Err(timeout_error(url, None, timeout_secs, started, None).await);
        }
        Err(err) => return Err(connection_error(url, None, &err, None).await),
    };
    let status = res.status().as_u16();
    if status >= 300 {
        return Err(status_error(url, None, status, ""));
    }
    let mut body: Vec<u8> = Vec::new();
    loop {
        let chunk = res.chunk().await.map_err(|_| {
            error(
                "BAD_RESPONSE",
                "응답을 읽을 수 없습니다.".to_string(),
                502,
                url,
                None,
                "",
                Map::new(),
            )
        })?;
        let Some(chunk) = chunk else { break };
        if body.len() + chunk.len() > max_bytes {
            tracing::warn!("응답이 상한({max_bytes}B)을 넘어 버린다 url={url}");
            return Err(error(
                "RESPONSE_TOO_LARGE",
                "응답이 너무 큽니다.".to_string(),
                502,
                url,
                None,
                "",
                Map::new(),
            ));
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| {
        error(
            "BAD_RESPONSE",
            "응답을 읽을 수 없습니다.".to_string(),
            502,
            url,
            None,
            "",
            Map::new(),
        )
    })
}

/// JSON을 POST하고 JSON 응답을 돌려준다. Python `post_json`과 같음.
pub async fn post_json(
    url: &str,
    payload: &Value,
    timeout_secs: f64,
    model: Option<&str>,
) -> Result<Value, AppError> {
    let started = Instant::now();
    let client = client(timeout_secs)?;
    let res = client.post(url).json(payload).send().await;
    let res = match res {
        Ok(res) => res,
        Err(err) if err.is_timeout() => {
            return Err(timeout_error(url, model, timeout_secs, started, None).await);
        }
        Err(err) => return Err(connection_error(url, model, &err, None).await),
    };

    let status = res.status().as_u16();
    if status >= 400 {
        let body = res.text().await.unwrap_or_default();
        return Err(status_error(url, model, status, &body));
    }
    res.json::<Value>().await.map_err(|_| {
        error(
            "LLM_BAD_RESPONSE",
            "AI 서버 응답을 읽을 수 없습니다.".to_string(),
            502,
            url,
            model,
            "",
            Map::new(),
        )
    })
}

/// 스트림 조각 하나: 생각 글(reasoning_content)과 답 글(content). Python `stream_events`의
/// delta와 같은 자리다.
#[derive(Debug, Clone, Default)]
pub struct StreamDelta {
    /// 생각 글 (`choices[0].delta.reasoning_content`, 영어).
    pub reasoning: String,
    /// 답 글 (`choices[0].delta.content`).
    pub content: String,
}

/// 스트림 조각에 든 글자 수 (content + reasoning_content). 모양이 다르면 0.
/// Python `_content_len`과 같음. 생각 글도 센다 — 생각하는 동안 시간 초과가 나면
/// '첫 글자 전'이 아니라 '받다가 멈춤'이 맞다.
pub fn content_len(event: &Value) -> usize {
    event
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("delta"))
        .map(|delta| {
            delta
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .len()
                + delta
                    .get("reasoning_content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .len()
        })
        .unwrap_or(0)
}

/// data 줄 하나를 `StreamDelta`로 바꾼다. `[DONE]`이면 `None` (스트림 끝).
/// Python `stream_events`의 줄 처리와 같음.
fn parse_delta_line(line: &str) -> Option<Option<StreamDelta>> {
    if !line.starts_with("data:") {
        return Some(None);
    }
    let data = line[5..].trim();
    if data == "[DONE]" {
        return None;
    }
    let event: Value = serde_json::from_str(data).ok()?;
    let delta = event
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("delta"));
    let get = |key: &str| {
        delta
            .and_then(|d| d.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    Some(Some(StreamDelta {
        reasoning: get("reasoning_content"),
        content: get("content"),
    }))
}

/// `stream=true` 요청을 보내고 SSE의 data 줄(JSON)을 `StreamDelta` 목록으로 돌려준다.
/// 오류는 `post_json`과 같은 표준 오류로 바꾼다. Python `stream_events`와 같음.
///
/// 조각 사이마다 시간 제한을 걸어, 첫 글자 전 시간 초과는 '읽는 데 오래 걸림'
/// (`LLM_SLOW_START`), 글자를 받은 뒤 시간 초과는 '쓰다가 멈춤'(`LLM_STALLED`)으로
/// 나눈다. 받은 글자 수는 본문+생각 글 합계다 (Python `_content_len`과 같음).
pub async fn stream_deltas(
    url: &str,
    payload: &Value,
    timeout_secs: f64,
    model: Option<&str>,
) -> Result<Vec<StreamDelta>, AppError> {
    let started = Instant::now();
    let chunk_timeout = Duration::from_secs_f64(timeout_secs.max(0.1));
    let mut with_stream = payload.clone();
    if let Value::Object(ref mut map) = with_stream {
        map.insert("stream".to_string(), Value::Bool(true));
    }
    // 전체 타임아웃이 아니라 조각 사이 제한이라 전체 제한 없는 클라이언트를 쓴다
    // (Python `httpx` 읽기 제한 자리. 리다이렉트는 따라가지 않는다).
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| AppError::internal())?;
    let sent =
        tokio::time::timeout(chunk_timeout, client.post(url).json(&with_stream).send()).await;
    let mut res = match sent {
        Ok(Ok(res)) => res,
        Ok(Err(err)) if err.is_timeout() => {
            return Err(timeout_error(url, model, timeout_secs, started, Some(0)).await);
        }
        Ok(Err(err)) => return Err(connection_error(url, model, &err, Some(0)).await),
        Err(_) => return Err(timeout_error(url, model, timeout_secs, started, Some(0)).await),
    };
    let status = res.status().as_u16();
    if status >= 400 {
        let text = tokio::time::timeout(chunk_timeout, res.text())
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or_default();
        return Err(status_error(url, model, status, &text));
    }
    let mut buf: Vec<u8> = Vec::new();
    let mut received: usize = 0;
    let mut deltas = Vec::new();
    // 줄바꿈 없는 꼬리까지 포함해 완성된 줄을 하나씩 꺼낸다.
    let mut drain_lines = |buf: &mut Vec<u8>, tail: bool, deltas: &mut Vec<StreamDelta>| {
        let mut done = false;
        while !done {
            let pos = buf.iter().position(|&b| b == b'\n');
            let Some(end) = pos.or(if tail && !buf.is_empty() {
                Some(buf.len().saturating_sub(1))
            } else {
                None
            }) else {
                break;
            };
            let raw: Vec<u8> = buf.drain(..end + 1).collect();
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim_end_matches(['\r', '\n']);
            match parse_delta_line(line) {
                None => {
                    done = true;
                }
                Some(Some(piece)) => {
                    received += piece.reasoning.chars().count() + piece.content.chars().count();
                    if !piece.reasoning.is_empty() || !piece.content.is_empty() {
                        deltas.push(piece);
                    }
                }
                Some(None) => {}
            }
        }
        done
    };
    loop {
        let next = tokio::time::timeout(chunk_timeout, res.chunk()).await;
        match next {
            Ok(Ok(Some(chunk))) => {
                buf.extend_from_slice(&chunk);
                if drain_lines(&mut buf, false, &mut deltas) {
                    return Ok(deltas);
                }
            }
            Ok(Ok(None)) => {
                drain_lines(&mut buf, true, &mut deltas);
                return Ok(deltas);
            }
            Ok(Err(err)) if err.is_timeout() => {
                return Err(timeout_error(url, model, timeout_secs, started, Some(received)).await);
            }
            Ok(Err(err)) => {
                return Err(connection_error(url, model, &err, Some(received)).await);
            }
            Err(_) => {
                return Err(timeout_error(url, model, timeout_secs, started, Some(received)).await);
            }
        }
    }
}

/// 오류가 난 곳(단계 이름)을 details와 메시지 끝 괄호에 붙인다.
/// Python `core.exceptions.error_stage`와 같은 자리다 (이미 있는 단계는 바꾸지 않는다).
pub fn with_stage(mut err: AppError, stage: &str) -> AppError {
    let Value::Object(details) = err.details.get_or_insert(Value::Object(Map::new())) else {
        return err;
    };
    if details.contains_key("stage") {
        return err;
    }
    details.insert("stage".to_string(), Value::String(stage.to_string()));
    // 우리 오류(details에 model·note가 있음)는 Python처럼 '(단계 · 모델 · 상황)'으로 다시 붙인다.
    let has_context = details.contains_key("model") || details.contains_key("note");
    if has_context {
        let base = err
            .message
            .rsplit_once(" (")
            .map(|(head, _)| head)
            .unwrap_or(&err.message);
        let mut parts = vec![stage.to_string()];
        for key in ["model", "note"] {
            if let Some(Value::String(value)) = details.get(key)
                && !value.is_empty()
            {
                parts.push(value.clone());
            }
        }
        err.message = format!("{base} ({})", parts.join(" · "));
    }
    err
}

//! WebSocket 채팅. Python `routers/chat.py`의 `ws_router` 대응이다.
//!
//! 첫 메시지로 토큰을 확인하고(`auth`→`ready`), 같은 대화방의 질문은 차례로
//! 답한다 (`ask`→`started`→진행→`done`). 연결이 끊겨도 답 만들기는 계속되고,
//! 새로고침 뒤에는 받은 곳부터 다시 읽는다 (`resume`+`from_seq`).
//! 연결 확인은 주고받기(`ping`→`pong`)로 한다.
//!
//! 세션 루프는 전송(`WsSession`) 뒤에 두어 테스트에서 가짜 소켓으로 재현한다.
//! 실제 소켓(`AxumWs`)은 얇게 잇는다.

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    extract::{
        State, WebSocketUpgrade,
        ws::{CloseFrame, Message, WebSocket},
    },
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::{
    auth::{AuthContext, authenticate},
    errors::AppError,
    prompts::ChatPrompts,
    providers::{embedding::make_embedding, llm::Llm},
    rate_limit::WS_MAX_MESSAGE_BYTES,
    routers::chat_agent,
    services::{
        chat::chat_events,
        chat_jobs::{
            self, ChatJob, WS_PING_SECONDS, history_messages, run_answer, start_answer,
            start_in_background,
        },
        repos::ChatHistory,
    },
    state::AppState,
};

/// 닫을 때 쓰는 인증 실패 코드 (파이썬 `WS_CLOSE_UNAUTHORIZED`와 같다).
const WS_CLOSE_UNAUTHORIZED: u16 = 4401;
/// 메시지가 1MB 상한을 넘었을 때 닫는 코드 (표준 `Message Too Big`).
const WS_CLOSE_MESSAGE_TOO_BIG: u16 = 1009;
/// 연결 상한(전체·사용자별)을 넘었을 때 닫는 코드 (표준 `Try Again Later`).
const WS_CLOSE_OVERLOAD: u16 = 1013;
/// 토큰 첫 메시지를 기다리는 시간(초).
const WS_AUTH_TIMEOUT_SECONDS: u64 = 10;
/// 요청 형식이 올바르지 않을 때.
const INVALID_FORMAT: &str = "요청 형식이 올바르지 않아요.";
/// 모르는 요청 종류일 때.
const INVALID_REQUEST: &str = "알 수 없는 요청이에요.";
/// 이어받을 답이 없을 때.
const ANSWER_NOT_FOUND: &str = "답변을 찾을 수 없어요.";

/// 소켓에서 읽은 요청 한 줄.
pub enum WsIn {
    Auth { token: String },
    Ask(Value),
    Resume(Value),
    Ping,
    Other,
}

/// 소켓 읽기 결과. `Closed`는 끊김이고 `Invalid`는 JSON이 아니다.
/// `TooBig`은 1MB 상한을 넘은 메시지다.
pub enum Recv {
    Msg(WsIn),
    Invalid,
    TooBig,
    Closed,
}

/// 프레임이 메시지 크기 상한(1MB)을 넘는지. 텍스트·바이너리 공통 기준이다.
pub fn ws_frame_too_big(len: usize) -> bool {
    len > WS_MAX_MESSAGE_BYTES
}

/// 텍스트 프레임 한 줄을 읽음값으로 바꾼다. 상한을 넘기면 `TooBig`이다.
pub fn decode_ws_text(text: &str) -> Recv {
    if ws_frame_too_big(text.len()) {
        return Recv::TooBig;
    }
    match serde_json::from_str::<Value>(text) {
        Ok(body) => Recv::Msg(parse_in(&body)),
        Err(_) => Recv::Invalid,
    }
}

/// 테스트에서 가짜 소켓으로 바꾸는 전송 자리.
pub trait WsSession: Send {
    fn recv(&mut self) -> impl std::future::Future<Output = Recv> + Send;
    fn send_text(&mut self, text: String) -> impl std::future::Future<Output = bool> + Send;
    fn close(&mut self, code: u16) -> impl std::future::Future<Output = ()> + Send;
}

/// 실제 axum 소켓.
struct AxumWs {
    socket: WebSocket,
}

impl WsSession for AxumWs {
    async fn recv(&mut self) -> Recv {
        loop {
            match self.socket.recv().await {
                Some(Ok(Message::Text(text))) => {
                    return decode_ws_text(&text);
                }
                Some(Ok(Message::Binary(data))) => {
                    // 큰 바이너리로 상한을 우회하지 못하게 텍스트와 같은 잣대를 둔다.
                    if ws_frame_too_big(data.len()) {
                        return Recv::TooBig;
                    }
                }
                Some(Ok(Message::Close(_))) | None => return Recv::Closed,
                Some(Err(_)) => return Recv::Closed,
                // ping 등은 무시하고 다음을 읽는다.
                _ => {}
            }
        }
    }

    async fn send_text(&mut self, text: String) -> bool {
        self.socket.send(Message::Text(text.into())).await.is_ok()
    }

    async fn close(&mut self, code: u16) {
        let _ = self
            .socket
            .send(Message::Close(Some(CloseFrame {
                code,
                reason: "unauthorized".into(),
            })))
            .await;
    }
}

/// 들어온 JSON을 종류별로 나눈다. `type`이 없거나 문자열이 아니면 `Other`다.
fn parse_in(body: &Value) -> WsIn {
    let kind = body.get("type").and_then(|t| t.as_str()).unwrap_or("");
    match kind {
        "auth" => WsIn::Auth {
            token: body
                .get("token")
                .and_then(|t| t.as_str())
                .unwrap_or_default()
                .to_string(),
        },
        "ask" => WsIn::Ask(body.clone()),
        "resume" => WsIn::Resume(body.clone()),
        "ping" => WsIn::Ping,
        _ => WsIn::Other,
    }
}

/// 물음표 없는 정수 읽기. 파이썬 lax 모드와 같다: 불리언·정수 실수·숫자 문자열을
/// 받는다. 소수 실수·엉뚱한 문자열은 Pydantic과 같은 모양으로 거절한다.
fn parse_int(value: &Value, loc: &str, details: &mut Vec<Value>) -> Option<i64> {
    match value {
        Value::Number(n) => {
            if let Some(v) = n.as_i64() {
                Some(v)
            } else if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 {
                    Some(f as i64)
                } else {
                    details.push(json!({"type": "int_from_float", "loc": [loc],
                        "msg": "Input should be a valid integer, got a number with a fractional part"}));
                    None
                }
            } else {
                details.push(json!({"type": "int_type", "loc": [loc],
                    "msg": "Input should be a valid integer"}));
                None
            }
        }
        Value::Bool(b) => Some(i64::from(*b)),
        Value::String(raw) => match raw.parse::<i64>() {
            Ok(v) => Some(v),
            Err(_) => {
                details.push(json!({"type": "int_parsing", "loc": [loc],
                    "msg": "Input should be a valid integer, unable to parse string as an integer"}));
                None
            }
        },
        _ => {
            details.push(json!({"type": "int_type", "loc": [loc],
                "msg": "Input should be a valid integer"}));
            None
        }
    }
}

/// WS `ask` 한 줄. `details`는 `input`·`ctx` 없이 종류·위치·말만 담는다
/// (파이썬 `include_input=False, include_context=False`와 같다).
struct AskParts {
    conversation_id: Option<i64>,
    content: String,
    drug_names: Vec<String>,
    model: Option<String>,
}

fn check_ask_text(
    loc: Value,
    value: Option<&Value>,
    min: usize,
    max: usize,
    details: &mut Vec<Value>,
) -> Option<String> {
    match value {
        None => {
            details.push(json!({"type": "missing", "loc": [loc], "msg": "Field required"}));
            None
        }
        Some(Value::String(raw)) => {
            let len = raw.chars().count();
            if len < min {
                details.push(json!({"type": "string_too_short", "loc": [loc],
                    "msg": format!("String should have at least {min} character")}));
                None
            } else if len > max {
                let unit = if max == 1 { "character" } else { "characters" };
                details.push(json!({"type": "string_too_long", "loc": [loc],
                    "msg": format!("String should have at most {max} {unit}")}));
                None
            } else {
                Some(raw.clone())
            }
        }
        Some(_) => {
            details.push(json!({"type": "string_type", "loc": [loc], "msg": "Input should be a valid string"}));
            None
        }
    }
}

/// `null` 또는 빠진 문자열 (없으면 `None`, 있으면 검사).
fn check_ask_optional_text(
    key: &str,
    body: &Value,
    max: usize,
    details: &mut Vec<Value>,
) -> Option<Option<String>> {
    match body.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(value) => {
            check_ask_text(Value::String(key.to_string()), Some(value), 1, max, details).map(Some)
        }
    }
}

fn parse_ask(body: &Value) -> Result<AskParts, Vec<Value>> {
    let mut details = Vec::new();
    let conversation_id = match body.get("conversation_id") {
        None | Some(Value::Null) => None,
        Some(value) => parse_int(value, "conversation_id", &mut details),
    };
    let content = check_ask_text(json!("content"), body.get("content"), 1, 2000, &mut details);
    let mut drug_names = Vec::new();
    let mut drugs_ok = true;
    match body.get("drug_names") {
        None => {}
        Some(Value::Null) => {
            details.push(json!({"type": "list_type", "loc": ["drug_names"],
                "msg": "Input should be a valid list"}));
            drugs_ok = false;
        }
        Some(Value::Array(items)) => {
            if items.len() > 20 {
                details.push(json!({"type": "too_long", "loc": ["drug_names"],
                    "msg": format!("List should have at most 20 items after validation, not {}", items.len())}));
                drugs_ok = false;
            } else {
                for (i, item) in items.iter().enumerate() {
                    match check_ask_text(json!(["drug_names", i]), Some(item), 1, 60, &mut details)
                    {
                        Some(name) => drug_names.push(name),
                        None => drugs_ok = false,
                    }
                }
            }
        }
        Some(_) => {
            details.push(json!({"type": "list_type", "loc": ["drug_names"],
                "msg": "Input should be a valid list"}));
            drugs_ok = false;
        }
    }
    let model = check_ask_optional_text("model", body, 60, &mut details);
    if details.is_empty() && drugs_ok {
        Ok(AskParts {
            conversation_id,
            content: content.unwrap_or_default(),
            drug_names,
            model: model.unwrap_or_default(),
        })
    } else {
        Err(details)
    }
}

/// `resume` 한 줄 (`message_id` 필수, `from_seq` 기본 0).
fn parse_resume(body: &Value) -> Result<(i64, usize), Vec<Value>> {
    let mut details = Vec::new();
    let message_id = match body.get("message_id") {
        None => {
            details
                .push(json!({"type": "missing", "loc": ["message_id"], "msg": "Field required"}));
            None
        }
        Some(value) => parse_int(value, "message_id", &mut details),
    };
    let from_seq = match body.get("from_seq") {
        None => Some(0),
        Some(Value::Null) => {
            details.push(json!({"type": "int_type", "loc": ["from_seq"],
                "msg": "Input should be a valid integer"}));
            None
        }
        Some(value) => match parse_int(value, "from_seq", &mut details) {
            Some(v) if v < 0 => {
                details.push(json!({"type": "greater_than_equal", "loc": ["from_seq"],
                    "msg": "Input should be greater than or equal to 0"}));
                None
            }
            other => other,
        },
    };
    match (message_id, from_seq) {
        (Some(id), Some(seq)) if details.is_empty() => Ok((id, seq as usize)),
        _ => Err(details),
    }
}

/// 보내는 메시지 한 줄. 파이썬 `_ws_event`·`_ws_error`와 같다.
fn out_json(kind: &str, mut body: Value) -> String {
    if let Value::Object(ref mut map) = body {
        map.insert("type".to_string(), Value::String(kind.to_string()));
    }
    body.to_string()
}

/// 표준 오류 한 줄. `details`는 `null`이어도 뺴지 않는다 (파이썬 dict 그대로와 같다).
fn out_error(err: &AppError) -> String {
    json!({
        "type": "error",
        "message": err.message,
        "error": {
            "code": err.code, "message": err.message, "status": err.status, "details": err.details,
        },
    })
    .to_string()
}

/// 저장된 답 한 줄. 변동 시각은 그대로 둔다 (테스트에서 견준다).
fn out_stored(message: &crate::schemas::chat_history::StoredMessage) -> String {
    let mut body = serde_json::to_value(message).unwrap_or(Value::Null);
    if let Value::Object(ref mut map) = body {
        map.insert("type".to_string(), Value::String("stored".to_string()));
    }
    body.to_string()
}

/// 요청 상태에 맞는 저장소. mock DB면 메모리, 아니면 풀이다.
pub(crate) fn history_of(state: &AppState) -> ChatHistory {
    if state.use_mock_db() {
        ChatHistory::Mock(state.mem.chat_history.clone())
    } else {
        ChatHistory::Sql(
            crate::repositories::chat_history::SqlChatHistoryRepository::new(
                state.pool.clone().expect("SQL 풀이 있어야 한다"),
            ),
        )
    }
}

/// HTTP 채팅·WS가 함께 쓰는 답변 시작기. Python `ChatAnswerer`와 같다.
pub struct Answerer {
    state: AppState,
}

impl Answerer {
    pub fn of(state: &AppState) -> Self {
        Self {
            state: state.clone(),
        }
    }

    /// 질문을 대화 기록에 넣고 백그라운드에서 답을 만든다.
    /// 모델을 고르면 그 모델의 프롬프트가 있어야 시작한다.
    pub async fn start(
        &self,
        user_id: i64,
        conversation_id: Option<i64>,
        question: &str,
        drug_names: &[String],
        model: Option<&str>,
    ) -> Result<Arc<ChatJob>, AppError> {
        let settings = &self.state.settings;
        let (registry, chat_default, _) = chat_agent::registry()?;
        let (llm, prompts, _model_name) =
            chat_agent::model_parts(settings, model, &registry, &chat_default)?;
        let history = history_of(&self.state);
        let started = start_answer(
            &history,
            &self.state.chat_jobs,
            user_id,
            conversation_id,
            question,
            &prompts.model,
        )
        .await?;
        let job = Arc::new(ChatJob::new(
            started.answer.id,
            user_id,
            started.conversation.id,
            &prompts.model,
        ));
        let work = self.work_package(llm, prompts, drug_names.to_vec(), job.clone());
        start_in_background(&self.state.chat_jobs, job.clone(), work);
        Ok(job)
    }

    /// 백그라운드 스레드에서 돌릴 일꾸러미. `Send + 'static`만 담는다.
    fn work_package(
        &self,
        llm: Llm,
        prompts: ChatPrompts,
        drug_names: Vec<String>,
        job: Arc<ChatJob>,
    ) -> impl FnOnce() + Send + 'static {
        let state = self.state.clone();
        let jobs = self.state.chat_jobs.clone();
        let handle = tokio::runtime::Handle::current();
        move || {
            let items: Vec<chat_jobs::RunItem> = handle.block_on(async {
                let _turn = jobs.turn(&job);
                let history = history_of(&state);
                let messages = match history_messages(&history, job.conversation_id).await {
                    Ok(messages) => messages,
                    Err(err) => return vec![chat_jobs::RunItem::Fail(err)],
                };
                let slot = Arc::new(chat_agent::ErrorSlot::default());
                let factory = chat_agent::ctx_factory(
                    state.clone(),
                    handle.clone(),
                    job.user_id.to_string(),
                    slot.clone(),
                );
                let embedder = make_embedding(&state.settings);
                let events = match chat_events(
                    &chat_agent::EmbedChat(&embedder),
                    &chat_agent::LlmChat(&llm),
                    &prompts,
                    factory,
                    &messages,
                    &drug_names,
                )
                .await
                {
                    Ok(events) => events,
                    Err(err) => return vec![chat_jobs::RunItem::Fail(err)],
                };
                if let Some(err) = slot.take() {
                    return vec![chat_jobs::RunItem::Fail(err)];
                }
                events
                    .into_iter()
                    .map(|e| chat_jobs::RunItem::Event(Box::new(e)))
                    .collect()
            });
            let history = history_of(&state);
            handle.block_on(run_answer(&job, items, &history));
            // 식약처에서 찾은 설명서는 응답 뒤에 우리 약 데이터에 저장·임베딩한다.
            // mock DB에서는 아무 일도 안 한다 (파이썬 early-return과 같다).
            // 실DB 저장은 `drug_loader` 포팅(9단계)에서 잇는다.
        }
    }
}

/// 진행 상황을 차례로 보낸다. 끊기면 조용히 그만두지만 작업은 계속된다.
async fn send_job(session: &mut impl WsSession, job: &Arc<ChatJob>, mut seq: usize) {
    loop {
        let worker = job.clone();
        let (new, done) = tokio::task::spawn_blocking(move || {
            worker.wait_from(seq, Duration::from_secs(WS_PING_SECONDS))
        })
        .await
        .unwrap_or((Vec::new(), true));
        let had = !new.is_empty();
        for event in new {
            let mut line = event;
            if let Value::Object(ref mut map) = line {
                map.insert("message_id".to_string(), Value::from(job.message_id));
                map.insert("seq".to_string(), Value::from(seq as i64));
            }
            if !session.send_text(line.to_string()).await {
                return;
            }
            seq += 1;
        }
        if done && !had {
            return;
        }
        if !had && !session.send_text(out_json("ping", json!({}))).await {
            return;
        }
    }
}

/// 물음표 없는 검증 실패를 표준 오류로 보낸다.
async fn send_invalid(session: &mut impl WsSession, details: Vec<Value>) {
    let err = AppError::new("VALIDATION_ERROR", INVALID_FORMAT.to_string(), 422)
        .with_details(Value::Array(details));
    session.send_text(out_error(&err)).await;
}

/// WS 채팅 세션 한 번. 인증→준비→요청 루프다. 작업은 세션과 상관없이 돈다.
pub async fn run_session(session: &mut impl WsSession, answerer: &Answerer) {
    let first = match timeout(Duration::from_secs(WS_AUTH_TIMEOUT_SECONDS), session.recv()).await {
        Ok(Recv::Msg(WsIn::Auth { token })) => token,
        Ok(Recv::TooBig) => {
            let err = AppError::new(
                "MESSAGE_TOO_BIG",
                "한 번에 보낼 수 있는 길이를 넘었어요.",
                413,
            );
            session.send_text(out_error(&err)).await;
            session.close(WS_CLOSE_MESSAGE_TOO_BIG).await;
            return;
        }
        Ok(Recv::Msg(_)) => {
            let err = AppError::unauthorized();
            session.send_text(out_error(&err)).await;
            session.close(WS_CLOSE_UNAUTHORIZED).await;
            return;
        }
        _ => {
            // 끊김·시간 초과·JSON 아님: 파이썬처럼 오류 없이 닫는다.
            session.close(WS_CLOSE_UNAUTHORIZED).await;
            return;
        }
    };
    let auth: AuthContext = match authenticate(&answerer.state, &first).await {
        Ok(ctx) => ctx,
        Err(err) => {
            session.send_text(out_error(&err)).await;
            session.close(WS_CLOSE_UNAUTHORIZED).await;
            return;
        }
    };
    // 인증 뒤 사용자별 연결 상한(5). 세션이 끝나면 자리가 비어 다시 받을 수 있다.
    let _ws_slot = match answerer
        .state
        .rate_limiter
        .ws_join(&auth.user.id.to_string())
    {
        Ok(guard) => guard,
        Err(err) => {
            session.send_text(out_error(&err)).await;
            session.close(WS_CLOSE_OVERLOAD).await;
            return;
        }
    };
    session.send_text(out_json("ready", json!({}))).await;
    loop {
        match session.recv().await {
            Recv::TooBig => {
                let err = AppError::new(
                    "MESSAGE_TOO_BIG",
                    "한 번에 보낼 수 있는 길이를 넘었어요.",
                    413,
                );
                session.send_text(out_error(&err)).await;
                session.close(WS_CLOSE_MESSAGE_TOO_BIG).await;
                return;
            }
            Recv::Closed | Recv::Invalid => {
                // JSON이 아니면 파이썬 `receive_json`처럼 세션을 닫는다.
                // 끊김은 조용히 끝난다.
                return;
            }
            Recv::Msg(WsIn::Ask(body)) => {
                let parts = match parse_ask(&body) {
                    Ok(parts) => parts,
                    Err(details) => {
                        send_invalid(session, details).await;
                        continue;
                    }
                };
                // HTTP와 합산되는 사용자별 제한 (분당 6건·동시 1건).
                let uid = auth.user.id.to_string();
                if let Err(err) =
                    answerer.state.rate_limiter.check_user("chat", &uid, 6)
                {
                    session.send_text(out_error(&err)).await;
                    continue;
                }
                let _chat_slot = match answerer.state.rate_limiter.begin_chat(&uid) {
                    Ok(guard) => guard,
                    Err(err) => {
                        session.send_text(out_error(&err)).await;
                        continue;
                    }
                };
                match answerer
                    .start(
                        auth.user.id,
                        parts.conversation_id,
                        &parts.content,
                        &parts.drug_names,
                        parts.model.as_deref(),
                    )
                    .await
                {
                    Ok(job) => {
                        session
                            .send_text(out_json(
                                "started",
                                json!({
                                    "conversation_id": job.conversation_id,
                                    "message_id": job.message_id,
                                }),
                            ))
                            .await;
                        send_job(session, &job, 0).await;
                    }
                    Err(err) => {
                        session.send_text(out_error(&err)).await;
                    }
                }
            }
            Recv::Msg(WsIn::Resume(body)) => {
                let (message_id, from_seq) = match parse_resume(&body) {
                    Ok(parsed) => parsed,
                    Err(details) => {
                        send_invalid(session, details).await;
                        continue;
                    }
                };
                let jobs = &answerer.state.chat_jobs;
                if let Some(job) = jobs.get(message_id, auth.user.id) {
                    send_job(session, &job, from_seq).await;
                    continue;
                }
                // 끝난 작업은 대화 기록의 최종 답으로 이어받는다.
                let history = history_of(&answerer.state);
                let stored = history.get_message(message_id).await.ok().flatten();
                let mut owned = None;
                if let Some(msg) = stored
                    && history
                        .get_conversation(auth.user.id, msg.conversation_id)
                        .await
                        .ok()
                        .flatten()
                        .is_some()
                {
                    owned = Some(msg);
                }
                match owned {
                    Some(msg) => {
                        session.send_text(out_stored(&msg)).await;
                    }
                    None => {
                        let err = AppError::new("NOT_FOUND", ANSWER_NOT_FOUND.to_string(), 404);
                        session.send_text(out_error(&err)).await;
                    }
                }
            }
            Recv::Msg(WsIn::Ping) => {
                session.send_text(out_json("pong", json!({}))).await;
            }
            Recv::Msg(_) => {
                let err = AppError::new("INVALID_REQUEST", INVALID_REQUEST.to_string(), 422);
                session.send_text(out_error(&err)).await;
            }
        }
    }
}

/// `WS /api/v1/chat/ws`. 전역 로그인 확인 밖에 있어 첫 메시지로 토큰을 받는다.
/// 전체 연결 상한(100, 인증 전 포함)을 넘으면 업그레이드 전에 503으로 거부한다.
async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    let total_slot = match state.rate_limiter.ws_enter() {
        Ok(guard) => guard,
        Err(_) => {
            return (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "지금 연결이 많습니다. 잠시 뒤에 다시 시도하세요.",
            )
                .into_response();
        }
    };
    let answerer = Answerer::of(&state);
    ws.on_upgrade(move |socket| async move {
        // 연결이 살아 있는 동안 전체 자리 1개를 차지한다. 끊기면 비워진다.
        let _total_slot = total_slot;
        let mut session = AxumWs { socket };
        run_session(&mut session, &answerer).await;
    })
    .into_response()
}

/// WebSocket 라우터. 로그인 없이 붙고 첫 메시지(`auth`)로 확인한다.
pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/chat/ws", get(ws_handler))
}

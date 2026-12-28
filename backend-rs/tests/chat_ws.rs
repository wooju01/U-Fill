//! 8-2 WS·대화 기록 테스트. Python `tests/test_chat_ws.py`·
//! `test_chat_history.py` 대응 + 경합 케이스다.
//!
//! 가짜 소켓으로 세션 루프를 돌린다. mock LLM이므로 실제 답 만들기를 돈다.
//! 규칙 스위치는 Python 테스트처럼 끈다. 변동값(`chat_id`·생각 시간·시각)은
//! 견준다 (순서·구조는 그대로 본다).

use std::{collections::VecDeque, time::Duration};

use serde_json::{Value, json};
use ufill::{
    app::build_router,
    routers::chat_ws::{Answerer, Recv, WsIn, WsSession, run_session},
};

mod common;

const QUESTION: &str = "와파린 먹을 때 조심할 거 있어?";

fn strict() {
    ufill::services::chat_tools::set_loose_rules(false);
}

struct FakeSession {
    inbound: VecDeque<Recv>,
    outbound: Vec<String>,
    closes: Vec<u16>,
    fail_after: Option<usize>,
    sent: usize,
}

impl FakeSession {
    fn ask(token: &str, body: Value) -> Self {
        Self::script(vec![
            Recv::Msg(WsIn::Auth {
                token: token.to_string(),
            }),
            Recv::Msg(WsIn::Ask(body)),
        ])
    }

    fn script(inbound: Vec<Recv>) -> Self {
        Self {
            inbound: inbound.into(),
            outbound: Vec::new(),
            closes: Vec::new(),
            fail_after: None,
            sent: 0,
        }
    }
}

impl WsSession for FakeSession {
    async fn recv(&mut self) -> Recv {
        self.inbound.pop_front().unwrap_or(Recv::Closed)
    }

    async fn send_text(&mut self, text: String) -> bool {
        if self.fail_after.is_some_and(|n| self.sent >= n) {
            return false;
        }
        self.sent += 1;
        self.outbound.push(text);
        true
    }

    async fn close(&mut self, code: u16) {
        self.closes.push(code);
    }
}

fn parse_out(outbound: &[String]) -> Vec<Value> {
    outbound
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// 변동값을 견준다. `chat_id`(uuid7)·생각 시간·시각은 매번 다르다.
fn scrub(mut body: Value) -> Value {
    match &mut body {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                if key == "chat_id" || key == "seconds" || key == "created_at" {
                    *value = "<VOLATILE>".into();
                } else {
                    scrub_in_place(value);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                scrub_in_place(item);
            }
        }
        _ => {}
    }
    body
}

fn scrub_in_place(body: &mut Value) {
    *body = scrub(body.take());
}

struct Setup {
    state: ufill::state::AppState,
    token: String,
}

async fn setup(login_id: &str) -> Setup {
    strict();
    let state = common::mock_state();
    let app = build_router(state.clone());
    let header = common::login_header(&state, &app, login_id).await;
    let token = header.strip_prefix("Bearer ").unwrap().to_string();
    Setup { state, token }
}

fn answerer(setup: &Setup) -> Answerer {
    Answerer::of(&setup.state)
}

fn ask_body(conversation_id: Option<i64>, content: &str) -> Value {
    let mut ask = json!({"type": "ask", "content": content});
    if let Some(id) = conversation_id {
        ask["conversation_id"] = id.into();
    }
    ask
}

#[tokio::test]
async fn ws_full_ask_flow_matches_python_order() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    let mut session = FakeSession::ask(&setup.token, ask_body(None, QUESTION));
    run_session(&mut session, &answerer).await;

    let out = parse_out(&session.outbound);
    assert_eq!(out[0]["type"], json!("ready"));
    assert_eq!(out[1]["type"], json!("started"));
    let conversation_id = out[1]["conversation_id"].clone();
    let message_id = out[1]["message_id"].clone();
    // 진행 줄: 상태→생각→도구→완료→생각→답쓰기→토막들→완료 (Python과 같은 순서).
    let kinds: Vec<&str> = out[2..]
        .iter()
        .map(|e| e["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "status",
            "thinking",
            "tool",
            "tool_done",
            "thinking",
            "answering",
            "delta",
            "delta",
            "delta",
            "done"
        ]
    );
    // 모든 줄에 작업 번호·순서가 붙는다. 순서는 0부터 하나씩 는다.
    for (i, event) in out[2..].iter().enumerate() {
        assert_eq!(event["message_id"], message_id, "{event}");
        assert_eq!(event["seq"], json!(i as i64), "{event}");
    }
    // 답 블록·근거가 그대로 담긴다 (변동값만 견줌).
    let done = scrub(out[out.len() - 1].clone());
    let response = &done["response"];
    assert!(response["reply"].as_str().unwrap().contains("와파린"));
    assert_eq!(response["chat_id"], json!("<VOLATILE>"));
    let blocks = response["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0]["kind"], json!("tool"));
    assert_eq!(blocks[1]["kind"], json!("answer"));
    // 대화 기록에 질문·완료된 답이 남는다.
    let history = ufill::services::repos::ChatHistory::Mock(setup.state.mem.chat_history.clone());
    let messages = history
        .list_messages(conversation_id.as_i64().unwrap())
        .await
        .unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1].status, "done");
}

#[tokio::test]
async fn ws_bad_ask_keeps_connection() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    let mut session = FakeSession::script(vec![
        Recv::Msg(WsIn::Auth {
            token: setup.token.clone(),
        }),
        Recv::Msg(WsIn::Ask(json!({"type": "ask", "content": ""}))),
        Recv::Msg(WsIn::Ask(json!({"type": "ask", "content": "노이즈"}))),
        Recv::Msg(WsIn::Ping),
    ]);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[0]["type"], json!("ready"));
    assert_eq!(out[1]["type"], json!("error"));
    assert_eq!(out[1]["error"]["code"], json!("VALIDATION_ERROR"));
    assert_eq!(out[2]["type"], json!("started"));
    assert_eq!(out[out.len() - 1]["type"], json!("pong"));
    assert!(session.closes.is_empty());
}

#[tokio::test]
async fn ws_ask_unknown_conversation_is_404_and_keeps_room() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    let mut session = FakeSession::ask(&setup.token, ask_body(Some(999_999), QUESTION));
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[1]["type"], json!("error"));
    assert_eq!(out[1]["error"]["code"], json!("NOT_FOUND"));
    assert_eq!(out[1]["error"]["status"], json!(404));
    // 대화방이 새로 생기지 않는다.
    let history = ufill::services::repos::ChatHistory::Mock(setup.state.mem.chat_history.clone());
    let rooms = history.list_conversations(1, 100).await.unwrap();
    assert!(rooms.is_empty());
}

#[tokio::test]
async fn ws_ask_unknown_model_rejects_before_saving() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    let mut ask = ask_body(None, QUESTION);
    ask["model"] = json!("no-such-model");
    let mut session = FakeSession::ask(&setup.token, ask);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[1]["type"], json!("error"));
    assert_eq!(out[1]["error"]["code"], json!("MODEL_NOT_FOUND"));
    assert_eq!(out[1]["error"]["status"], json!(422));
    let history = ufill::services::repos::ChatHistory::Mock(setup.state.mem.chat_history.clone());
    let rooms = history.list_conversations(1, 100).await.unwrap();
    assert!(rooms.is_empty());
}

#[tokio::test]
async fn ws_unknown_request_is_invalid() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    let mut session = FakeSession::script(vec![
        Recv::Msg(WsIn::Auth {
            token: setup.token.clone(),
        }),
        Recv::Msg(WsIn::Other),
        Recv::Msg(WsIn::Ping),
    ]);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[1]["type"], json!("error"));
    assert_eq!(out[1]["error"]["code"], json!("INVALID_REQUEST"));
    assert_eq!(out[out.len() - 1]["type"], json!("pong"));
}

#[tokio::test]
async fn ws_bad_token_closes_4401_with_error() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    let mut session = FakeSession::script(vec![Recv::Msg(WsIn::Auth {
        token: "엉터리토큰".to_string(),
    })]);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[0]["type"], json!("error"));
    assert_eq!(out[0]["error"]["code"], json!("INVALID_TOKEN"));
    assert_eq!(out[0]["error"]["status"], json!(401));
    assert_eq!(session.closes, vec![4401]);
}

#[tokio::test]
async fn ws_no_token_closes_4401_with_error() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    // 첫 말이 토큰이 아니면 오류를 보내고 닫는다.
    let mut session = FakeSession::script(vec![Recv::Msg(WsIn::Ping)]);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[0]["type"], json!("error"));
    assert_eq!(out[0]["error"]["code"], json!("UNAUTHORIZED"));
    assert_eq!(session.closes, vec![4401]);
}

#[tokio::test]
async fn ws_ping_pong() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    let mut session = FakeSession::script(vec![
        Recv::Msg(WsIn::Auth {
            token: setup.token.clone(),
        }),
        Recv::Msg(WsIn::Ping),
    ]);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[0]["type"], json!("ready"));
    assert_eq!(out[1], json!({"type": "pong"}));
}

#[tokio::test]
async fn ws_resume_finished_returns_stored() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    // 먼저 끝까지 답을 받는다.
    let mut first = FakeSession::ask(&setup.token, ask_body(None, QUESTION));
    run_session(&mut first, &answerer).await;
    let out = parse_out(&first.outbound);
    let message_id = out[1]["message_id"].clone();
    // 작업이 끝나고 메모리에서 사라지면 대화 기록의 최종 답으로 이어받는다.
    setup.state.chat_jobs.remove(message_id.as_i64().unwrap());
    // 다시 연결해 이어받는다.
    let mut session = FakeSession::script(vec![
        Recv::Msg(WsIn::Auth {
            token: setup.token.clone(),
        }),
        Recv::Msg(WsIn::Resume(
            json!({"type": "resume", "message_id": message_id}),
        )),
    ]);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[0]["type"], json!("ready"));
    assert_eq!(out[1]["type"], json!("stored"));
    assert_eq!(out[1]["id"], message_id);
    assert_eq!(out[1]["role"], json!("assistant"));
    assert_eq!(out[1]["status"], json!("done"));
}

#[tokio::test]
async fn ws_resume_running_returns_only_new() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    let mut first = FakeSession::ask(&setup.token, ask_body(None, QUESTION));
    run_session(&mut first, &answerer).await;
    let out = parse_out(&first.outbound);
    let message_id = out[1]["message_id"].clone();
    // 2번째부터 이어받는다 (앞 2개는 건너뜀).
    let mut session = FakeSession::script(vec![
        Recv::Msg(WsIn::Auth {
            token: setup.token.clone(),
        }),
        Recv::Msg(WsIn::Resume(
            json!({"type": "resume", "message_id": message_id, "from_seq": 2}),
        )),
    ]);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[0]["type"], json!("ready"));
    assert!(out.len() > 1);
    assert_eq!(out[1]["seq"], json!(2));
    assert_eq!(out[1]["message_id"], message_id);
}

#[tokio::test]
async fn ws_resume_others_is_404() {
    let setup = setup("testuser").await;
    // 같은 서버에 다른 사용자로 가입한다.
    let app = build_router(setup.state.clone());
    let header = common::login_header(&setup.state, &app, "other").await;
    let other_token = header.strip_prefix("Bearer ").unwrap().to_string();
    let answerer = answerer(&setup);
    let mut first = FakeSession::ask(&setup.token, ask_body(None, QUESTION));
    run_session(&mut first, &answerer).await;
    let out = parse_out(&first.outbound);
    let message_id = out[1]["message_id"].clone();
    // 남의 답은 이어받을 수 없다.
    let mut session = FakeSession::script(vec![
        Recv::Msg(WsIn::Auth { token: other_token }),
        Recv::Msg(WsIn::Resume(
            json!({"type": "resume", "message_id": message_id}),
        )),
    ]);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[1]["type"], json!("error"));
    assert_eq!(out[1]["error"]["code"], json!("NOT_FOUND"));
}

#[tokio::test]
async fn ws_followup_uses_saved_history() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    // 첫 질문으로 방을 만든다.
    let mut first = FakeSession::ask(&setup.token, ask_body(None, "해열진통정 뭐야?"));
    run_session(&mut first, &answerer).await;
    let out = parse_out(&first.outbound);
    let conversation_id = out[1]["conversation_id"].as_i64().unwrap();
    // 같은 방에서 "요약해줘" 하면 앞 답변을 대화 기록에서 읽어 요약한다 (도구 없이).
    let mut session = FakeSession::ask(&setup.token, ask_body(Some(conversation_id), "요약해줘"));
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[1]["conversation_id"], json!(conversation_id));
    let done = out.last().unwrap();
    assert_eq!(done["type"], json!("done"));
    assert_eq!(done["response"]["tools_used"], json!(["앞 답변 요약"]));
    // 질문·답이 2짝 쌓인다.
    let app = build_router(setup.state.clone());
    let header = format!("Bearer {}", setup.token);
    let (_, body) = common::call(
        &app,
        "GET",
        &format!("/api/v1/chat/conversations/{conversation_id}"),
        Some(&header),
        None,
    )
    .await;
    let roles: Vec<&str> = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["user", "assistant", "user", "assistant"]);
}

#[tokio::test]
async fn ws_second_ask_while_running_is_409() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    // 첫 질문을 던지고, 끝나기 전에 같은 방에 또 물으면 409다.
    let mut first = FakeSession::ask(&setup.token, ask_body(None, QUESTION));
    run_session(&mut first, &answerer).await;
    let out = parse_out(&first.outbound);
    let conversation_id = out[1]["conversation_id"].as_i64().unwrap();
    // 돌아가는 작업을 메모리에 살려 둔다 (끝나기 전 상태 재현).
    use std::sync::Arc;
    setup
        .state
        .chat_jobs
        .add(Arc::new(ufill::services::chat_jobs::ChatJob::new(
            999_999,
            1,
            conversation_id,
            "",
        )));
    let mut session = FakeSession::script(vec![
        Recv::Msg(WsIn::Auth {
            token: setup.token.clone(),
        }),
        Recv::Msg(WsIn::Ask(ask_body(Some(conversation_id), "또 질문"))),
    ]);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[1]["type"], json!("error"));
    assert_eq!(out[1]["error"]["code"], json!("CHAT_BUSY"));
}

#[tokio::test]
async fn ws_disconnect_keeps_answer_running() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    // started만 받고 끊긴다 (send 1번 뒤 실패).
    let mut session = FakeSession::ask(&setup.token, ask_body(None, QUESTION));
    session.fail_after = Some(1);
    run_session(&mut session, &answerer).await;
    // 연결은 끊겼지만 답은 끝까지 만들어진다.
    let history = ufill::services::repos::ChatHistory::Mock(setup.state.mem.chat_history.clone());
    let start = std::time::Instant::now();
    loop {
        let rooms = history.list_conversations(1, 100).await.unwrap();
        let done = history
            .list_messages(rooms[0].id)
            .await
            .unwrap()
            .iter()
            .any(|m| m.role == "assistant" && m.status == "done");
        if done {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn ws_resume_unknown_is_404_and_keeps_open() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    let mut session = FakeSession::script(vec![
        Recv::Msg(WsIn::Auth {
            token: setup.token.clone(),
        }),
        Recv::Msg(WsIn::Resume(
            json!({"type": "resume", "message_id": 999_999}),
        )),
        Recv::Msg(WsIn::Ping),
    ]);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[1]["type"], json!("error"));
    assert_eq!(out[1]["error"]["status"], json!(404));
    assert_eq!(out[out.len() - 1], json!({"type": "pong"}));
}

#[tokio::test]
async fn ws_ask_with_chosen_model_saves_model() {
    let setup = setup("testuser").await;
    let answerer = answerer(&setup);
    let mut ask = ask_body(None, "타이레놀 부작용 알려줘");
    ask["model"] = json!("medgemma2");
    let mut session = FakeSession::ask(&setup.token, ask);
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[1]["type"], json!("started"));
    let conversation_id = out[1]["conversation_id"].as_i64().unwrap();
    let done = out.last().unwrap();
    assert_eq!(done["type"], json!("done"));
    // 답한 모델을 대화 기록에 남긴다.
    let app = build_router(setup.state.clone());
    let header = format!("Bearer {}", setup.token);
    let (_, body) = common::call(
        &app,
        "GET",
        &format!("/api/v1/chat/conversations/{conversation_id}"),
        Some(&header),
        None,
    )
    .await;
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(
        messages[messages.len() - 1]["extra"]["model"],
        json!("medgemma2")
    );
}

#[tokio::test]
async fn conversations_crud_matches_python() {
    use axum::http::StatusCode;
    strict();
    let state = common::mock_state();
    let app = build_router(state.clone());
    let header = common::login_header(&state, &app, "testuser").await;
    // 로그인 필수.
    let (status, _) = common::call(&app, "GET", "/api/v1/chat/conversations", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // ask로 방을 만든다.
    let answerer = answerer(&Setup {
        state: state.clone(),
        token: header.strip_prefix("Bearer ").unwrap().to_string(),
    });
    let token = header.strip_prefix("Bearer ").unwrap().to_string();
    let mut session = FakeSession::ask(&token, ask_body(None, "해열진통정 뭐야?"));
    run_session(&mut session, &answerer).await;
    let out = parse_out(&session.outbound);
    let conv_id = out[1]["conversation_id"].as_i64().unwrap();
    let url = format!("/api/v1/chat/conversations/{conv_id}");
    // 목록에 보인다.
    let (status, body) = common::call(
        &app,
        "GET",
        "/api/v1/chat/conversations",
        Some(&header),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    // 제목 바꾸기: 앞뒤 공백·줄바꿈 정리.
    let (status, body) = common::call(
        &app,
        "PATCH",
        &url,
        Some(&header),
        Some(json!({"title": "  해열제\n 정리 "})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["conversation"]["title"], json!("해열제 정리"));
    // 빈 제목·너무 긴 제목은 422, 없는 방은 404.
    let (status, _) = common::call(
        &app,
        "PATCH",
        &url,
        Some(&header),
        Some(json!({"title": "   "})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = common::call(
        &app,
        "PATCH",
        &url,
        Some(&header),
        Some(json!({"title": "가".repeat(101)})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, body) = common::call(
        &app,
        "PATCH",
        "/api/v1/chat/conversations/99999",
        Some(&header),
        Some(json!({"title": "x"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], json!("NOT_FOUND"));
    // 지우면 내용도 사라진다.
    let (status, body) = common::call(&app, "DELETE", &url, Some(&header), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["id"], json!(conv_id));
    let (status, _) = common::call(&app, "GET", &url, Some(&header), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = common::call(&app, "DELETE", &url, Some(&header), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// B 묶음: WS 상한 테스트 (전체 100·사용자당 5·메시지 1MB, 해제는 Drop).

#[test]
fn ws_total_limit_and_release() {
    use std::sync::Arc;
    use ufill::rate_limit::{RateLimiter, WS_MAX_CONNECTIONS};
    let limiter = Arc::new(RateLimiter::new());
    let mut held = Vec::new();
    for _ in 0..WS_MAX_CONNECTIONS {
        held.push(limiter.ws_enter().expect("상한 안에서는 들어간다"));
    }
    let err = limiter.ws_enter().expect_err("101번째는 거부된다");
    assert_eq!(err.code, "TOO_MANY_REQUESTS");
    // 전부 끊으면(가드 해제) 다시 받을 수 있다.
    drop(held);
    limiter.ws_enter().expect("해제 뒤에는 들어간다");
}

#[test]
fn ws_per_user_limit_and_release() {
    use std::sync::Arc;
    use ufill::rate_limit::{RateLimiter, WS_MAX_PER_USER};
    let limiter = Arc::new(RateLimiter::new());
    let mut held = Vec::new();
    for _ in 0..WS_MAX_PER_USER {
        held.push(limiter.ws_join("7").expect("5개까지는 들어간다"));
    }
    let err = limiter.ws_join("7").expect_err("6번째는 거부된다");
    assert_eq!(err.code, "TOO_MANY_REQUESTS");
    // 다른 사용자는 영향받지 않는다.
    limiter.ws_join("8").expect("다른 사용자는 들어간다");
    // 하나를 끊으면(가드 해제) 다시 받을 수 있다.
    held.pop();
    limiter.ws_join("7").expect("해제 뒤에는 들어간다");
}

#[test]
fn ws_decode_text_limits_size() {
    use ufill::rate_limit::WS_MAX_MESSAGE_BYTES;
    use ufill::routers::chat_ws::decode_ws_text;
    // 딱 상한까지는 받고, 1바이트만 넘어도 거부한다.
    let ok = "a".repeat(WS_MAX_MESSAGE_BYTES);
    assert!(!matches!(decode_ws_text(&ok), Recv::TooBig));
    let big = "a".repeat(WS_MAX_MESSAGE_BYTES + 1);
    assert!(matches!(decode_ws_text(&big), Recv::TooBig));
    // 작은 JSON은 종류대로 나눈다.
    assert!(matches!(
        decode_ws_text(r#"{"type": "ping"}"#),
        Recv::Msg(WsIn::Ping)
    ));
    assert!(matches!(decode_ws_text("{{깨짐"), Recv::Invalid));
}

/// 상한을 넘긴 메시지는 안내 뒤 1009로 닫는다.
#[tokio::test]
async fn ws_oversize_message_closes_1009() {
    let setup = setup("bigmsg").await;
    let mut session = FakeSession::script(vec![
        Recv::Msg(WsIn::Auth {
            token: setup.token.clone(),
        }),
        Recv::TooBig,
    ]);
    run_session(&mut session, &answerer(&setup)).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[0]["type"], json!("ready"));
    assert_eq!(out[1]["error"]["code"], json!("MESSAGE_TOO_BIG"));
    assert_eq!(session.closes, vec![1009]);
}

/// 사용자당 5개를 넘긴 세션은 안내 뒤 1013으로 닫고, 끊으면 다시 받는다.
#[tokio::test]
async fn ws_user_limit_rejects_sixth_session() {
    let setup = setup("crowded").await;
    // 같은 사용자로 5자리를 미리 채운다.
    let mut held = Vec::new();
    for _ in 0..5 {
        held.push(setup.state.rate_limiter.ws_join("1").unwrap());
    }
    let mut session = FakeSession::script(vec![Recv::Msg(WsIn::Auth {
        token: setup.token.clone(),
    })]);
    run_session(&mut session, &answerer(&setup)).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[0]["error"]["code"], json!("TOO_MANY_REQUESTS"));
    assert_eq!(session.closes, vec![1013]);
    // 하나가 끝나면(가드 해제) 새 세션이 준비까지 간다.
    held.pop();
    let mut session = FakeSession::script(vec![Recv::Msg(WsIn::Auth {
        token: setup.token.clone(),
    })]);
    run_session(&mut session, &answerer(&setup)).await;
    let out = parse_out(&session.outbound);
    assert_eq!(out[0]["type"], json!("ready"));
}

//! 8-2 작업대 테스트. Python `tests/test_chat_jobs.py` 대응이다
//! (`test_embed_labels_*` 1개는 `drug_loader` 포팅(9단계)에서 잇는다).
//!
//! mock LLM으로 실제 답 만들기를 돌린다. 규칙 스위치는 Python 테스트처럼 끈다.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use ufill::{
    app::build_router,
    routers::chat_ws::Answerer,
    schemas::chat::{AgentStep, ChatBlock, ChatEvent, ChatResponse},
    services::{
        chat_jobs::{ChatJob, ChatJobs, FAILED_REPLY, WAITING_TURN, run_answer, start_answer},
        repos::ChatHistory,
    },
};

mod common;

fn strict() {
    ufill::services::chat_tools::set_loose_rules(false);
}

fn mock_history(state: &ufill::state::AppState) -> ChatHistory {
    ChatHistory::Mock(state.mem.chat_history.clone())
}

fn jobs_of(state: &ufill::state::AppState) -> &ChatJobs {
    &state.chat_jobs
}

/// 끝날 때까지 기다린다. 결과를 돌려준다.
async fn wait_done(job: &Arc<ChatJob>, limit: Duration) -> Vec<Value> {
    let worker = job.clone();
    tokio::task::spawn_blocking(move || {
        let start = Instant::now();
        let mut seq = 0;
        let mut all = Vec::new();
        loop {
            let (new, done) = worker.wait_from(seq, Duration::from_secs(5));
            seq += new.len();
            all.extend(new);
            if done {
                return all;
            }
            assert!(start.elapsed() < limit, "답이 끝나지 않음");
        }
    })
    .await
    .unwrap()
}

fn tool_event(tool: &str, query: &str, found: bool, done: bool) -> ChatEvent {
    ChatEvent {
        event_type: if done {
            "tool_done".to_string()
        } else {
            "tool".to_string()
        },
        message: String::new(),
        step: Some(AgentStep {
            thought: "생각".to_string(),
            tool: tool.to_string(),
            query: query.to_string(),
            found,
            by_rule: true,
            failed: false,
            anchor: None,
        }),
        text: None,
        response: None,
        error: None,
    }
}

fn done_event(reply: &str) -> ChatEvent {
    ChatEvent {
        event_type: "done".to_string(),
        message: "완료".to_string(),
        step: None,
        text: None,
        response: Some(ChatResponse {
            disclaimer: String::new(),
            reply: reply.to_string(),
            blocks: vec![ChatBlock {
                kind: "answer".to_string(),
                chat_id: String::new(),
                seq: 2,
                step: None,
                text: reply.to_string(),
                seconds: None,
            }],
            chat_id: String::new(),
            sources: vec![],
            label_sources: vec![],
            web_sources: vec![],
            record_sources: vec![],
            tools_used: vec![],
            suggestions: vec![],
            steps: vec![],
            links: vec![],
            emergency: false,
            place_map: None,
        }),
        error: None,
    }
}

#[tokio::test]
async fn start_answer_saves_question_and_pending() {
    strict();
    let state = common::mock_state();
    let app = build_router(state.clone());
    let _header = common::login_header(&state, &app, "testuser").await;
    let history = mock_history(&state);
    let answerer = Answerer::of(&state);
    let job = answerer
        .start(USER_ID, None, "와파린 알려줘", &[], None)
        .await
        .unwrap();
    assert!(job.message_id > 0);
    let messages = history.list_messages(job.conversation_id).await.unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].role, "user");
    assert_eq!(messages[0].content, "와파린 알려줘");
    assert_eq!(messages[1].role, "assistant");
    assert_eq!(messages[1].status, "pending");
    wait_done(&job, Duration::from_secs(60)).await;
}

/// mock 저장소는 비어 있어 처음 가입한 사용자가 id 1이다.
const USER_ID: i64 = 1;

#[tokio::test]
async fn start_answer_rejects_unknown_conversation() {
    strict();
    let state = common::mock_state();
    let history = mock_history(&state);
    let err = start_answer(&history, jobs_of(&state), 1, Some(999_999), "q", "")
        .await
        .unwrap_err();
    assert_eq!((err.code, err.status), ("NOT_FOUND", 404));
}

#[tokio::test]
async fn start_answer_rejects_busy_conversation() {
    strict();
    let state = common::mock_state();
    let history = mock_history(&state);
    let jobs = jobs_of(&state);
    let conv = history.create_conversation(1, "첫 질문").await.unwrap();
    jobs.add(Arc::new(ChatJob::new(7, 1, conv.id, "")));
    let err = start_answer(&history, jobs, 1, Some(conv.id), "q", "")
        .await
        .unwrap_err();
    assert_eq!((err.code, err.status), ("CHAT_BUSY", 409));
}

#[tokio::test]
async fn start_answer_rejects_photo_conversation() {
    strict();
    let state = common::mock_state();
    let history = mock_history(&state);
    let jobs = jobs_of(&state);
    let conv = history.create_conversation(1, "첫 질문").await.unwrap();
    jobs.photo_started(conv.id);
    let err = start_answer(&history, jobs, 1, Some(conv.id), "q", "")
        .await
        .unwrap_err();
    assert_eq!(
        (err.code, err.message.as_str(), err.status),
        (
            "CHAT_BUSY",
            "이 대화에서 사진을 분석하는 중이에요. 끝난 뒤에 다시 올려 주세요.",
            409
        )
    );
}

#[tokio::test]
async fn run_answer_saves_blocks_and_final() {
    strict();
    let state = common::mock_state();
    let history = mock_history(&state);
    use ufill::services::chat_jobs::RunItem;
    let started = start_answer(&history, jobs_of(&state), USER_ID, None, "q", "")
        .await
        .unwrap();
    let job = Arc::new(ChatJob::new(
        started.answer.id,
        USER_ID,
        started.conversation.id,
        "",
    ));
    run_answer(
        &job,
        vec![
            RunItem::Event(Box::new(tool_event(
                "우리 약 정보 검색",
                "와파린",
                false,
                false,
            ))),
            RunItem::Event(Box::new(ChatEvent {
                event_type: "delta".to_string(),
                message: String::new(),
                step: None,
                text: Some("조심하세요".to_string()),
                response: None,
                error: None,
            })),
            RunItem::Event(Box::new(tool_event(
                "우리 약 정보 검색",
                "와파린",
                true,
                true,
            ))),
            RunItem::Event(Box::new(done_event("조심하세요"))),
        ],
        &history,
    )
    .await;
    assert!(job.done());
    let (events, done) = job.wait_from(0, Duration::from_millis(10));
    assert!(done);
    // 진행 3줄 + 완료 1줄이 쌓인다.
    assert_eq!(events.len(), 4);
    let saved = history.get_message(job.message_id).await.unwrap().unwrap();
    assert_eq!(saved.status, "done");
    assert_eq!(saved.content, "조심하세요");
    // 화면에 다시 그릴 근거 등은 extra에 (답 글자는 content에만).
    let extra = saved.extra.unwrap();
    assert!(!extra.contains_key("reply"));
    assert_eq!(extra["emergency"], json!(false));
}

#[tokio::test]
async fn run_answer_marks_failed_on_error() {
    strict();
    let state = common::mock_state();
    let history = mock_history(&state);
    let started = start_answer(&history, jobs_of(&state), USER_ID, None, "q", "")
        .await
        .unwrap();
    let job = Arc::new(ChatJob::new(
        started.answer.id,
        USER_ID,
        started.conversation.id,
        "",
    ));
    let err = ufill::errors::AppError::new("LLM_TIMEOUT", "응답이 늦어지고 있어요.", 504);
    run_answer(
        &job,
        vec![ufill::services::chat_jobs::RunItem::Fail(err)],
        &history,
    )
    .await;
    assert!(job.done());
    let (events, _) = job.wait_from(0, Duration::from_millis(10));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["type"], json!("error"));
    assert_eq!(events[0]["error"]["code"], json!("LLM_TIMEOUT"));
    let saved = history.get_message(job.message_id).await.unwrap().unwrap();
    assert_eq!(saved.status, "error");
    assert_eq!(saved.content, FAILED_REPLY);
}

#[tokio::test]
async fn run_answer_saves_steps_and_marks_interrupted_call_failed() {
    // 결과 없음(found=False)과 오류로 끊긴 호출(failed=True)을 나눠 저장한다.
    strict();
    let state = common::mock_state();
    let history = mock_history(&state);
    let started = start_answer(&history, jobs_of(&state), USER_ID, None, "q", "")
        .await
        .unwrap();
    let job = Arc::new(ChatJob::new(
        started.answer.id,
        USER_ID,
        started.conversation.id,
        "",
    ));
    let empty = AgentStep {
        thought: String::new(),
        tool: "우리 약 정보 검색".to_string(),
        query: "보드카".to_string(),
        found: false,
        by_rule: true,
        failed: false,
        anchor: None,
    };
    let cut = AgentStep {
        tool: "식약처 약 설명서".to_string(),
        ..empty.clone()
    };
    let err = ufill::errors::AppError::new("LLM_TIMEOUT", "응답이 늦어지고 있어요.", 504);
    run_answer(
        &job,
        vec![
            ufill::services::chat_jobs::RunItem::Event(Box::new(tool_event(
                "우리 약 정보 검색",
                "보드카",
                false,
                false,
            ))),
            ufill::services::chat_jobs::RunItem::Event(Box::new(tool_event(
                "우리 약 정보 검색",
                "보드카",
                false,
                true,
            ))),
            ufill::services::chat_jobs::RunItem::Event(Box::new(tool_event(
                "식약처 약 설명서",
                "보드카",
                false,
                false,
            ))),
            ufill::services::chat_jobs::RunItem::Fail(err),
        ],
        &history,
    )
    .await;
    let _ = (empty, cut);
    let saved = history.get_message(job.message_id).await.unwrap().unwrap();
    assert_eq!(saved.status, "error");
    let steps = saved.extra.unwrap()["steps"].clone();
    let steps = steps.as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0]["tool"], json!("우리 약 정보 검색"));
    assert_eq!(steps[0]["failed"], json!(false));
    assert_eq!(steps[1]["tool"], json!("식약처 약 설명서"));
    assert_eq!(steps[1]["failed"], json!(true));
}

#[tokio::test]
async fn wait_from_returns_buffered_progress() {
    strict();
    let job = Arc::new(ChatJob::new(1, 1, 1, ""));
    job.push(json!({"type": "status"}));
    job.push(json!({"type": "delta"}));
    // 타이머: 두 번째부터만 읽는다.
    let (new, done) = job.wait_from(1, Duration::from_millis(10));
    assert_eq!(new.len(), 1);
    assert!(!done);
    // 끝내기 전에 새 진행 상황이 없으면 타임아웃까지 기다린다.
    let start = Instant::now();
    let (new, done) = job.wait_from(2, Duration::from_millis(200));
    assert!(new.is_empty());
    assert!(!done);
    assert!(start.elapsed() >= Duration::from_millis(200));
}

#[tokio::test]
async fn jobs_keeps_only_owner_and_expires() {
    strict();
    let jobs = ChatJobs::with_ttl(Duration::from_millis(50));
    let first = Arc::new(ChatJob::new(1, 1, 1, ""));
    jobs.add(first.clone());
    assert!(jobs.get(1, 1).is_some());
    // 남의 작업은 못 가져간다.
    assert!(jobs.get(1, 2).is_none());
    // 끝난 지 오래된 작업은 만료된다.
    first.finish();
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(jobs.get(1, 1).is_none());
}

#[tokio::test]
async fn history_messages_skips_unfinished_and_starts_with_user() {
    strict();
    let state = common::mock_state();
    let history = mock_history(&state);
    let conv = history.create_conversation(1, "첫 질문").await.unwrap();
    // 답 없는 질문 + 실패한 답 + 빈 질문은 건너뛴다.
    history
        .add_message(conv.id, "user", "첫 질문", "done", None)
        .await
        .unwrap();
    history
        .add_message(conv.id, "assistant", "끝난 답", "done", None)
        .await
        .unwrap();
    let pending = history
        .add_message(conv.id, "assistant", "", "pending", None)
        .await
        .unwrap();
    let _ = pending;
    history
        .add_message(conv.id, "user", "   ", "done", None)
        .await
        .unwrap();
    history
        .add_message(conv.id, "user", "두 번째 질문", "done", None)
        .await
        .unwrap();
    // 맨 끝 질문에는 빈 답(pending)이 따라온다 (실제 ask와 같은 모양).
    history
        .add_message(conv.id, "assistant", "", "pending", None)
        .await
        .unwrap();
    let turns = ufill::services::chat_jobs::history_messages(&history, conv.id)
        .await
        .unwrap();
    // 끝난 짝 1개 + 맨 끝 지금 질문 1개. 사용자 말로 시작한다.
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[0].role, "user");
    assert_eq!(turns[0].content, "첫 질문");
    assert_eq!(turns[1].role, "assistant");
    assert_eq!(turns[2].content, "두 번째 질문");
}

#[tokio::test]
async fn wait_idle_waits_for_running_job() {
    strict();
    let jobs = Arc::new(ChatJobs::default());
    // 돌고 있는 작업이 없으면 바로 참이다.
    assert!(jobs.wait_idle(Duration::from_secs(1), Duration::from_millis(10)));
    let job = Arc::new(ChatJob::new(1, 1, 1, ""));
    jobs.add(job.clone());
    // 끝내지 않으면 시간 안에 거짓이다.
    assert!(!jobs.wait_idle(Duration::from_millis(50), Duration::from_millis(10)));
    let worker = job.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        worker.finish();
    });
    assert!(jobs.wait_idle(Duration::from_secs(5), Duration::from_millis(10)));
}

#[tokio::test]
async fn answerers_take_turns() {
    strict();
    let jobs = Arc::new(ChatJobs::default());
    let first = Arc::new(ChatJob::new(1, 1, 1, ""));
    let second = Arc::new(ChatJob::new(2, 1, 2, ""));
    let _guard = jobs.turn(&first);
    // 차례를 못 잡으면 기다린다는 진행 상황을 먼저 보낸다.
    let jobs2 = jobs.clone();
    let second2 = second.clone();
    let waiter = std::thread::spawn(move || {
        let _guard = jobs2.turn(&second2);
    });
    // 기다리는 동안 표시가 남는다.
    let start = Instant::now();
    loop {
        if second.waiting() {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    let (events, _) = second.wait_from(0, Duration::from_millis(10));
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0]["message"],
        Value::String(WAITING_TURN.to_string())
    );
    drop(_guard);
    waiter.join().unwrap();
    assert!(!second.waiting());
}

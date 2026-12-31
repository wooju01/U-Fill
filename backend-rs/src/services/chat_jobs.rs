//! F07 AI 채팅 답변 작업: 연결과 상관없이 서버가 답을 끝까지 만들고 대화 기록(DB)에 저장한다.
//! Python `services/chat_jobs.py`의 대응이다.
//!
//! 질문이 오면 사용자 질문과 빈 답(pending)을 대화 기록에 먼저 넣고
//! (`start_answer`), 백그라운드 스레드가 `chat_events`를 끝까지 돌리며 진행
//! 상황을 작업 버퍼에 쌓는다 (`run_answer`). 끝나면 최종 답·근거를 대화 기록에
//! 채운다 (done / error). 화면(WebSocket)은 버퍼를 읽어 실시간으로 보여 준다.
//! 새로고침 뒤에는 받은 곳부터 다시 읽는다 (`wait_from`).
//!
//! 연결이 끊겨도 답 만들기는 계속된다. 서버가 다시 켜지면 만들던 답은 이어 갈
//! 수 없어 시작할 때 error로 바꾼다 (`fail_pending`).
//! 작업은 서버 메모리에만 있으므로 프로세스가 하나일 때만 이어받을 수 있다.
//! 답은 서버 전체에서 한 번에 하나씩 만든다 (`turn`).

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    errors::AppError,
    schemas::{
        chat::{ChatEvent, ChatMessage},
        chat_history::{Conversation, StoredMessage},
    },
    services::repos::ChatHistory,
};

/// AI에게 넘기는 대화 기록 최대 개수 (`ChatRequest.messages` 상한과 같음).
pub const HISTORY_LIMIT: usize = 20;
/// 끝난 작업을 메모리에 두는 시간(초). 그 뒤 이어받기는 대화 기록(DB)의 최종 답으로 한다.
pub const FINISHED_TTL_SECONDS: u64 = 600;
/// 답이 끝난 뒤 임베딩이 다른 답변이 끝나기를 기다리는 최대 시간(초). 넘으면 그냥 임베딩한다.
pub const IDLE_WAIT_SECONDS: u64 = 600;
/// 다른 답을 만드는 중이라 차례를 기다릴 때 보여 주는 말.
pub const WAITING_TURN: &str = "다른 질문의 답을 만드는 중이라 차례를 기다리고 있어요";
/// 답을 만드는 중 실패했을 때 대화 기록에 남기는 말.
pub const FAILED_REPLY: &str = "답변을 만드는 중에 오류가 났어요. 다시 물어봐 주세요.";
/// 서버가 다시 켜져 중단된 답에 남기는 말.
pub const INTERRUPTED_REPLY: &str =
    "답변을 만드는 중에 서버가 다시 시작돼 중단됐어요. 다시 물어봐 주세요.";
/// 새 진행 상황이 없을 때 연결 확인 메시지를 보내는 간격(초).
pub const WS_PING_SECONDS: u64 = 15;

pub const PHOTO_TITLE: &str = "사진으로 약 찾기";
pub const PHOTO_BUSY: &str = "이 대화에서 사진을 분석하는 중이에요. 끝난 뒤에 다시 올려 주세요.";
const ANSWER_BUSY_PHOTO: &str =
    "이 대화에서 아직 답변을 만드는 중이에요. 끝난 뒤에 다시 올려 주세요.";
const ANSWER_BUSY_ASK: &str =
    "이 대화에서 아직 답변을 만드는 중이에요. 끝난 뒤에 다시 물어봐 주세요.";

/// 답 하나를 만드는 작업. 진행 상황(`ChatEvent`를 JSON으로 바꾼 것)을 차례로 쌓는다.
pub struct ChatJob {
    /// 대화 기록의 답(assistant) 번호 — 작업 번호로 쓴다.
    pub message_id: i64,
    pub user_id: i64,
    pub conversation_id: i64,
    /// 답한 채팅 모델 (대화 기록에 함께 남겨 그 대화를 열면 화면이 이 모델을 고른다).
    pub model: String,
    inner: Mutex<JobInner>,
    cond: Condvar,
}

struct JobInner {
    events: Vec<Value>,
    done: bool,
    /// 다른 답이 끝나기를 기다리는 중 (목록에 '답변 대기 중').
    waiting: bool,
    finished_at: Option<Instant>,
}

impl ChatJob {
    pub fn new(message_id: i64, user_id: i64, conversation_id: i64, model: &str) -> Self {
        Self {
            message_id,
            user_id,
            conversation_id,
            model: model.to_string(),
            inner: Mutex::new(JobInner {
                events: Vec::new(),
                done: false,
                waiting: false,
                finished_at: None,
            }),
            cond: Condvar::new(),
        }
    }

    /// 진행 상황 하나를 쌓는다.
    pub fn push(&self, event: Value) {
        let mut inner = self.inner.lock().expect("잠금 오류");
        inner.events.push(event);
        self.cond.notify_all();
    }

    /// 답 만들기가 끝났다.
    pub fn finish(&self) {
        let mut inner = self.inner.lock().expect("잠금 오류");
        inner.done = true;
        inner.finished_at = Some(Instant::now());
        self.cond.notify_all();
    }

    pub fn done(&self) -> bool {
        self.inner.lock().expect("잠금 오류").done
    }

    pub fn waiting(&self) -> bool {
        self.inner.lock().expect("잠금 오류").waiting
    }

    fn set_waiting(&self, waiting: bool) {
        self.inner.lock().expect("잠금 오류").waiting = waiting;
    }

    /// `index`번째부터 쌓인 진행 상황과 끝났는지. 새 것이 없고 안 끝났으면
    /// `timeout`까지 기다린다.
    pub fn wait_from(&self, index: usize, timeout: Duration) -> (Vec<Value>, bool) {
        let inner = self.inner.lock().expect("잠금 오류");
        let guard = self
            .cond
            .wait_timeout_while(inner, timeout, |state| {
                state.events.len() <= index && !state.done
            })
            .expect("잠금 오류")
            .0;
        let events = guard.events[guard.events.len().min(index)..].to_vec();
        let done = guard.done;
        (events, done)
    }
}

/// 지금 서버에서 돌고 있는(또는 막 끝난) 답변 작업들. 사용자는 자기 작업만 이어받는다.
pub struct ChatJobs {
    jobs: Mutex<HashMap<i64, Arc<ChatJob>>>,
    /// 답은 서버 전체에서 한 번에 하나씩 만든다.
    turn: Mutex<()>,
    ttl: Duration,
    photos: Mutex<HashSet<i64>>,
}

impl std::fmt::Debug for ChatJobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let jobs = self.jobs.lock().expect("잠금 오류");
        f.debug_struct("ChatJobs")
            .field("jobs", &jobs.len())
            .field("ttl", &self.ttl)
            .finish()
    }
}

impl Default for ChatJobs {
    fn default() -> Self {
        Self {
            jobs: Mutex::new(HashMap::new()),
            turn: Mutex::new(()),
            ttl: Duration::from_secs(FINISHED_TTL_SECONDS),
            photos: Mutex::new(HashSet::new()),
        }
    }
}

impl ChatJobs {
    /// 끝난 작업을 메모리에 두는 시간을 바꾼다 (테스트용).
    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            ttl,
            ..Self::default()
        }
    }

    /// 사진을 분석하는 중인 대화방으로 남긴다.
    pub fn photo_started(&self, conversation_id: i64) {
        self.photos
            .lock()
            .expect("잠금 오류")
            .insert(conversation_id);
    }

    /// 사진 분석이 끝난 대화방을 풀어준다.
    pub fn photo_finished(&self, conversation_id: i64) {
        self.photos
            .lock()
            .expect("잠금 오류")
            .remove(&conversation_id);
    }

    /// 이 대화방에서 사진을 분석하는 중인지.
    pub fn photo_in(&self, conversation_id: i64) -> bool {
        self.photos
            .lock()
            .expect("잠금 오류")
            .contains(&conversation_id)
    }

    /// 이 작업의 차례가 올 때까지 기다린다. 기다려야 하면 화면에 기다린다는
    /// 진행 상황을 먼저 보낸다. 가드는 차례를 쥐고 있는 동안만 둔다.
    pub fn turn(&self, job: &Arc<ChatJob>) -> TurnGuard<'_> {
        match self.turn.try_lock() {
            Ok(guard) => TurnGuard {
                _guard: guard,
                job: job.clone(),
            },
            Err(_) => {
                job.set_waiting(true);
                job.push(status_event(WAITING_TURN));
                let guard = self.turn.lock().expect("잠금 오류");
                job.set_waiting(false);
                TurnGuard {
                    _guard: guard,
                    job: job.clone(),
                }
            }
        }
    }

    /// 작업을 등록한다. 끝난 지 오래된 작업은 먼저 지운다.
    pub fn add(&self, job: Arc<ChatJob>) {
        let mut jobs = self.jobs.lock().expect("잠금 오류");
        cleanup(&mut jobs, self.ttl);
        jobs.insert(job.message_id, job);
    }

    /// 내 작업만 돌려준다. 끝난 지 오래된 작업은 먼저 지운다.
    pub fn get(&self, message_id: i64, user_id: i64) -> Option<Arc<ChatJob>> {
        let mut jobs = self.jobs.lock().expect("잠금 오류");
        cleanup(&mut jobs, self.ttl);
        let job = jobs.get(&message_id)?.clone();
        if job.user_id == user_id {
            Some(job)
        } else {
            None
        }
    }

    /// 작업을 메모리에서 지운다. 만료와 같이 이어받기는 대화 기록으로만 된다.
    pub fn remove(&self, message_id: i64) -> bool {
        self.jobs
            .lock()
            .expect("잠금 오류")
            .remove(&message_id)
            .is_some()
    }

    /// 이 대화방에서 아직 끝나지 않은 작업 (한 대화방에서는 한 번에 하나만 답한다).
    pub fn running_in(&self, conversation_id: i64) -> Option<Arc<ChatJob>> {
        self.jobs
            .lock()
            .expect("잠금 오류")
            .values()
            .find(|job| job.conversation_id == conversation_id && !job.done())
            .cloned()
    }

    /// 돌고 있는 답변 작업이 없을 때까지 기다린다. 시간 안에 비면 `true`.
    /// 답이 끝난 뒤의 임베딩(설명서 저장)이 쓴다.
    pub fn wait_idle(&self, timeout: Duration, poll: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let busy = self
                .jobs
                .lock()
                .expect("잠금 오류")
                .values()
                .any(|job| !job.done());
            if !busy {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(poll);
        }
    }
}

/// 끝난 지 오래된 작업을 지운다.
fn cleanup(jobs: &mut HashMap<i64, Arc<ChatJob>>, ttl: Duration) {
    let now = Instant::now();
    jobs.retain(|_, job| {
        let inner = job.inner.lock().expect("잠금 오류");
        !(inner.done
            && inner
                .finished_at
                .is_some_and(|at| now.duration_since(at) > ttl))
    });
}

/// 차례를 쥐는 동안만 두는 가드. 놓으면 다음 차례로 넘어간다.
pub struct TurnGuard<'a> {
    _guard: MutexGuard<'a, ()>,
    job: Arc<ChatJob>,
}

impl Drop for TurnGuard<'_> {
    fn drop(&mut self) {
        self.job.set_waiting(false);
    }
}

/// 진행 상황 한 줄 (차례待ち 안내 등).
fn status_event(message: &str) -> Value {
    event_json(&ChatEvent {
        event_type: "status".to_string(),
        message: message.to_string(),
        step: None,
        text: None,
        response: None,
        error: None,
    })
}

/// 사건을 JSON으로 바꾼다. `null`은 뺀다 (파이썬 `exclude_none=True`와 같다).
pub fn event_json(event: &ChatEvent) -> Value {
    let mut line = serde_json::to_value(event).unwrap_or(Value::Null);
    strip_nulls(&mut line);
    line
}

/// `null` 값을 재귀적으로 지운다.
fn strip_nulls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            let dead: Vec<String> = map
                .iter()
                .filter(|(_, v)| v.is_null())
                .map(|(k, _)| k.clone())
                .collect();
            for key in dead {
                map.remove(&key);
            }
            for v in map.values_mut() {
                strip_nulls(v);
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_nulls(item);
            }
        }
        _ => {}
    }
}

/// AI에게 넘길 대화 기록: 답까지 끝난 질문·답 짝 + 마지막에 지금 답을 만드는 질문.
/// 최근 `HISTORY_LIMIT`개. 사용자·AI 말이 번갈아 와야 한다.
pub async fn history_messages(
    history: &ChatHistory,
    conversation_id: i64,
) -> Result<Vec<ChatMessage>, AppError> {
    let messages = history.list_messages(conversation_id).await?;
    let mut turns: Vec<ChatMessage> = Vec::new();
    let mut i = 0;
    while i < messages.len() {
        let m = &messages[i];
        if m.role != "user" || m.content.trim().is_empty() {
            i += 1;
            continue;
        }
        let answer = messages.get(i + 1).filter(|next| next.role == "assistant");
        match answer {
            Some(done) if done.status == "done" && !done.content.trim().is_empty() => {
                turns.push(ChatMessage {
                    role: "user".to_string(),
                    content: m.content.chars().take(2000).collect(),
                });
                turns.push(ChatMessage {
                    role: "assistant".to_string(),
                    content: done.content.chars().take(2000).collect(),
                });
            }
            Some(pending)
                if i + 2 == messages.len()
                    && pending.status == "pending"
                    && pending
                        .extra
                        .as_ref()
                        .and_then(|e| e.get("photo_card"))
                        .is_none() =>
            {
                // 지금 답을 만드는 질문 (맨 끝). 사진 '분석 중' 카드는 답이 아니라서 뺀다.
                turns.push(ChatMessage {
                    role: "user".to_string(),
                    content: m.content.chars().take(2000).collect(),
                });
            }
            _ => {}
        }
        i += 1;
    }
    let start = turns.len().saturating_sub(HISTORY_LIMIT);
    let mut turns = turns[start..].to_vec();
    // 자르고 나서 AI 답으로 시작하면 뺀다 (사용자 말로 시작해야 번갈아 온다).
    if turns.first().is_some_and(|t| t.role == "assistant") {
        turns.remove(0);
    }
    Ok(turns)
}

/// 질문과 빈 답(pending). 사진은 답 자리에 '분석 중' 카드를 둔다.
#[derive(Debug, Clone)]
pub struct StartedAnswer {
    pub conversation: Conversation,
    pub question: StoredMessage,
    pub answer: StoredMessage,
}

/// 빈 사진 카드. 분석이 끝나면 `finish_photo_card`로 채운다.
fn empty_card(question: &str) -> HashMap<String, Value> {
    HashMap::from([
        ("drugs".to_string(), Value::Array(Vec::new())),
        ("dispense_date".to_string(), Value::Null),
        (
            "question".to_string(),
            Value::String(question.trim().to_string()),
        ),
        ("used".to_string(), Value::Bool(false)),
        ("added".to_string(), Value::Bool(false)),
    ])
}

/// 사진을 받자마자 대화 기록에 먼저 남긴다.
///
/// 사용자 말은 사진 표시(`photo`)와 함께 적은 글자, 답 자리는 '분석 중' 카드다.
/// 사진은 보기용으로 줄인 것(`photo`)만 사용자 말에 붙여 남기고,
/// 원본과 읽은 글자 전체는 저장하지 않는다.
/// 남의 대화방이나 없는 대화방이면 404, 답·분석 중이면 409다.
pub async fn start_photo_card(
    history: &ChatHistory,
    jobs: &ChatJobs,
    user_id: i64,
    conversation_id: Option<i64>,
    question: &str,
    photo: Option<Vec<u8>>,
) -> Result<StartedAnswer, AppError> {
    let conversation = if let Some(id) = conversation_id {
        let Some(found) = history.get_conversation(user_id, id).await? else {
            return Err(AppError::not_found_msg("대화를 찾을 수 없어요."));
        };
        if jobs.running_in(found.id).is_some() {
            return Err(AppError::new("CHAT_BUSY", ANSWER_BUSY_PHOTO, 409));
        }
        if jobs.photo_in(found.id) {
            return Err(AppError::new("CHAT_BUSY", PHOTO_BUSY, 409));
        }
        found
    } else {
        let title = question.trim();
        let title = if title.is_empty() { PHOTO_TITLE } else { title };
        history.create_conversation(user_id, title).await?
    };
    jobs.photo_started(conversation.id);
    let out = start_photo_card_inner(history, &conversation, question, photo).await;
    if out.is_err() {
        jobs.photo_finished(conversation.id);
    }
    out
}

async fn start_photo_card_inner(
    history: &ChatHistory,
    conversation: &Conversation,
    question: &str,
    photo: Option<Vec<u8>>,
) -> Result<StartedAnswer, AppError> {
    let asked = history
        .add_message(
            conversation.id,
            "user",
            question.trim(),
            "done",
            Some(HashMap::from([
                ("photo".to_string(), Value::Bool(true)),
                ("photo_stored".to_string(), Value::Bool(photo.is_some())),
            ])),
        )
        .await?;
    if let Some(data) = photo {
        history.save_photo(asked.id, data, "image/jpeg").await?;
    }
    let mut card = empty_card(question);
    card.insert("analyzing".to_string(), Value::Bool(true));
    let shown = history
        .add_message(
            conversation.id,
            "assistant",
            "",
            "pending",
            Some(HashMap::from([(
                "photo_card".to_string(),
                Value::Object(card.into_iter().collect()),
            )])),
        )
        .await?;
    Ok(StartedAnswer {
        conversation: conversation.clone(),
        question: asked,
        answer: shown,
    })
}

/// 분석 결과로 '분석 중' 카드를 채운다.
pub async fn finish_photo_card(
    history: &ChatHistory,
    jobs: &ChatJobs,
    started: &StartedAnswer,
    card: HashMap<String, Value>,
) -> Result<(), AppError> {
    let out = history
        .finish_message(
            started.answer.id,
            "",
            "done",
            Some(HashMap::from([(
                "photo_card".to_string(),
                Value::Object(card.into_iter().collect()),
            )])),
        )
        .await;
    jobs.photo_finished(started.conversation.id);
    out
}

/// 분석이 실패하면 카드를 실패로 바꾼다 (다른 곳에 갔다 와도 왜 카드가 없는지 보이게).
pub async fn fail_photo_card(
    history: &ChatHistory,
    jobs: &ChatJobs,
    started: &StartedAnswer,
    message: &str,
) -> Result<(), AppError> {
    let mut card = empty_card(&started.question.content);
    card.insert("failed".to_string(), Value::String(message.to_string()));
    let out = history
        .finish_message(
            started.answer.id,
            "",
            "error",
            Some(HashMap::from([(
                "photo_card".to_string(),
                Value::Object(card.into_iter().collect()),
            )])),
        )
        .await;
    jobs.photo_finished(started.conversation.id);
    out
}

/// 카드에서 '이 약들로 질문함'(`used`)·'내 정보에 추가'(`added`)를 남긴다.
/// 남의 카드나 없는 카드는 404다.
pub async fn mark_photo_card(
    history: &ChatHistory,
    user_id: i64,
    message_id: i64,
    used: Option<bool>,
    added: Option<bool>,
) -> Result<HashMap<String, Value>, AppError> {
    let msg = history.get_message(message_id).await?;
    let mut card = match msg
        .as_ref()
        .and_then(|m| m.extra.as_ref()?.get("photo_card")?.as_object().cloned())
    {
        Some(card) => card,
        None => {
            return Err(AppError::not_found_msg("사진 카드를 찾을 수 없어요."));
        }
    };
    let msg = msg.expect("위에서 확인함");
    if history
        .get_conversation(user_id, msg.conversation_id)
        .await?
        .is_none()
    {
        return Err(AppError::not_found_msg("사진 카드를 찾을 수 없어요."));
    }
    if let Some(used) = used {
        card.insert("used".to_string(), Value::Bool(used));
    }
    if let Some(added) = added {
        card.insert("added".to_string(), Value::Bool(added));
    }
    let mut extra = msg.extra.clone().unwrap_or_default();
    extra.insert(
        "photo_card".to_string(),
        Value::Object(card.clone().into_iter().collect()),
    );
    history
        .finish_message(msg.id, &msg.content, &msg.status, Some(extra))
        .await?;
    Ok(card.into_iter().collect())
}

/// 분석 결과 카드에 '질문함'·'추가함'은 거짓으로 둔다 (Python과 같음).
pub fn fresh_card(card: HashMap<String, Value>) -> HashMap<String, Value> {
    let mut card = card;
    card.insert("used".to_string(), Value::Bool(false));
    card.insert("added".to_string(), Value::Bool(false));
    card
}

/// 분석이 이미 끝난 카드를 한 번에 남긴다 (`start_photo_card` + `finish_photo_card`).
pub async fn save_photo_card(
    history: &ChatHistory,
    jobs: &ChatJobs,
    user_id: i64,
    conversation_id: Option<i64>,
    question: &str,
    card: HashMap<String, Value>,
    photo: Option<Vec<u8>>,
) -> Result<StartedAnswer, AppError> {
    let started =
        start_photo_card(history, jobs, user_id, conversation_id, question, photo).await?;
    finish_photo_card(history, jobs, &started, fresh_card(card)).await?;
    Ok(started)
}

/// 질문과 빈 답(pending)을 대화 기록에 넣는다. 대화방이 없으면 첫 질문으로 만든다.
///
/// `model`은 답의 extra에 남긴다 (대화마다 마지막으로 쓴 모델을 화면이 다시 고른다).
/// 남의 대화방이거나 없는 대화방이면 404, 이 대화방에서 아직 답을 만드는 중이면 409다.
pub async fn start_answer(
    history: &ChatHistory,
    jobs: &ChatJobs,
    user_id: i64,
    conversation_id: Option<i64>,
    question: &str,
    model: &str,
) -> Result<StartedAnswer, AppError> {
    let conversation = if let Some(id) = conversation_id {
        let Some(found) = history.get_conversation(user_id, id).await? else {
            return Err(AppError::not_found_msg("대화를 찾을 수 없어요."));
        };
        if jobs.running_in(found.id).is_some() {
            return Err(AppError::new("CHAT_BUSY", ANSWER_BUSY_ASK, 409));
        }
        if jobs.photo_in(found.id) {
            return Err(AppError::new("CHAT_BUSY", PHOTO_BUSY, 409));
        }
        found
    } else {
        history.create_conversation(user_id, question).await?
    };
    let asked = history
        .add_message(conversation.id, "user", question, "done", None)
        .await?;
    let extra = if model.is_empty() {
        None
    } else {
        Some(HashMap::from([(
            "model".to_string(),
            Value::String(model.to_string()),
        )]))
    };
    let answer = history
        .add_message(conversation.id, "assistant", "", "pending", extra)
        .await?;
    Ok(StartedAnswer {
        conversation,
        question: asked,
        answer,
    })
}

/// 답을 만들며 나오는 것 한 조각. 파이썬 제너레이터가 내놓는 사건·예외와 같다.
pub enum RunItem {
    Event(Box<ChatEvent>),
    Fail(AppError),
}

/// 답을 끝까지 만들며 진행 상황을 작업에 쌓고, 끝나면 최종 답을 대화 기록에 채운다.
/// 화면 연결과 상관없이 끝까지 돈다. 오류가 나도 대화 기록의 답을 error로 바꿔
/// pending으로 남지 않게 한다. 오류로 끊기면 그때까지의 단계를 답과 함께 저장한다.
/// 마지막에 작업을 끝낸다.
pub async fn run_answer(job: &Arc<ChatJob>, items: Vec<RunItem>, history: &ChatHistory) {
    // 오류로 끊기면 그때까지의 단계를 답과 함께 저장한다.
    let mut steps: Vec<Value> = Vec::new();
    for item in &items {
        match item {
            RunItem::Event(event) => {
                job.push(event_json(event));
                if let Some(step) = &event.step {
                    if event.event_type == "tool" {
                        let mut kept = serde_json::to_value(step).unwrap_or(Value::Null);
                        kept["failed"] = Value::Bool(true);
                        steps.push(kept);
                    } else if event.event_type == "tool_done" && !steps.is_empty() {
                        let last = steps.len() - 1;
                        steps[last] = serde_json::to_value(step).unwrap_or(Value::Null);
                    }
                }
                if event.event_type == "done"
                    && let Some(response) = &event.response
                {
                    let mut extra = serde_json::to_value(response).unwrap_or(Value::Null);
                    if let Some(map) = extra.as_object_mut() {
                        map.remove("reply");
                        map.remove("disclaimer");
                        if !job.model.is_empty() {
                            map.insert("model".to_string(), Value::String(job.model.clone()));
                        }
                    }
                    let extra = extra
                        .as_object()
                        .map(|map| map.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
                    let _ = history
                        .finish_message(job.message_id, &response.reply, "done", extra)
                        .await;
                }
            }
            RunItem::Fail(err) => {
                tracing::warn!(
                    "채팅 답변 실패 (message_id={}) {}: {}",
                    job.message_id,
                    err.code,
                    err.message
                );
                fail(job, &err.message, err.code, err.status, &steps, history).await;
            }
        }
    }
    job.finish();
}

/// 답 만들기가 끊겼을 때: 진행 상황에 오류 줄을 남기고, 그때까지의 도구 호출도
/// 남긴다. 기록 저장이 실패해도 작업은 끝난다.
async fn fail(
    job: &Arc<ChatJob>,
    message: &str,
    code: &str,
    status: u16,
    steps: &[Value],
    history: &ChatHistory,
) {
    job.push(json!({
        "type": "error",
        "message": message,
        "error": {"code": code, "message": message, "status": status},
    }));
    let mut extra: HashMap<String, Value> = HashMap::new();
    if !steps.is_empty() {
        extra.insert("steps".to_string(), Value::Array(steps.to_vec()));
    }
    if !job.model.is_empty() {
        extra.insert("model".to_string(), Value::String(job.model.clone()));
    }
    let extra = if extra.is_empty() { None } else { Some(extra) };
    // 대화 기록에는 고정 안내를 남긴다 (진행 줄의 자세한 말과 다르다).
    let _ = history
        .finish_message(job.message_id, FAILED_REPLY, "error", extra)
        .await;
}

/// 작업을 등록하고 백그라운드 스레드로 돌린다. 요청·연결이 끝나도 스레드는 끝까지 돈다.
pub fn start_in_background<F>(jobs: &ChatJobs, job: Arc<ChatJob>, work: F)
where
    F: FnOnce() + Send + 'static,
{
    jobs.add(job.clone());
    std::thread::Builder::new()
        .name(format!("chat-answer-{}", job.message_id))
        .spawn(work)
        .expect("작업 스레드");
}

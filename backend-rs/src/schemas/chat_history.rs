//! F07 AI 채팅 대화 기록 모델 (대화방·말). Python `schemas/chat_history.py`의 Rust 대응이다.
//!
//! 다른 기기에서 로그인해도 같은 대화를 본다.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::common::{AnyMap, check_len, default_disclaimer, naive_datetime};

/// 대화 역할 (`user`·`assistant`).
pub const CHAT_ROLES: [&str; 2] = ["user", "assistant"];
/// 말 상태. `pending`은 서버가 답을 만드는 중, `done`은 끝남,
/// `error`는 실패하거나 서버가 다시 켜져 중단됨이다.
pub const CHAT_STATUSES: [&str; 3] = ["pending", "done", "error"];

/// 대화방 제목 최대 길이 (`chat_conversations.title`).
pub const TITLE_MAX: usize = 100;

/// 대화방 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    #[serde(with = "naive_datetime")]
    pub created_at: DateTime<Utc>,
    #[serde(with = "naive_datetime")]
    pub updated_at: DateTime<Utc>,
    /// 서버가 지금 이 대화방의 답을 만드는 중 (목록에 '답변 중' 표시).
    #[serde(default)]
    pub answering: bool,
    /// 다른 대화방의 답이 끝나기를 기다리는 중 (목록에 '답변 대기 중' 표시).
    #[serde(default)]
    pub waiting: bool,
}

impl Conversation {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 대화방에 쌓인 말 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredMessage {
    pub id: i64,
    pub conversation_id: i64,
    pub role: String,
    pub content: String,
    pub status: String,
    /// 화면에 다시 그릴 것: 근거 카드·단계·이름 제안·응급 여부
    /// (`ChatResponse`에서 `reply`를 뺀 나머지).
    #[serde(default)]
    pub extra: Option<AnyMap>,
    #[serde(with = "naive_datetime")]
    pub created_at: DateTime<Utc>,
}

impl StoredMessage {
    /// 역할·상태 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !CHAT_ROLES.contains(&self.role.as_str()) {
            return Err("role은 user·assistant 중 하나여야 합니다.".to_string());
        }
        if !CHAT_STATUSES.contains(&self.status.as_str()) {
            return Err("status는 pending·done·error 중 하나여야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 대화방 목록 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationList {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub items: Vec<Conversation>,
}

impl ConversationList {
    /// 들어 있는 대화방들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// 대화방 상세 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationDetail {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub conversation: Conversation,
    pub messages: Vec<StoredMessage>,
}

impl ConversationDetail {
    /// 들어 있는 말들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        self.conversation.validate()?;
        for message in &self.messages {
            message.validate()?;
        }
        Ok(())
    }
}

/// 대화방 삭제 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationDeleted {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub id: i64,
}

impl ConversationDeleted {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 대화 제목 바꾸기 (사용자가 직접 짓는 제목). 앞뒤 공백·줄바꿈은 정리하고, 비면 안 된다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationRename {
    pub title: String,
}

impl ConversationRename {
    /// 앞뒤 공백·줄바꿈을 정리한 뒤 비었는지·100자를 넘는지 검사한다.
    /// Python `TITLE_MAX * 2` 입력 상한(200자)도 함께 본다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("title", &self.title, None, Some(TITLE_MAX * 2))?;
        let title = self.title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() {
            return Err("제목을 입력해 주세요.".to_string());
        }
        if title.chars().count() > TITLE_MAX {
            return Err(format!("제목은 {TITLE_MAX}자까지 쓸 수 있어요."));
        }
        Ok(())
    }
}

/// 대화 제목 변경 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationRenamed {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub conversation: Conversation,
}

impl ConversationRenamed {
    /// 들어 있는 대화방을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        self.conversation.validate()
    }
}

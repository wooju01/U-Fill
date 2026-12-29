//! F07 AI 채팅 대화 기록 저장소.
//! Python `repositories/chat_history.py`의 Rust 대응이다.
//!
//! 답은 만드는 동안 pending으로 먼저 넣고, 끝나면 `finish_message`로 내용·근거를 채운다.
//! 서버가 다시 켜지면 만들던 답은 이어 갈 수 없으므로 `fail_pending`으로 error로 바꾼다.
//! 대화방은 사용자 것만 보이게, 모든 조회·삭제에 `user_id`를 함께 받는다.
//! 채팅에 올린 사진은 사진을 보낸 사용자 말 하나에 한 장, 대화방을 지우면 함께 지워진다.
//!
//! `ChatHistoryRepository`(Protocol 그대로) + `InMemoryChatHistoryRepository` +
//! `SqlChatHistoryRepository`를 둔다. Sql은 async라 트레이트 대신 같은 이름의
//! 고유 메서드를 두며, 못 찾음은 `Ok(None)`으로 돌린다.
//! 오류 변환은 `crate::db::RepoError: From<sqlx::Error>`를 가정한다.

use std::collections::HashMap;
use std::sync::Mutex;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::db::RepoError;
use crate::schemas::chat_history::{Conversation, StoredMessage, TITLE_MAX};

/// 대화 목록 최대 개수.
pub const LIST_LIMIT: i64 = 100;
/// 서버가 다시 켜져 끊긴 답에 넣는 안내.
pub const INTERRUPTED_REPLY: &str =
    "답변을 만드는 중에 서버가 다시 시작돼 중단됐어요. 다시 물어봐 주세요.";

fn now() -> DateTime<Utc> {
    Utc::now()
}

/// 첫 질문으로 대화방 제목을 만든다 (줄바꿈·연속 공백 정리, 길면 자름).
pub fn make_title(question: &str) -> String {
    let title = question.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.chars().count() <= TITLE_MAX {
        title
    } else {
        let mut cut: String = title.chars().take(TITLE_MAX - 1).collect();
        cut.push('…');
        cut
    }
}

/// 채팅 대화 기록 인터페이스. Python `ChatHistoryRepository` 그대로다.
pub trait ChatHistoryRepository {
    fn create_conversation(&self, user_id: i64, title: &str) -> Conversation;
    fn list_conversations(&self, user_id: i64, limit: i64) -> Vec<Conversation>;
    fn get_conversation(&self, user_id: i64, conversation_id: i64) -> Option<Conversation>;
    fn delete_conversation(&self, user_id: i64, conversation_id: i64) -> bool;
    fn delete_all_user(&self, user_id: i64) -> i64;
    fn rename_conversation(
        &self,
        user_id: i64,
        conversation_id: i64,
        title: &str,
    ) -> Option<Conversation>;
    fn add_message(
        &self,
        conversation_id: i64,
        role: &str,
        content: &str,
        status: &str,
        extra: Option<HashMap<String, Value>>,
    ) -> StoredMessage;
    fn list_messages(&self, conversation_id: i64) -> Vec<StoredMessage>;
    fn get_message(&self, message_id: i64) -> Option<StoredMessage>;
    fn finish_message(
        &self,
        message_id: i64,
        content: &str,
        status: &str,
        extra: Option<HashMap<String, Value>>,
    );
    fn fail_pending(&self) -> i64;
    fn save_photo(&self, message_id: i64, data: Vec<u8>, mime: &str);
    fn get_photo(&self, user_id: i64, message_id: i64) -> Option<(Vec<u8>, String)>;
    fn delete_user_photos(&self, user_id: i64) -> i64;
}

/// mock 저장소. 서버를 다시 시작하면 초기화된다.
/// 답을 만드는 백그라운드 작업과 요청이 함께 쓰므로 잠금을 건다.
#[derive(Debug, Default)]
pub struct InMemoryChatHistoryRepository {
    inner: Mutex<InMemoryChatHistory>,
}

#[derive(Debug, Default)]
struct InMemoryChatHistory {
    next_conversation_id: i64,
    next_message_id: i64,
    conversations: HashMap<i64, Conversation>,
    messages: HashMap<i64, StoredMessage>,
    // 사용자 말 번호 → (사진, 형식). 말이 지워지면 함께 버린다.
    photos: HashMap<i64, (Vec<u8>, String)>,
}

impl InMemoryChatHistoryRepository {
    /// 빈 저장소를 만든다.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(InMemoryChatHistory::default()),
        }
    }
}

impl ChatHistoryRepository for InMemoryChatHistoryRepository {
    fn create_conversation(&self, user_id: i64, title: &str) -> Conversation {
        let mut inner = self.inner.lock().expect("잠금 오류");
        inner.next_conversation_id += 1;
        let at = now();
        let conv = Conversation {
            id: inner.next_conversation_id,
            user_id,
            title: make_title(title),
            created_at: at,
            updated_at: at,
            answering: false,
            waiting: false,
        };
        inner.conversations.insert(conv.id, conv.clone());
        conv
    }

    fn list_conversations(&self, user_id: i64, limit: i64) -> Vec<Conversation> {
        let inner = self.inner.lock().expect("잠금 오류");
        let mut mine: Vec<Conversation> = inner
            .conversations
            .values()
            .filter(|c| c.user_id == user_id)
            .cloned()
            .collect();
        mine.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        mine.truncate(limit.max(0) as usize);
        mine
    }

    fn get_conversation(&self, user_id: i64, conversation_id: i64) -> Option<Conversation> {
        let inner = self.inner.lock().expect("잠금 오류");
        inner
            .conversations
            .get(&conversation_id)
            .filter(|c| c.user_id == user_id)
            .cloned()
    }

    fn delete_conversation(&self, user_id: i64, conversation_id: i64) -> bool {
        let mut inner = self.inner.lock().expect("잠금 오류");
        let owned = inner
            .conversations
            .get(&conversation_id)
            .is_some_and(|c| c.user_id == user_id);
        if !owned {
            return false;
        }
        inner.conversations.remove(&conversation_id);
        let gone: Vec<i64> = inner
            .messages
            .values()
            .filter(|m| m.conversation_id == conversation_id)
            .map(|m| m.id)
            .collect();
        for mid in gone {
            inner.messages.remove(&mid);
            inner.photos.remove(&mid);
        }
        true
    }

    fn delete_all_user(&self, user_id: i64) -> i64 {
        let mut inner = self.inner.lock().expect("잠금 오류");
        let gone: Vec<i64> = inner
            .conversations
            .values()
            .filter(|c| c.user_id == user_id)
            .map(|c| c.id)
            .collect();
        for cid in &gone {
            inner.conversations.remove(cid);
        }
        let mids: Vec<i64> = inner
            .messages
            .values()
            .filter(|m| gone.contains(&m.conversation_id))
            .map(|m| m.id)
            .collect();
        for mid in mids {
            inner.messages.remove(&mid);
            inner.photos.remove(&mid);
        }
        gone.len() as i64
    }

    fn rename_conversation(
        &self,
        user_id: i64,
        conversation_id: i64,
        title: &str,
    ) -> Option<Conversation> {
        // 이름만 바꾼 것은 새 대화가 아니라서 목록 순서(`updated_at`)는 그대로 둔다.
        let mut inner = self.inner.lock().expect("잠금 오류");
        let owned = inner
            .conversations
            .get(&conversation_id)
            .is_some_and(|c| c.user_id == user_id);
        if !owned {
            return None;
        }
        let conv = inner
            .conversations
            .get(&conversation_id)
            .expect("방금 확인한 대화방");
        let renamed = Conversation {
            title: title.to_string(),
            ..conv.clone()
        };
        inner.conversations.insert(conversation_id, renamed.clone());
        Some(renamed)
    }

    fn add_message(
        &self,
        conversation_id: i64,
        role: &str,
        content: &str,
        status: &str,
        extra: Option<HashMap<String, Value>>,
    ) -> StoredMessage {
        let mut inner = self.inner.lock().expect("잠금 오류");
        inner.next_message_id += 1;
        let msg = StoredMessage {
            id: inner.next_message_id,
            conversation_id,
            role: role.to_string(),
            content: content.to_string(),
            status: status.to_string(),
            extra,
            created_at: now(),
        };
        inner.messages.insert(msg.id, msg.clone());
        if let Some(conv) = inner.conversations.get(&conversation_id) {
            let touched = Conversation {
                updated_at: now(),
                ..conv.clone()
            };
            inner.conversations.insert(conversation_id, touched);
        }
        msg
    }

    fn list_messages(&self, conversation_id: i64) -> Vec<StoredMessage> {
        let inner = self.inner.lock().expect("잠금 오류");
        let mut rows: Vec<StoredMessage> = inner
            .messages
            .values()
            .filter(|m| m.conversation_id == conversation_id)
            .cloned()
            .collect();
        rows.sort_by_key(|m| m.id);
        rows
    }

    fn get_message(&self, message_id: i64) -> Option<StoredMessage> {
        let inner = self.inner.lock().expect("잠금 오류");
        inner.messages.get(&message_id).cloned()
    }

    fn finish_message(
        &self,
        message_id: i64,
        content: &str,
        status: &str,
        extra: Option<HashMap<String, Value>>,
    ) {
        let mut inner = self.inner.lock().expect("잠금 오류");
        // 그 사이 대화방을 지웠으면 아무것도 하지 않는다.
        if let Some(msg) = inner.messages.get(&message_id) {
            let done = StoredMessage {
                content: content.to_string(),
                status: status.to_string(),
                extra,
                ..msg.clone()
            };
            inner.messages.insert(message_id, done);
        }
    }

    fn fail_pending(&self) -> i64 {
        let mut inner = self.inner.lock().expect("잠금 오류");
        let pending: Vec<i64> = inner
            .messages
            .values()
            .filter(|m| m.status == "pending")
            .map(|m| m.id)
            .collect();
        for mid in &pending {
            if let Some(msg) = inner.messages.get(mid) {
                let failed = StoredMessage {
                    content: INTERRUPTED_REPLY.to_string(),
                    status: "error".to_string(),
                    ..msg.clone()
                };
                inner.messages.insert(*mid, failed);
            }
        }
        pending.len() as i64
    }

    fn save_photo(&self, message_id: i64, data: Vec<u8>, mime: &str) {
        let mut inner = self.inner.lock().expect("잠금 오류");
        if inner.messages.contains_key(&message_id) {
            inner.photos.insert(message_id, (data, mime.to_string()));
        }
    }

    fn get_photo(&self, user_id: i64, message_id: i64) -> Option<(Vec<u8>, String)> {
        let inner = self.inner.lock().expect("잠금 오류");
        let msg = inner.messages.get(&message_id)?;
        let owned = inner
            .conversations
            .get(&msg.conversation_id)
            .is_some_and(|c| c.user_id == user_id);
        if !owned {
            return None;
        }
        inner.photos.get(&message_id).cloned()
    }

    fn delete_user_photos(&self, user_id: i64) -> i64 {
        let mut inner = self.inner.lock().expect("잠금 오류");
        let mine: Vec<i64> = inner
            .conversations
            .values()
            .filter(|c| c.user_id == user_id)
            .map(|c| c.id)
            .collect();
        let gone: Vec<i64> = inner
            .photos
            .keys()
            .filter(|mid| {
                inner
                    .messages
                    .get(*mid)
                    .is_some_and(|m| mine.contains(&m.conversation_id))
            })
            .copied()
            .collect();
        let count = gone.len() as i64;
        for mid in gone {
            inner.photos.remove(&mid);
        }
        count
    }
}

/// `chat_conversations` · `chat_messages` 테이블 저장소. 쓰기마다 커밋한다
/// (백그라운드 작업이 따로 연결을 연다). `query!`만 쓴다.
pub struct SqlChatHistoryRepository {
    pool: sqlx::PgPool,
}

impl SqlChatHistoryRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    fn conversation(
        id: i64,
        user_id: i64,
        title: String,
        created_at: DateTime<Utc>,
        updated_at: DateTime<Utc>,
    ) -> Conversation {
        Conversation {
            id,
            user_id,
            title,
            created_at,
            updated_at,
            answering: false,
            waiting: false,
        }
    }

    fn message(
        id: i64,
        conversation_id: i64,
        role: String,
        content: Option<String>,
        status: String,
        extra: Option<Value>,
        created_at: DateTime<Utc>,
    ) -> StoredMessage {
        StoredMessage {
            id,
            conversation_id,
            role,
            content: content.unwrap_or_default(),
            status,
            extra: extra.and_then(|v| match v {
                Value::Object(map) => Some(map.into_iter().collect()),
                _ => None,
            }),
            created_at,
        }
    }

    fn extra_value(extra: Option<HashMap<String, Value>>) -> Option<Value> {
        extra.map(|map| Value::Object(map.into_iter().collect()))
    }

    /// 대화방을 만든다.
    pub async fn create_conversation(
        &self,
        user_id: i64,
        title: &str,
    ) -> Result<Conversation, RepoError> {
        let title = make_title(title);
        let row = sqlx::query!(
            r#"INSERT INTO chat_conversations (user_id, title) VALUES ($1, $2)
                RETURNING id AS "id: i32",
                    created_at AS "created_at: chrono::DateTime<chrono::Utc>",
                    updated_at AS "updated_at: chrono::DateTime<chrono::Utc>""#,
            user_id as i32,
            title
        )
        .fetch_one(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(Self::conversation(
            row.id as i64,
            user_id,
            title,
            row.created_at,
            row.updated_at,
        ))
    }

    /// 대화방을 최근 순으로 찾는다.
    pub async fn list_conversations(
        &self,
        user_id: i64,
        limit: i64,
    ) -> Result<Vec<Conversation>, RepoError> {
        let rows = sqlx::query!(
            r#"SELECT id AS "id: i32", user_id AS "user_id: i32", title AS "title: String",
                created_at AS "created_at: chrono::DateTime<chrono::Utc>",
                updated_at AS "updated_at: chrono::DateTime<chrono::Utc>"
                FROM chat_conversations WHERE user_id = $1
                ORDER BY updated_at DESC, id DESC LIMIT $2"#,
            user_id as i32,
            limit.max(0)
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                Self::conversation(
                    r.id as i64,
                    r.user_id as i64,
                    r.title,
                    r.created_at,
                    r.updated_at,
                )
            })
            .collect())
    }

    /// 대화방 하나를 찾는다. 없거나 남의 방이면 `Ok(None)`이다.
    pub async fn get_conversation(
        &self,
        user_id: i64,
        conversation_id: i64,
    ) -> Result<Option<Conversation>, RepoError> {
        let row = sqlx::query!(
            r#"SELECT id AS "id: i32", user_id AS "user_id: i32", title AS "title: String",
                created_at AS "created_at: chrono::DateTime<chrono::Utc>",
                updated_at AS "updated_at: chrono::DateTime<chrono::Utc>"
                FROM chat_conversations WHERE id = $1 AND user_id = $2"#,
            conversation_id as i32,
            user_id as i32
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(row.map(|r| {
            Self::conversation(
                r.id as i64,
                r.user_id as i64,
                r.title,
                r.created_at,
                r.updated_at,
            )
        }))
    }

    /// 대화방을 지운다. 말은 FK ON DELETE CASCADE로 함께 지워진다.
    pub async fn delete_conversation(
        &self,
        user_id: i64,
        conversation_id: i64,
    ) -> Result<bool, RepoError> {
        let done = sqlx::query!(
            r#"DELETE FROM chat_conversations WHERE id = $1 AND user_id = $2"#,
            conversation_id as i32,
            user_id as i32
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(done.rows_affected() > 0)
    }

    /// 사용자의 대화방을 모두 지우고 지운 개수를 돌린다.
    pub async fn delete_all_user(&self, user_id: i64) -> Result<i64, RepoError> {
        let done = sqlx::query!(
            r#"DELETE FROM chat_conversations WHERE user_id = $1"#,
            user_id as i32
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(done.rows_affected() as i64)
    }

    /// 대화방 제목을 바꾼다. 목록 순서(`updated_at`)는 그대로 둔다.
    pub async fn rename_conversation(
        &self,
        user_id: i64,
        conversation_id: i64,
        title: &str,
    ) -> Result<Option<Conversation>, RepoError> {
        let row = sqlx::query!(
            r#"UPDATE chat_conversations SET title = $3 WHERE id = $1 AND user_id = $2
                RETURNING id AS "id: i32", user_id AS "user_id: i32", title AS "title: String",
                    created_at AS "created_at: chrono::DateTime<chrono::Utc>",
                    updated_at AS "updated_at: chrono::DateTime<chrono::Utc>""#,
            conversation_id as i32,
            user_id as i32,
            title
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(row.map(|r| {
            Self::conversation(
                r.id as i64,
                r.user_id as i64,
                r.title,
                r.created_at,
                r.updated_at,
            )
        }))
    }

    /// 말을 넣고 대화방 시각을 지금으로 갱신한다.
    pub async fn add_message(
        &self,
        conversation_id: i64,
        role: &str,
        content: &str,
        status: &str,
        extra: Option<HashMap<String, Value>>,
    ) -> Result<StoredMessage, RepoError> {
        // TX: 말 삽입과 대화방 시각 갱신을 한 트랜잭션.
        let extra = Self::extra_value(extra);
        let row = sqlx::query!(
            r#"INSERT INTO chat_messages (conversation_id, role, content, status, extra)
                VALUES ($1, $2, $3, $4, $5)
                RETURNING id AS "id: i32",
                    created_at AS "created_at: chrono::DateTime<chrono::Utc>""#,
            conversation_id as i32,
            role,
            content,
            status,
            extra
        )
        .fetch_one(&self.pool)
        .await
        .map_err(RepoError::from)?;
        sqlx::query!(
            r#"UPDATE chat_conversations SET updated_at = now() WHERE id = $1"#,
            conversation_id as i32
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(Self::message(
            row.id as i64,
            conversation_id,
            role.to_string(),
            Some(content.to_string()),
            status.to_string(),
            extra,
            row.created_at,
        ))
    }

    /// 대화방의 말을 오래된 순으로 찾는다.
    pub async fn list_messages(
        &self,
        conversation_id: i64,
    ) -> Result<Vec<StoredMessage>, RepoError> {
        let rows = sqlx::query!(
            r#"SELECT id AS "id: i32", conversation_id AS "conversation_id: i32",
                role AS "role: String", content AS "content: String",
                status AS "status: String", extra AS "extra: Value",
                created_at AS "created_at: chrono::DateTime<chrono::Utc>"
                FROM chat_messages WHERE conversation_id = $1 ORDER BY id"#,
            conversation_id as i32
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                Self::message(
                    r.id as i64,
                    r.conversation_id as i64,
                    r.role,
                    Some(r.content),
                    r.status,
                    r.extra,
                    r.created_at,
                )
            })
            .collect())
    }

    /// 말 하나를 찾는다. 없으면 `Ok(None)`이다.
    pub async fn get_message(&self, message_id: i64) -> Result<Option<StoredMessage>, RepoError> {
        let row = sqlx::query!(
            r#"SELECT id AS "id: i32", conversation_id AS "conversation_id: i32",
                role AS "role: String", content AS "content: String",
                status AS "status: String", extra AS "extra: Value",
                created_at AS "created_at: chrono::DateTime<chrono::Utc>"
                FROM chat_messages WHERE id = $1"#,
            message_id as i32
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(row.map(|r| {
            Self::message(
                r.id as i64,
                r.conversation_id as i64,
                r.role,
                Some(r.content),
                r.status,
                r.extra,
                r.created_at,
            )
        }))
    }

    /// 답 말의 내용·근거를 채운다. 그 사이 대화방을 지웠으면 바뀌는 행이 없다.
    pub async fn finish_message(
        &self,
        message_id: i64,
        content: &str,
        status: &str,
        extra: Option<HashMap<String, Value>>,
    ) -> Result<(), RepoError> {
        let extra = Self::extra_value(extra);
        sqlx::query!(
            r#"UPDATE chat_messages SET content = $2, status = $3, extra = $4 WHERE id = $1"#,
            message_id as i32,
            content,
            status,
            extra
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(())
    }

    /// 만들던 답을 모두 error로 바꾸고 바꾼 개수를 돌린다.
    pub async fn fail_pending(&self) -> Result<i64, RepoError> {
        let done = sqlx::query!(
            r#"UPDATE chat_messages SET content = $1, status = 'error' WHERE status = 'pending'"#,
            INTERRUPTED_REPLY
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(done.rows_affected() as i64)
    }

    /// 말에 사진을 붙인다.
    pub async fn save_photo(
        &self,
        message_id: i64,
        data: Vec<u8>,
        mime: &str,
    ) -> Result<(), RepoError> {
        sqlx::query!(
            r#"INSERT INTO chat_photos (message_id, data, mime) VALUES ($1, $2, $3)"#,
            message_id as i32,
            data.as_slice(),
            mime
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(())
    }

    /// 사진을 찾는다. 남의 사진이면 `Ok(None)`이다.
    pub async fn get_photo(
        &self,
        user_id: i64,
        message_id: i64,
    ) -> Result<Option<(Vec<u8>, String)>, RepoError> {
        let row = sqlx::query!(
            r#"SELECT chat_photos.data AS "data: Vec<u8>", chat_photos.mime AS "mime: String"
                FROM chat_photos
                JOIN chat_messages ON chat_messages.id = chat_photos.message_id
                JOIN chat_conversations ON chat_conversations.id = chat_messages.conversation_id
                WHERE chat_photos.message_id = $1 AND chat_conversations.user_id = $2"#,
            message_id as i32,
            user_id as i32
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(row.map(|r| (r.data, r.mime)))
    }

    /// 동의 철회: 대화는 남기고 사진만 지운다.
    /// (대화방·회원 삭제는 FK CASCADE로 사진도 함께 지워진다.)
    pub async fn delete_user_photos(&self, user_id: i64) -> Result<i64, RepoError> {
        let done = sqlx::query!(
            r#"DELETE FROM chat_photos WHERE message_id IN (
                    SELECT chat_messages.id FROM chat_messages
                    JOIN chat_conversations
                        ON chat_conversations.id = chat_messages.conversation_id
                    WHERE chat_conversations.user_id = $1)"#,
            user_id as i32
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(done.rows_affected() as i64)
    }
}

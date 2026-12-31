//! 저장소 합치기. mock(메모리)과 SQL을 같은 모양으로 쓴다.
//!
//! 서비스는 이것만 받아 DB 종류를 모른다 (`USE_MOCK_DB` 분기는 여기서 한 번만).
//! SQL 실패는 500으로 바꾼다 (Python의 예상 못한 오류와 같다).
//! InMemory 쪽은 `&mut` 메서드라 `Mutex`를 안에서 잠근다.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use serde_json::Value;

use crate::{
    db::RepoError,
    errors::AppError,
    repositories::{
        analysis_photos::{
            AnalysisPhotosRepository, InMemoryAnalysisPhotosRepository, SqlAnalysisPhotosRepository,
        },
        care_visits::{
            CareVisitsRepository, InMemoryCareVisitsRepository, SqlCareVisitsRepository,
        },
        chat_history::{
            ChatHistoryRepository, InMemoryChatHistoryRepository, SqlChatHistoryRepository,
        },
        consents::{
            ConsentFormsRepository, ConsentsRepository, InMemoryConsentFormsRepository,
            InMemoryConsentsRepository, SqlConsentFormsRepository, SqlConsentsRepository,
        },
        date_memos::{DateMemosRepository, InMemoryDateMemosRepository, SqlDateMemosRepository},
        medications::{
            InMemoryMedicationsRepository, MedicationsRepository, SqlMedicationsRepository,
        },
        sessions::{InMemorySessionsRepository, SessionsRepository, SqlSessionsRepository},
        users::{InMemoryUsersRepository, SqlUsersRepository, UsersRepository},
    },
    schemas::{
        auth::User as AuthUser,
        care_visits::CareVisit,
        chat_history::{Conversation, StoredMessage},
        consents::{ConsentForm, PrivacyConsent},
        date_memos::DateMemo,
        medications::Medication,
    },
};

fn internal(_: RepoError) -> AppError {
    AppError::internal()
}

/// 사용자 저장소.
pub enum Users {
    Mock(Arc<Mutex<InMemoryUsersRepository>>),
    Sql(SqlUsersRepository),
}

impl Users {
    pub async fn next_id(&self) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").next_id()),
            Self::Sql(repo) => repo.next_id().await.map_err(internal),
        }
    }

    pub async fn get_by_id(&self, user_id: i64) -> Result<Option<AuthUser>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").get_by_id(user_id)),
            Self::Sql(repo) => repo.get_by_id(user_id).await.map_err(internal),
        }
    }

    pub async fn get_by_login_id(&self, login_id: &str) -> Result<Option<AuthUser>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").get_by_login_id(login_id)),
            Self::Sql(repo) => repo.get_by_login_id(login_id).await.map_err(internal),
        }
    }

    pub async fn add(&self, user: AuthUser) -> Result<AuthUser, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").add(user)),
            Self::Sql(repo) => repo.add(user).await.map_err(internal),
        }
    }

    pub async fn delete(&self, user_id: i64) -> Result<bool, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete(user_id)),
            Self::Sql(repo) => repo.delete(user_id).await.map_err(internal),
        }
    }

    pub async fn set_status(&self, user_id: i64, status: &str) -> Result<bool, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").set_status(user_id, status)),
            Self::Sql(repo) => repo.set_status(user_id, status).await.map_err(internal),
        }
    }

    pub async fn list_by_status(&self, status: &str) -> Result<Vec<AuthUser>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").list_by_status(status)),
            Self::Sql(repo) => repo.list_by_status(status).await.map_err(internal),
        }
    }

    pub async fn set_admin(&self, user_id: i64, is_admin: bool) -> Result<bool, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").set_admin(user_id, is_admin)),
            Self::Sql(repo) => repo.set_admin(user_id, is_admin).await.map_err(internal),
        }
    }
}

/// 세션(폐기) 저장소.
pub enum Sessions {
    Mock(Arc<Mutex<InMemorySessionsRepository>>),
    Sql(SqlSessionsRepository),
}

impl Sessions {
    pub async fn revoke(&self, sid: &str) -> Result<(), AppError> {
        match self {
            Self::Mock(repo) => {
                repo.lock().expect("잠금 오류").revoke(sid);
                Ok(())
            }
            Self::Sql(repo) => repo.revoke(sid).await.map_err(internal),
        }
    }

    pub async fn is_revoked(&self, sid: &str) -> Result<bool, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").is_revoked(sid)),
            Self::Sql(repo) => repo.is_revoked(sid).await.map_err(internal),
        }
    }
}

/// 동의 기록 저장소.
pub enum Consents {
    Mock(Arc<Mutex<InMemoryConsentsRepository>>),
    Sql(SqlConsentsRepository),
}

impl Consents {
    pub async fn get(
        &self,
        user_id: &str,
        key: &str,
        version: &str,
    ) -> Result<Option<PrivacyConsent>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").get(user_id, key, version)),
            Self::Sql(repo) => repo.get(user_id, key, version).await.map_err(internal),
        }
    }

    pub async fn add(&self, consent: PrivacyConsent) -> Result<PrivacyConsent, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").add(consent)),
            Self::Sql(repo) => repo.add(consent).await.map_err(internal),
        }
    }

    pub async fn delete(&self, user_id: &str, key: &str) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete(user_id, key)),
            Self::Sql(repo) => repo.delete(user_id, key).await.map_err(internal),
        }
    }

    pub async fn delete_user(&self, user_id: &str) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete_user(user_id)),
            Self::Sql(repo) => repo.delete_user(user_id).await.map_err(internal),
        }
    }

    pub async fn next_id(&self) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").next_id()),
            Self::Sql(repo) => repo.next_id().await.map_err(internal),
        }
    }
}

/// 동의서 원문 저장소.
pub enum ConsentForms {
    Mock(Arc<Mutex<InMemoryConsentFormsRepository>>),
    Sql(SqlConsentFormsRepository),
}

impl ConsentForms {
    pub async fn get(&self, key: &str) -> Result<Option<ConsentForm>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").get(key)),
            Self::Sql(repo) => repo.get(key).await.map_err(internal),
        }
    }
}

/// 복약 저장소.
pub enum Medications {
    Mock(Arc<Mutex<InMemoryMedicationsRepository>>),
    Sql(SqlMedicationsRepository),
}

impl Medications {
    pub async fn list(&self, user_id: &str) -> Result<Vec<Medication>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").list(user_id)),
            Self::Sql(repo) => repo.list(user_id).await.map_err(internal),
        }
    }

    pub async fn add(&self, med: Medication) -> Result<Medication, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").add(med)),
            Self::Sql(repo) => repo.add(med).await.map_err(internal),
        }
    }

    pub async fn get(&self, user_id: &str, med_id: i64) -> Result<Option<Medication>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").get(user_id, med_id)),
            Self::Sql(repo) => repo.get(user_id, med_id).await.map_err(internal),
        }
    }

    pub async fn update(&self, med: Medication) -> Result<Medication, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").update(med)),
            Self::Sql(repo) => repo.update(med).await.map_err(internal),
        }
    }

    pub async fn delete(&self, user_id: &str, med_id: i64) -> Result<bool, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete(user_id, med_id)),
            Self::Sql(repo) => repo.delete(user_id, med_id).await.map_err(internal),
        }
    }

    pub async fn delete_by_date(&self, user_id: &str, day: &str) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete_by_date(user_id, day)),
            Self::Sql(repo) => repo.delete_by_date(user_id, day).await.map_err(internal),
        }
    }

    pub async fn delete_all(&self, user_id: &str) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete_all(user_id)),
            Self::Sql(repo) => repo.delete_all(user_id).await.map_err(internal),
        }
    }

    pub async fn next_id(&self) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").next_id()),
            Self::Sql(repo) => repo.next_id().await.map_err(internal),
        }
    }
}

/// 진료 저장소.
pub enum CareVisits {
    Mock(Arc<Mutex<InMemoryCareVisitsRepository>>),
    Sql(SqlCareVisitsRepository),
}

impl CareVisits {
    pub async fn list(&self, user_id: &str) -> Result<Vec<CareVisit>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").list(user_id)),
            Self::Sql(repo) => repo.list(user_id).await.map_err(internal),
        }
    }

    pub async fn add(&self, visit: CareVisit) -> Result<CareVisit, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").add(visit)),
            Self::Sql(repo) => repo.add(visit).await.map_err(internal),
        }
    }

    pub async fn get(&self, user_id: &str, visit_id: i64) -> Result<Option<CareVisit>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").get(user_id, visit_id)),
            Self::Sql(repo) => repo.get(user_id, visit_id).await.map_err(internal),
        }
    }

    pub async fn update(&self, visit: CareVisit) -> Result<CareVisit, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").update(visit)),
            Self::Sql(repo) => repo.update(visit).await.map_err(internal),
        }
    }

    pub async fn delete(&self, user_id: &str, visit_id: i64) -> Result<bool, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete(user_id, visit_id)),
            Self::Sql(repo) => repo.delete(user_id, visit_id).await.map_err(internal),
        }
    }

    pub async fn delete_all(&self, user_id: &str) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete_all(user_id)),
            Self::Sql(repo) => repo.delete_all(user_id).await.map_err(internal),
        }
    }

    pub async fn next_id(&self) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").next_id()),
            Self::Sql(repo) => repo.next_id().await.map_err(internal),
        }
    }
}

/// 날짜 메모 저장소.
pub enum DateMemos {
    Mock(Arc<Mutex<InMemoryDateMemosRepository>>),
    Sql(SqlDateMemosRepository),
}

impl DateMemos {
    pub async fn list(&self, user_id: &str) -> Result<Vec<DateMemo>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").list(user_id)),
            Self::Sql(repo) => repo.list(user_id).await.map_err(internal),
        }
    }

    pub async fn get(&self, user_id: &str, memo_date: &str) -> Result<Option<DateMemo>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").get(user_id, memo_date)),
            Self::Sql(repo) => repo.get(user_id, memo_date).await.map_err(internal),
        }
    }

    pub async fn upsert(&self, memo: DateMemo) -> Result<DateMemo, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").upsert(memo)),
            Self::Sql(repo) => repo.upsert(memo).await.map_err(internal),
        }
    }

    pub async fn delete(&self, user_id: &str, memo_date: &str) -> Result<bool, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete(user_id, memo_date)),
            Self::Sql(repo) => repo.delete(user_id, memo_date).await.map_err(internal),
        }
    }

    pub async fn delete_all(&self, user_id: &str) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete_all(user_id)),
            Self::Sql(repo) => repo.delete_all(user_id).await.map_err(internal),
        }
    }
}

/// 채팅 기록 저장소.
pub enum ChatHistory {
    Mock(Arc<Mutex<InMemoryChatHistoryRepository>>),
    Sql(SqlChatHistoryRepository),
}

impl ChatHistory {
    pub async fn create_conversation(
        &self,
        user_id: i64,
        title: &str,
    ) -> Result<Conversation, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo
                .lock()
                .expect("잠금 오류")
                .create_conversation(user_id, title)),
            Self::Sql(repo) => repo
                .create_conversation(user_id, title)
                .await
                .map_err(internal),
        }
    }

    pub async fn list_conversations(
        &self,
        user_id: i64,
        limit: i64,
    ) -> Result<Vec<Conversation>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo
                .lock()
                .expect("잠금 오류")
                .list_conversations(user_id, limit)),
            Self::Sql(repo) => repo
                .list_conversations(user_id, limit)
                .await
                .map_err(internal),
        }
    }

    pub async fn get_conversation(
        &self,
        user_id: i64,
        conversation_id: i64,
    ) -> Result<Option<Conversation>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo
                .lock()
                .expect("잠금 오류")
                .get_conversation(user_id, conversation_id)),
            Self::Sql(repo) => repo
                .get_conversation(user_id, conversation_id)
                .await
                .map_err(internal),
        }
    }

    pub async fn get_message(&self, message_id: i64) -> Result<Option<StoredMessage>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").get_message(message_id)),
            Self::Sql(repo) => repo.get_message(message_id).await.map_err(internal),
        }
    }

    pub async fn rename_conversation(
        &self,
        user_id: i64,
        conversation_id: i64,
        title: &str,
    ) -> Result<Option<Conversation>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").rename_conversation(
                user_id,
                conversation_id,
                title,
            )),
            Self::Sql(repo) => repo
                .rename_conversation(user_id, conversation_id, title)
                .await
                .map_err(internal),
        }
    }

    pub async fn delete_conversation(
        &self,
        user_id: i64,
        conversation_id: i64,
    ) -> Result<bool, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo
                .lock()
                .expect("잠금 오류")
                .delete_conversation(user_id, conversation_id)),
            Self::Sql(repo) => repo
                .delete_conversation(user_id, conversation_id)
                .await
                .map_err(internal),
        }
    }

    pub async fn delete_all_user(&self, user_id: i64) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete_all_user(user_id)),
            Self::Sql(repo) => repo.delete_all_user(user_id).await.map_err(internal),
        }
    }

    pub async fn add_message(
        &self,
        conversation_id: i64,
        role: &str,
        content: &str,
        status: &str,
        extra: Option<HashMap<String, Value>>,
    ) -> Result<StoredMessage, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").add_message(
                conversation_id,
                role,
                content,
                status,
                extra,
            )),
            Self::Sql(repo) => repo
                .add_message(conversation_id, role, content, status, extra)
                .await
                .map_err(internal),
        }
    }

    pub async fn list_messages(
        &self,
        conversation_id: i64,
    ) -> Result<Vec<StoredMessage>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo
                .lock()
                .expect("잠금 오류")
                .list_messages(conversation_id)),
            Self::Sql(repo) => repo.list_messages(conversation_id).await.map_err(internal),
        }
    }

    pub async fn finish_message(
        &self,
        message_id: i64,
        content: &str,
        status: &str,
        extra: Option<HashMap<String, Value>>,
    ) -> Result<(), AppError> {
        match self {
            Self::Mock(repo) => {
                repo.lock()
                    .expect("잠금 오류")
                    .finish_message(message_id, content, status, extra);
                Ok(())
            }
            Self::Sql(repo) => repo
                .finish_message(message_id, content, status, extra)
                .await
                .map_err(internal),
        }
    }

    pub async fn save_photo(
        &self,
        message_id: i64,
        data: Vec<u8>,
        mime: &str,
    ) -> Result<(), AppError> {
        match self {
            Self::Mock(repo) => {
                repo.lock()
                    .expect("잠금 오류")
                    .save_photo(message_id, data, mime);
                Ok(())
            }
            Self::Sql(repo) => repo
                .save_photo(message_id, data, mime)
                .await
                .map_err(internal),
        }
    }

    pub async fn get_photo(
        &self,
        user_id: i64,
        message_id: i64,
    ) -> Result<Option<(Vec<u8>, String)>, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo
                .lock()
                .expect("잠금 오류")
                .get_photo(user_id, message_id)),
            Self::Sql(repo) => repo.get_photo(user_id, message_id).await.map_err(internal),
        }
    }

    pub async fn delete_user_photos(&self, user_id: i64) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete_user_photos(user_id)),
            Self::Sql(repo) => repo.delete_user_photos(user_id).await.map_err(internal),
        }
    }
}

/// 분석 사진 저장소.
pub enum AnalysisPhotos {
    Mock(Arc<Mutex<InMemoryAnalysisPhotosRepository>>),
    Sql(SqlAnalysisPhotosRepository),
}

impl AnalysisPhotos {
    pub async fn add(
        &self,
        user_id: i64,
        kind: &str,
        data: Vec<u8>,
        mime: &str,
    ) -> Result<(), AppError> {
        match self {
            Self::Mock(repo) => {
                repo.lock()
                    .expect("잠금 오류")
                    .add(user_id, kind, data, mime);
                Ok(())
            }
            Self::Sql(repo) => repo.add(user_id, kind, &data, mime).await.map_err(internal),
        }
    }

    pub async fn delete_user(&self, user_id: i64) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").delete_user(user_id)),
            Self::Sql(repo) => repo.delete_user(user_id).await.map_err(internal),
        }
    }

    pub async fn count_user(&self, user_id: i64) -> Result<i64, AppError> {
        match self {
            Self::Mock(repo) => Ok(repo.lock().expect("잠금 오류").count_user(user_id)),
            Self::Sql(repo) => repo.count_user(user_id).await.map_err(internal),
        }
    }
}

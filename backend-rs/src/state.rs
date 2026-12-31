//! 의존성 조립. Python `dependencies.py`의 자리다.
//!
//! 설정에 따라 메모리 저장소와 SQL 저장소를 고른다.
//! 메모리 저장소는 `&mut self` 방식이라 공유를 위해 `Mutex`로 싼다
//! (Python의 `_xxx_memory` 싱글톤 + 스레드 잠금과 같다).
//! SQL 쪽은 요청마다 풀에서 연결을 빌려 저장소를 만든다.

use std::sync::{Arc, Mutex};

use crate::{
    config::Settings,
    repositories::{
        analysis_photos::InMemoryAnalysisPhotosRepository,
        care_visits::InMemoryCareVisitsRepository,
        chat_history::InMemoryChatHistoryRepository,
        consents::{InMemoryConsentFormsRepository, InMemoryConsentsRepository},
        date_memos::InMemoryDateMemosRepository,
        drug_safety::InMemoryDrugSafetyLookups,
        drugs::InMemoryDrugsRepository,
        medications::InMemoryMedicationsRepository,
        ocr_jobs::InMemoryOcrJobsRepository,
        pill_identities::{InMemoryPillIdentitiesRepository, PillIdentitiesRepository},
        sessions::InMemorySessionsRepository,
        users::InMemoryUsersRepository,
    },
};

/// 메모리 저장소 모음. 테스트·mock 실행에서 요청마다 잠그고 쓴다.
#[derive(Debug)]
pub struct MemRepos {
    pub users: std::sync::Arc<Mutex<InMemoryUsersRepository>>,
    pub sessions: std::sync::Arc<Mutex<InMemorySessionsRepository>>,
    pub consents: std::sync::Arc<Mutex<InMemoryConsentsRepository>>,
    pub consent_forms: std::sync::Arc<Mutex<InMemoryConsentFormsRepository>>,
    pub medications: std::sync::Arc<Mutex<InMemoryMedicationsRepository>>,
    pub care_visits: std::sync::Arc<Mutex<InMemoryCareVisitsRepository>>,
    pub date_memos: std::sync::Arc<Mutex<InMemoryDateMemosRepository>>,
    pub chat_history: std::sync::Arc<Mutex<InMemoryChatHistoryRepository>>,
    pub drugs: std::sync::Arc<Mutex<InMemoryDrugsRepository>>,
    pub drug_safety: std::sync::Arc<Mutex<InMemoryDrugSafetyLookups>>,
    pub pill_identities: std::sync::Arc<Mutex<InMemoryPillIdentitiesRepository>>,
    pub ocr_jobs: std::sync::Arc<Mutex<InMemoryOcrJobsRepository>>,
    pub analysis_photos: std::sync::Arc<Mutex<InMemoryAnalysisPhotosRepository>>,
}

/// mock 예시 알약 4개. Python `MockPillIdClient.fetch_page(1, ...)`와 같은 목록이다.
fn mock_example_pills() -> Vec<crate::schemas::pill::PillIdentity> {
    crate::providers::public_data::pill_id::MockPillIdClient::fetch_page(1, 500).1
}

impl MemRepos {
    /// 빈 저장소들로 만든다. 테스트마다 새로 만들어 격리한다.
    /// 낱알식별만 mock 예시 4개를 미리 넣는다 (Python `MockPillIdClient`와 같음).
    pub fn new() -> Self {
        let pills = InMemoryPillIdentitiesRepository::new();
        pills.upsert_many(mock_example_pills());
        Self {
            users: std::sync::Arc::new(Mutex::new(InMemoryUsersRepository::new())),
            sessions: std::sync::Arc::new(Mutex::new(InMemorySessionsRepository::new())),
            consents: std::sync::Arc::new(Mutex::new(InMemoryConsentsRepository::new())),
            consent_forms: std::sync::Arc::new(Mutex::new(InMemoryConsentFormsRepository::new())),
            medications: std::sync::Arc::new(Mutex::new(InMemoryMedicationsRepository::new())),
            care_visits: std::sync::Arc::new(Mutex::new(InMemoryCareVisitsRepository::new())),
            date_memos: std::sync::Arc::new(Mutex::new(InMemoryDateMemosRepository::new())),
            chat_history: std::sync::Arc::new(Mutex::new(InMemoryChatHistoryRepository::new())),
            drugs: std::sync::Arc::new(Mutex::new(InMemoryDrugsRepository::new())),
            drug_safety: std::sync::Arc::new(Mutex::new(InMemoryDrugSafetyLookups::new())),
            pill_identities: std::sync::Arc::new(Mutex::new(pills)),
            ocr_jobs: std::sync::Arc::new(Mutex::new(InMemoryOcrJobsRepository::new())),
            analysis_photos: std::sync::Arc::new(Mutex::new(
                InMemoryAnalysisPhotosRepository::new(),
            )),
        }
    }
}

impl Default for MemRepos {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub settings: Settings,
    /// SQL 저장소용 풀. mock DB 모드에서는 `None`이다.
    pub pool: Option<sqlx::PgPool>,
    pub mem: Arc<MemRepos>,
    /// 속도 제한기. 상태마다 따로 두어 테스트를 격리한다.
    pub rate_limiter: Arc<crate::rate_limit::RateLimiter>,
    /// 사진·답변 작업대. 상태마다 따로 두어 테스트를 격리한다.
    pub chat_jobs: Arc<crate::services::chat_jobs::ChatJobs>,
    /// 사진 동시 처리 문. 상태마다 따로 두어 테스트를 격리한다.
    pub photo_gate: Arc<crate::photo_gate::PhotoGate>,
}

impl AppState {
    /// mock 실행·테스트용. DB에 붙지 않는다.
    pub fn new_mock(settings: Settings) -> Self {
        let photo_gate = Arc::new(crate::photo_gate::PhotoGate::from_settings(&settings));
        Self {
            settings,
            pool: None,
            mem: Arc::new(MemRepos::new()),
            rate_limiter: Arc::new(crate::rate_limit::RateLimiter::new()),
            chat_jobs: Arc::new(crate::services::chat_jobs::ChatJobs::default()),
            photo_gate,
        }
    }

    /// 메모리 저장소를 쓰는 설정인지.
    pub fn use_mock_db(&self) -> bool {
        self.settings.use_mock_db
    }
}

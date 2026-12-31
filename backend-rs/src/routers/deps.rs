//! 사진 경로 실서비스 연결 어댑터. 동기 서비스 특성(`Catalog`·`OcrSource` 등)을
//! 메모리 저장소와 SQL 저장소에 붙인다.
//!
//! SQL 쪽은 비동기라 핸들의 런타임에서 `block_on`으로 돌린다. 핸들러(비동기)에서
//! 직접 부르면 안 되고 `spawn_blocking` 안에서만 쓴다. SQL 오류는 자리에 남겨
//! 핸들러가 `take_error`로 꺼내 500으로 돌려준다 (Python의 예상 못한 오류와 같음).
//! 공개 API 조회(`Lookup`)는 mock이거나 키가 없으면 `None`이다 (Python 의존과 같음).
//! 실제 조회 붙이기는 남은 작업으로 원장에 적는다.

use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
};

use tokio::runtime::Handle;

use crate::{
    errors::AppError,
    providers::ocr::{Ocr, OcrReading},
    repositories::{
        drugs::SqlDrugsRepository,
        ocr_jobs::{InMemoryOcrJobsRepository, OcrJobsRepository, SqlOcrJobsRepository},
        pill_identities::{
            InMemoryPillIdentitiesRepository, PillIdentitiesRepository, SqlPillIdentitiesRepository,
        },
    },
    schemas::pill::PillIdentity,
    services::ocr::{Catalog, Lookup, NearQuery, OcrSource},
    state::AppState,
};

use std::collections::HashMap;

/// SQL 실패를 잠깐 담아 두는 자리. 동기 특성이라 `Result`로 못 돌려준다.
#[derive(Default)]
struct ErrorSlot {
    inner: RefCell<Option<AppError>>,
}

impl ErrorSlot {
    fn put(&self) {
        self.inner.borrow_mut().replace(AppError::internal());
    }

    fn take(&self) -> Option<AppError> {
        self.inner.borrow_mut().take()
    }
}

/// 약 카탈로그. mock이면 예시 8개(Python `MockPublicDataClient`와 같음),
/// 아니면 SQL(약 검색 데이터).
pub enum CatalogRepos {
    Mem,
    Sql(SqlDrugsRepository, Handle),
}

impl CatalogRepos {
    pub fn of(state: &AppState, handle: Handle) -> Self {
        if state.settings.is_mock("drug_db") {
            Self::Mem
        } else {
            Self::Sql(
                SqlDrugsRepository::new(state.pool.clone().expect("SQL 풀이 있어야 한다")),
                handle,
            )
        }
    }
}

/// mock 예시 약 이름. Python `MOCK_DRUGS`와 같은 목록이다.
fn mock_names(kind: &str) -> Vec<String> {
    crate::services::mock_data::mock_drugs()
        .into_iter()
        .filter(|d| d.kind == kind)
        .map(|d| d.product_name)
        .collect()
}

/// 비슷한 제품명 (mock: 글자 비슷함 0.5 이상). Python `MockPublicDataClient`와 같다.
fn mock_similar_names(kind: &str, name: &str, limit: i64) -> Vec<String> {
    let query = name.trim();
    let mut scored: Vec<(f64, String)> = mock_names(kind)
        .into_iter()
        .map(|product| {
            (
                crate::rules::pill_match::similarity(query, &product),
                product,
            )
        })
        .collect();
    // 점수 내림, 동점이면 이름 내림 (Python 튜플 역순 정렬과 같음).
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.cmp(&a.1))
    });
    scored
        .into_iter()
        .filter(|(score, _)| *score >= 0.5)
        .map(|(_, name)| name)
        .take(limit.max(0) as usize)
        .collect()
}

/// 제품명에 글자가 그대로 들어 있는 약 이름 (mock).
fn mock_names_containing(kind: &str, part: &str, limit: i64) -> Vec<String> {
    mock_names(kind)
        .into_iter()
        .filter(|name| !part.is_empty() && name.contains(part))
        .take(limit.max(0) as usize)
        .collect()
}

/// 제품명이 이 글자로 시작하는 약 이름, 짧은 것부터 (mock).
fn mock_names_starting(kind: &str, prefix: &str, limit: i64) -> Vec<String> {
    let mut names: Vec<String> = mock_names(kind)
        .into_iter()
        .filter(|name| !prefix.is_empty() && name.starts_with(prefix))
        .collect();
    names.sort_by_key(|name| name.len());
    names.into_iter().take(limit.max(0) as usize).collect()
}

/// 동기 `Catalog`에 SQL 오류를 담는 자리와 함께 묶는다.
pub struct RequestCatalog {
    inner: CatalogRepos,
    slot: ErrorSlot,
}

impl RequestCatalog {
    pub fn of(state: &AppState, handle: Handle) -> Self {
        Self {
            inner: CatalogRepos::of(state, handle),
            slot: ErrorSlot::default(),
        }
    }

    /// SQL 실패가 있었으면 꺼낸다. 서비스가 끝난 뒤 핸들러가 확인한다.
    pub fn take_error(&self) -> Option<AppError> {
        self.slot.take()
    }
}

impl Catalog for RequestCatalog {
    fn similar_names(&self, kind: &str, name: &str, limit: i64) -> Vec<String> {
        match &self.inner {
            CatalogRepos::Mem => mock_similar_names(kind, name, limit),
            CatalogRepos::Sql(repo, handle) => {
                match handle.block_on(repo.similar_names(kind, name, limit)) {
                    Ok(found) => found,
                    Err(_) => {
                        self.slot.put();
                        Vec::new()
                    }
                }
            }
        }
    }

    fn names_containing(&self, kind: &str, part: &str, limit: i64) -> Vec<String> {
        match &self.inner {
            CatalogRepos::Mem => mock_names_containing(kind, part, limit),
            CatalogRepos::Sql(repo, handle) => {
                match handle.block_on(repo.names_containing(kind, part, limit)) {
                    Ok(found) => found,
                    Err(_) => {
                        self.slot.put();
                        Vec::new()
                    }
                }
            }
        }
    }

    fn names_starting(&self, kind: &str, prefix: &str, limit: i64) -> Vec<String> {
        match &self.inner {
            CatalogRepos::Mem => mock_names_starting(kind, prefix, limit),
            CatalogRepos::Sql(repo, handle) => {
                match handle.block_on(repo.names_starting(kind, prefix, limit)) {
                    Ok(found) => found,
                    Err(_) => {
                        self.slot.put();
                        Vec::new()
                    }
                }
            }
        }
    }

    fn names_by_letters(&self, kind: &str, name: &str, limit: i64) -> Vec<String> {
        match &self.inner {
            CatalogRepos::Mem => {
                crate::repositories::drugs::closest_by_letters(name, &mock_names(kind), limit)
            }
            CatalogRepos::Sql(repo, handle) => {
                match handle.block_on(repo.names_by_letters(kind, name, limit)) {
                    Ok(found) => found,
                    Err(_) => {
                        self.slot.put();
                        Vec::new()
                    }
                }
            }
        }
    }
}

/// 공개 API 조회 없음. `check_edited_name` 등의 `Option<&mut L>` 자리에 쓴다.
pub struct NoLookup;

impl Lookup for NoLookup {
    fn lookup(&mut self, _terms: Vec<String>, _near: Option<HashMap<String, NearQuery>>) {}

    fn report(&self) -> Option<&crate::providers::drug_label::PermitReport> {
        None
    }
}

/// OCR 읽기. `spawn_blocking` 안에서 `block_on`으로 돌린다.
pub struct RequestOcr {
    inner: Ocr,
    handle: Handle,
}

impl RequestOcr {
    pub fn of(state: &AppState, handle: Handle, envelope: bool) -> Self {
        let inner = if envelope {
            crate::providers::ocr::make_envelope_ocr(&state.settings)
        } else {
            crate::providers::ocr::make_ocr(&state.settings)
        };
        Self { inner, handle }
    }
}

impl OcrSource for RequestOcr {
    fn read(
        &self,
        image: &[u8],
        progress: Option<crate::providers::ocr::OcrProgress<'_>>,
    ) -> Result<OcrReading, AppError> {
        self.handle.block_on(self.inner.read(image, progress))
    }

    fn read_larger(
        &self,
        image: &[u8],
        on_start: Option<&dyn Fn()>,
    ) -> Result<Option<OcrReading>, AppError> {
        self.handle
            .block_on(self.inner.read_larger(image, on_start))
    }
}

/// 봉투 작업 기록. mock이면 메모리, 아니면 SQL.
pub enum JobRepos {
    Mem(Arc<Mutex<InMemoryOcrJobsRepository>>),
    Sql(SqlOcrJobsRepository, Handle),
}

impl JobRepos {
    pub fn of(state: &AppState, handle: Handle) -> Self {
        if state.settings.is_mock("drug_db") {
            Self::Mem(state.mem.ocr_jobs.clone())
        } else {
            Self::Sql(
                SqlOcrJobsRepository::new(state.pool.clone().expect("SQL 풀이 있어야 한다")),
                handle,
            )
        }
    }
}

/// 동기 `OcrJobsRepository`에 SQL 오류 자리를 함께 묶는다.
pub struct RequestJobs {
    inner: JobRepos,
    slot: ErrorSlot,
}

impl RequestJobs {
    pub fn of(state: &AppState, handle: Handle) -> Self {
        Self {
            inner: JobRepos::of(state, handle),
            slot: ErrorSlot::default(),
        }
    }

    /// SQL 실패가 있었으면 꺼낸다. 서비스가 끝난 뒤 핸들러가 확인한다.
    pub fn take_error(&self) -> Option<AppError> {
        self.slot.take()
    }
}

impl OcrJobsRepository for RequestJobs {
    fn save(&self, job: crate::repositories::ocr_jobs::OcrJobRecord) {
        match &self.inner {
            JobRepos::Mem(repo) => repo.lock().expect("잠금 오류").save(job),
            JobRepos::Sql(repo, handle) => {
                if handle.block_on(repo.save(job)).is_err() {
                    self.slot.put();
                }
            }
        }
    }
}

/// 낱알식별 저장소. mock이면 메모리 예시, 아니면 SQL.
pub enum PillRepos {
    Mem(Arc<Mutex<InMemoryPillIdentitiesRepository>>),
    Sql(SqlPillIdentitiesRepository, Handle),
}

impl PillRepos {
    pub fn of(state: &AppState, handle: Handle) -> Self {
        if state.settings.is_mock("drug_db") {
            Self::Mem(state.mem.pill_identities.clone())
        } else {
            Self::Sql(
                SqlPillIdentitiesRepository::new(state.pool.clone().expect("SQL 풀이 있어야 한다")),
                handle,
            )
        }
    }
}

/// 동기 `PillPhotoRepo`에 SQL 오류 자리를 함께 묶는다.
pub struct RequestPills {
    inner: PillRepos,
    slot: ErrorSlot,
}

impl RequestPills {
    pub fn of(state: &AppState, handle: Handle) -> Self {
        Self {
            inner: PillRepos::of(state, handle),
            slot: ErrorSlot::default(),
        }
    }

    /// SQL 실패가 있었으면 꺼낸다. 서비스가 끝난 뒤 핸들러가 확인한다.
    pub fn take_error(&self) -> Option<AppError> {
        self.slot.take()
    }
}

impl crate::services::pill_photo::PillPhotoRepo for RequestPills {
    fn imprint_candidates(&self, keys: &[String]) -> Vec<PillIdentity> {
        match &self.inner {
            PillRepos::Mem(repo) => repo
                .lock()
                .expect("잠금 오류")
                .find_by_imprint(keys, i64::MAX),
            PillRepos::Sql(repo, handle) => {
                match handle.block_on(repo.find_by_imprint(keys, i64::MAX)) {
                    Ok(found) => found,
                    Err(_) => {
                        self.slot.put();
                        Vec::new()
                    }
                }
            }
        }
    }

    fn look_candidates(
        &self,
        shapes: &[String],
        colors: &[String],
        limit: i64,
    ) -> Vec<PillIdentity> {
        match &self.inner {
            PillRepos::Mem(repo) => repo
                .lock()
                .expect("잠금 오류")
                .find_by_look(shapes, colors, limit),
            PillRepos::Sql(repo, handle) => {
                match handle.block_on(repo.find_by_look(shapes, colors, limit)) {
                    Ok(found) => found,
                    Err(_) => {
                        self.slot.put();
                        Vec::new()
                    }
                }
            }
        }
    }

    fn stored_count(&self) -> i64 {
        match &self.inner {
            PillRepos::Mem(repo) => repo.lock().expect("잠금 오류").count(),
            PillRepos::Sql(repo, handle) => match handle.block_on(repo.count()) {
                Ok(n) => n,
                Err(_) => {
                    self.slot.put();
                    0
                }
            },
        }
    }

    fn refreshed_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        match &self.inner {
            PillRepos::Mem(repo) => repo.lock().expect("잠금 오류").last_refresh(),
            PillRepos::Sql(repo, handle) => match handle.block_on(repo.last_refresh()) {
                Ok(at) => at,
                Err(_) => {
                    self.slot.put();
                    None
                }
            },
        }
    }
}

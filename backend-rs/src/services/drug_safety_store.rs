//! 복용 주의 자료를 DB에 남기고, 없는 것은 뒤에서 받는다.
//!
//! Python `services/drug_safety_store.py`의 `StoredDrugSafety`와 같다.
//! - 저장된 것은 바로 돌려준다. 30일이 지났으면 그대로 돌려주면서 뒤에서 새로 받는다.
//! - 없으면 받기를 맡기고 `ReadMiss::Pending`을 낸다 (Python `LookupPending`).
//!   받는 중에 또 물어도 두 번 부르지 않는다.
//! - 실패하면 최대 4번까지 다시 시도하고, 끝내 안 되면 실패로 기억해
//!   `forget_failures()` 전까지 오류를 낸다.
//! - 제품을 찾으면 그 약의 병용금기·효능군도 이어서 받는다.
//!
//! 스레드·큐 대신 tokio 작업으로 뒤에서 받는다. 재시도는 같은 작업 안에서
//! 최대 4번까지 바로 다시 시도한다 (Python은 큐 맨 뒤로 보내지만, 워커가
//! 비어 있을 때의 차례는 같다).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::{
    errors::AppError,
    providers::drug_safety::{DrugFact, MfdsDrugSafety},
    repositories::drug_safety::SqlDrugSafetyLookups,
    rules::intake_limits::Limit,
    schemas::drugs::ComboTaboo,
};

/// 저장된 자료가 오래된 기준 (30일).
const FRESH: Duration = Duration::from_secs(30 * 24 * 3600);
/// 없는 약을 메모리에만 기억하는 시간 (24시간).
const NOT_FOUND_TTL: Duration = Duration::from_secs(24 * 3600);
/// 받기 최대 시도.
const MAX_TRIES: u32 = 4;

/// 자료 종류. Python `FACT, LIMITS, TABOOS, EFFICACY`와 같다.
pub const FACT_KIND: &str = "fact_v1";
pub const LIMITS_KIND: &str = "limits_v1";
pub const TABOOS_KIND: &str = "taboos_v1";
pub const EFFICACY_KIND: &str = "efficacy_v1";

type Job = (String, String);

#[derive(Default)]
struct StoreState {
    working: HashSet<Job>,
    failed: HashSet<Job>,
    not_found: HashMap<Job, Instant>,
}

/// 저장 읽기 결과. 받는 중·실패를 호출부에 알린다.
pub enum ReadMiss {
    /// 받기를 맡겼으니 나중에 다시 물어본다 (Python `LookupPending`).
    Pending,
    /// 예전에 실패한 것 (Python `AppError("PUBLIC_API_ERROR", ...)`).
    Failed(AppError),
}

/// `ReadMiss`를 호출부 오류로 바꾼다. 받는 중은 202로 알린다.
impl From<ReadMiss> for AppError {
    fn from(miss: ReadMiss) -> Self {
        match miss {
            ReadMiss::Pending => AppError::new("LOOKUP_PENDING", "식약처에서 받는 중", 202),
            ReadMiss::Failed(e) => e,
        }
    }
}

/// DB 저장 + 뒤에서 받기. `Arc`로 나눠 쓰고, 받는 작업은 tokio로 뒤에서 돈다.
pub struct StoredDrugSafety {
    inner: MfdsDrugSafety,
    store: SqlDrugSafetyLookups,
    state: Mutex<StoreState>,
}

impl StoredDrugSafety {
    pub fn new(inner: MfdsDrugSafety, store: SqlDrugSafetyLookups) -> Self {
        Self {
            inner,
            store,
            state: Mutex::new(StoreState::default()),
        }
    }

    /// 실패로 기억한 조회를 다시 시도할 수 있게 한다.
    pub fn forget_failures(&self) {
        self.state.lock().expect("잠금 오류").failed.clear();
    }

    /// 저장된 JSON을 읽어 바꾼다. 없으면 `Ok(None)`.
    fn decode<T>(value: Option<Value>) -> Result<Option<T>, ReadMiss>
    where
        T: serde::de::DeserializeOwned,
    {
        match value {
            Some(v) => serde_json::from_value(v).map(Some).map_err(|e| {
                ReadMiss::Failed(AppError::new(
                    "DB_READ",
                    format!("저장 읽기 실패: {e}"),
                    500,
                ))
            }),
            None => Ok(None),
        }
    }

    fn encode<T>(value: &T) -> Result<Value, AppError>
    where
        T: serde::Serialize,
    {
        serde_json::to_value(value)
            .map_err(|e| AppError::new("DB_WRITE", format!("저장 쓰기 실패: {e}"), 500))
    }

    /// 약 찾기. 없으면 `Ok(None)`, 받는 중이면 `Pending`, 실패 이력이면 `Failed`.
    pub async fn find(
        self: &Arc<Self>,
        insurance_code: &str,
        item_code: &str,
        name: &str,
    ) -> Result<Option<DrugFact>, ReadMiss> {
        let key: String = format!("{insurance_code}|{item_code}|{name}")
            .chars()
            .take(500)
            .collect();
        let me = self.clone();
        let (insurance_code, item_code, name) = (
            insurance_code.to_string(),
            item_code.to_string(),
            name.to_string(),
        );
        let me2 = me.clone();
        let value = me
            .read_value(FACT_KIND, &key, move || {
                let me = me2.clone();
                let (insurance_code, item_code, name) =
                    (insurance_code.clone(), item_code.clone(), name.clone());
                async move {
                    let found = me.inner.find(&insurance_code, &item_code, &name).await?;
                    match found {
                        Some(fact) => {
                            if !fact.item_code.is_empty() {
                                me.follow(&fact.item_code).await;
                            }
                            Self::encode(&fact)
                        }
                        None => Ok(Value::Null),
                    }
                }
            })
            .await?;
        Self::decode(value)
    }

    /// 제품이 정해지면 병용금기·효능군도 이어서 받는다. 실패는 무시한다.
    async fn follow(self: &Arc<Self>, item_code: &str) {
        let _ = self.combo_taboos(item_code).await;
        let _ = self.efficacy_groups(item_code).await;
    }

    /// 복용량 기준 목록.
    pub async fn limits(self: &Arc<Self>) -> Result<Vec<Limit>, ReadMiss> {
        let me = self.clone();
        let me2 = me.clone();
        let value = me
            .read_value(LIMITS_KIND, "", move || {
                let me = me2.clone();
                async move { Self::encode(&me.inner.limits().await?) }
            })
            .await?;
        Ok(Self::decode(value)?.unwrap_or_default())
    }

    /// 병용금기 (상대 성분별).
    pub async fn combo_taboos(
        self: &Arc<Self>,
        item_code: &str,
    ) -> Result<Vec<ComboTaboo>, ReadMiss> {
        let me = self.clone();
        let code = item_code.to_string();
        let (me2, code2) = (me.clone(), code.clone());
        let value = me
            .read_value(TABOOS_KIND, &code, move || {
                let (me, code) = (me2.clone(), code2.clone());
                async move { Self::encode(&me.inner.combo_taboos(&code).await?) }
            })
            .await?;
        Ok(Self::decode(value)?.unwrap_or_default())
    }

    /// DUR 효능군 이름들.
    pub async fn efficacy_groups(
        self: &Arc<Self>,
        item_code: &str,
    ) -> Result<Vec<String>, ReadMiss> {
        let me = self.clone();
        let code = item_code.to_string();
        let (me2, code2) = (me.clone(), code.clone());
        let value = me
            .read_value(EFFICACY_KIND, &code, move || {
                let (me, code) = (me2.clone(), code2.clone());
                async move { Self::encode(&me.inner.efficacy_groups(&code).await?) }
            })
            .await?;
        Ok(Self::decode(value)?.unwrap_or_default())
    }

    /// 저장된 값을 읽는다. 없거나 오래됐으면 뒤에서 받기를 맡긴다.
    async fn read_value<Fut, Make>(
        self: &Arc<Self>,
        kind: &str,
        key: &str,
        make: Make,
    ) -> Result<Option<Value>, ReadMiss>
    where
        Fut: Future<Output = Result<Value, AppError>> + Send + 'static,
        Make: Fn() -> Fut + Send + Sync + 'static,
    {
        let job: Job = (kind.to_string(), key.to_string());
        if let Some((value, fetched_at)) = self.store.get(kind, key).await.map_err(|e| {
            ReadMiss::Failed(AppError::new(
                "DB_READ",
                format!("저장 읽기 실패: {e}"),
                500,
            ))
        })? {
            // 30일이 지났으면 그대로 돌려주면서 뒤에서 새로 받는다.
            if chrono::Utc::now() - fetched_at > chrono::Duration::from_std(FRESH).expect("30일") {
                self.order(job, make);
            }
            return Ok(Some(value));
        }
        {
            let state = self.state.lock().expect("잠금 오류");
            if let Some(at) = state.not_found.get(&job)
                && at.elapsed() < NOT_FOUND_TTL
            {
                // 없는 약은 DB에 남기지 않고 메모리에만 하루 기억한다.
                return Ok(None);
            }
        }
        if !self.order(job, make) {
            return Err(ReadMiss::Failed(AppError::new(
                "PUBLIC_API_ERROR",
                "식약처 조회 실패",
                502,
            )));
        }
        Err(ReadMiss::Pending)
    }

    /// 받기를 맡긴다. 이미 여러 번 실패한 것이면 맡기지 않고 false.
    fn order<Fut, Make>(self: &Arc<Self>, job: Job, make: Make) -> bool
    where
        Fut: Future<Output = Result<Value, AppError>> + Send + 'static,
        Make: Fn() -> Fut + Send + Sync + 'static,
    {
        {
            let mut state = self.state.lock().expect("잠금 오류");
            if state.failed.contains(&job) {
                return false;
            }
            if state.working.contains(&job) {
                return true;
            }
            state.working.insert(job.clone());
        }
        let me = self.clone();
        tokio::spawn(async move {
            me.work(job, make).await;
        });
        true
    }

    /// 뒤에서 받기. 최대 4번까지 다시 시도한다.
    async fn work<Fut, Make>(&self, job: Job, make: Make)
    where
        Fut: Future<Output = Result<Value, AppError>> + Send + 'static,
        Make: Fn() -> Fut + Send + Sync + 'static,
    {
        let mut tries: u32 = 0;
        loop {
            tries += 1;
            match make().await {
                Ok(value) => {
                    self.keep(&job, value).await;
                    break;
                }
                Err(e) => {
                    // 약 이름은 건강정보라 로그에 남기지 않는다.
                    tracing::warn!("복용 주의 자료 받기 실패 {tries}/{MAX_TRIES}: {}", e.code);
                    if tries < MAX_TRIES {
                        // Python은 큐 맨 뒤로 보내지만, 워커가 비어 있을 때의 차례는 같다.
                        tokio::task::yield_now().await;
                        continue;
                    }
                    let mut state = self.state.lock().expect("잠금 오류");
                    state.failed.insert(job.clone());
                    state.working.remove(&job);
                    break;
                }
            }
        }
        if !self.state.lock().expect("잠금 오류").failed.contains(&job) {
            self.state.lock().expect("잠금 오류").working.remove(&job);
        }
    }

    /// 받은 값을 저장한다. `Null`(없는 약)은 메모리에만 하루 기억한다.
    async fn keep(&self, job: &Job, value: Value) {
        if value.is_null() {
            self.state
                .lock()
                .expect("잠금 오류")
                .not_found
                .insert(job.clone(), Instant::now());
            return;
        }
        if let Err(e) = self.store.save(&job.0, &job.1, value).await {
            tracing::warn!("복용 주의 자료 저장 실패: {e}");
        }
    }
}

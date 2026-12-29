//! 복용 주의 자료 저장소 (`drug_safety_lookups`).
//! Python `repositories/drug_safety.py`의 Rust 대응이다.
//! (종류, 찾은 값) → 식약처 조회 결과와 받은 시각을 저장한다.
//!
//! `DrugSafetyLookups`(Protocol 그대로) + `InMemoryDrugSafetyLookups` +
//! `SqlDrugSafetyLookups`를 둔다. Sql은 async라 트레이트 대신 같은 이름의
//! 고유 메서드를 둔다. 오류 변환은 `crate::db::RepoError: From<sqlx::Error>`를 가정한다.

use std::collections::HashMap;
use std::sync::Mutex;

use chrono::{DateTime, Utc};

use crate::db::RepoError;

/// 복용 주의 조회 인터페이스. Python `DrugSafetyLookups` 그대로다.
pub trait DrugSafetyLookups {
    fn get(&self, kind: &str, key: &str) -> Option<(serde_json::Value, DateTime<Utc>)>;
    fn save(&self, kind: &str, key: &str, value: serde_json::Value);
}

/// (품목기준코드, 성분명) → (원본 JSON, 가져온 시각).
type SafetyCache = HashMap<(String, String), (serde_json::Value, DateTime<Utc>)>;

/// mock 저장소. 서버를 다시 시작하면 초기화된다.
#[derive(Debug, Default)]
pub struct InMemoryDrugSafetyLookups {
    inner: Mutex<SafetyCache>,
}

impl InMemoryDrugSafetyLookups {
    /// 빈 저장소를 만든다.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
        }
    }
}

impl DrugSafetyLookups for InMemoryDrugSafetyLookups {
    fn get(&self, kind: &str, key: &str) -> Option<(serde_json::Value, DateTime<Utc>)> {
        let inner = self.inner.lock().expect("잠금 오류");
        inner.get(&(kind.to_string(), key.to_string())).cloned()
    }

    fn save(&self, kind: &str, key: &str, value: serde_json::Value) {
        let mut inner = self.inner.lock().expect("잠금 오류");
        inner.insert((kind.to_string(), key.to_string()), (value, Utc::now()));
    }
}

/// SQL 저장소. 뒤에서 받는 스레드도 쓰므로 요청의 연결을 나눠 쓰지 않고 풀에서 바로 쓴다.
pub struct SqlDrugSafetyLookups {
    pool: sqlx::PgPool,
}

impl SqlDrugSafetyLookups {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// 한 건을 찾는다. 없으면 `Ok(None)`이다.
    pub async fn get(
        &self,
        kind: &str,
        key: &str,
    ) -> Result<Option<(serde_json::Value, DateTime<Utc>)>, RepoError> {
        let row = sqlx::query!(
            r#"SELECT value AS "value: serde_json::Value",
                fetched_at AS "fetched_at: chrono::DateTime<chrono::Utc>"
                FROM drug_safety_lookups WHERE kind = $1 AND lookup_key = $2"#,
            kind,
            key
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(row.map(|r| (r.value, r.fetched_at)))
    }

    /// 한 건을 저장한다. 있으면 덮어쓴다.
    pub async fn save(
        &self,
        kind: &str,
        key: &str,
        value: serde_json::Value,
    ) -> Result<(), RepoError> {
        sqlx::query!(
            r#"INSERT INTO drug_safety_lookups (kind, lookup_key, value, fetched_at)
                VALUES ($1, $2, $3, now())
                ON CONFLICT (kind, lookup_key) DO UPDATE
                SET value = EXCLUDED.value, fetched_at = now()"#,
            kind,
            key,
            value
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(())
    }
}

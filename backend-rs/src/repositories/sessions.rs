//! 로그아웃된 세션(sid) 보관소. Python `repositories/sessions.py`의 Rust 대응이다.
//!
//! `SessionsRepository`(Protocol 그대로) + `InMemorySessionsRepository` +
//! `SqlSessionsRepository`를 둔다. Sql은 async라 트레이트 대신 같은 이름의
//! 고유 메서드를 두며, 같은 sid 중복 폐기는 멱등 처리한다.
//! 오류 변환은 `crate::db::RepoError: From<sqlx::Error>`를 가정한다.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// 폐기 기록 보관 기한(초). 세션 절대 수명(기본 24시간)을 넉넉히 덮는 선에서
/// 기록이 무한히 쌓이는 것만 막는다. 만료된 세션의 기록은 어차피 검사에 닿지 않는다.
const RETENTION_SECS: u64 = 30 * 24 * 3600;

/// 지금 시각(초, UNIX 시간)이다. 시스템 시계가 뒤로 가면 0을 돌린다.
fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 폐기된 세션 id 보관소 인터페이스. Python `SessionsRepository` 그대로다.
pub trait SessionsRepository {
    fn revoke(&mut self, sid: &str);
    fn is_revoked(&mut self, sid: &str) -> bool;
}

/// mock 보관소. 서버를 재시작하면 초기화된다.
#[derive(Debug, Default)]
pub struct InMemorySessionsRepository {
    revoked: HashMap<String, u64>,
}

impl InMemorySessionsRepository {
    /// 빈 보관소를 만든다.
    pub fn new() -> Self {
        Self {
            revoked: HashMap::new(),
        }
    }

    /// 폐기된 sid 목록으로 시작한다 (`revoked or ()`와 같다).
    pub fn with_seed(revoked: Vec<String>) -> Self {
        let now = now_secs();
        Self {
            revoked: revoked.into_iter().map(|sid| (sid, now)).collect(),
        }
    }

    /// 보관 기한이 지난 기록을 버린다.
    fn purge_expired(&mut self, now: u64) {
        let cutoff = now.saturating_sub(RETENTION_SECS);
        self.revoked.retain(|_, at| *at >= cutoff);
    }
}

impl SessionsRepository for InMemorySessionsRepository {
    fn revoke(&mut self, sid: &str) {
        let now = now_secs();
        self.purge_expired(now);
        self.revoked.insert(sid.to_string(), now);
    }

    fn is_revoked(&mut self, sid: &str) -> bool {
        // 조회 때도 만료 기록을 버리므로 `&mut self`다 (Python과 같다).
        self.purge_expired(now_secs());
        self.revoked.contains_key(sid)
    }
}

/// `revoked_sessions` 테이블 저장소. 같은 sid 중복 폐기는 멱등 처리한다.
pub struct SqlSessionsRepository {
    pool: sqlx::PgPool,
}

impl SqlSessionsRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// 세션을 폐기한다. 이미 폐기됐어도 성공으로 본다 (로그아웃 멱등).
    pub async fn revoke(&self, sid: &str) -> Result<(), crate::db::RepoError> {
        sqlx::query!(
            r#"INSERT INTO revoked_sessions (sid) VALUES ($1) ON CONFLICT (sid) DO NOTHING"#,
            sid
        )
        .execute(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(())
    }

    /// 폐기된 세션인지 본다.
    pub async fn is_revoked(&self, sid: &str) -> Result<bool, crate::db::RepoError> {
        let row = sqlx::query!(r#"SELECT sid FROM revoked_sessions WHERE sid = $1"#, sid)
            .fetch_optional(&self.pool)
            .await
            .map_err(crate::db::RepoError::from)?;
        Ok(row.is_some())
    }
}

//! DB 연결 풀과 행 타입. Python `db/database.py` + `db/models.py`의 자리다.
//!
//! 풀은 처음 쓸 때 만든다 (DB 없이도 앱과 테스트가 뜨도록).
//! sqlx 쿼리는 컴파일 타임 검사 매크로(`query!`·`query_as!`)만 쓴다.
//! 나중에 `cargo sqlx prepare` 캐시를 뽑기 위한 조건이다.
//! 매크로 안 SQL은 `ufill_rust_check` 스키마(마이그레이션 head, 20 테이블)에 맞는 것만 쓴다.

use std::{fmt, time::Duration};

/// sqlx Postgres 연결 풀.
pub type PgPool = sqlx::PgPool;

/// 저장소 오류. Python `core/exceptions.py`의 `AppError`가 아니라
/// DB 단계 전용 오류다 (라우터에서는 `errors::AppError`로 바꾼다).
#[derive(Debug)]
pub enum RepoError {
    /// sqlx(DB 연결·쿼리) 실패.
    Sql(sqlx::Error),
}

impl fmt::Display for RepoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sql(err) => write!(f, "DB 오류: {err}"),
        }
    }
}

impl std::error::Error for RepoError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sql(err) => Some(err),
        }
    }
}

impl From<sqlx::Error> for RepoError {
    fn from(err: sqlx::Error) -> Self {
        Self::Sql(err)
    }
}

/// `postgresql+psycopg://` 접두사를 sqlx 형식(`postgresql://`)으로 바꾼다.
/// 연결 동작은 바꾸지 않는다 (`config::Settings`와 같은 규칙).
fn normalize_url(url: &str) -> String {
    url.replace("postgresql+psycopg://", "postgresql://")
}

/// 연결 풀을 만든다. DB가 꺼져 있을 때 오래 기다리지 않게 타임아웃을 둔다.
/// 최대 연결 수는 설정(`DB_MAX_CONNECTIONS`, 기본 15 = Python pool+overflow 총량)에서 받는다.
pub async fn connect(url: &str, max_connections: u32) -> Result<PgPool, RepoError> {
    let url = normalize_url(url);
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(max_connections.max(1))
        .acquire_timeout(Duration::from_secs(3))
        .connect(&url)
        .await?;
    Ok(pool)
}

/// `DATABASE_URL` 환경 변수로 풀을 만든다 (`+psycopg` 접미사를 떼고 읽는다).
/// 변수가 없으면 그대로 멈춘다 (설정 누락은 시작할 때 터져야 한다).
pub fn from_env_url() -> String {
    normalize_url(&std::env::var("DATABASE_URL").expect("DATABASE_URL 환경 변수가 필요하다"))
}

/// 살아 있는지 확인한다 (`SELECT 1`, Python `check_db_connection`과 동일).
pub async fn ping<'e>(ex: impl sqlx::PgExecutor<'e>) -> Result<(), RepoError> {
    sqlx::query!("SELECT 1 AS one")
        .fetch_one(ex)
        .await
        .map(|_| ())
        .map_err(RepoError::from)
}

// ── 행 타입 (re-export 자리: 저장소가 커지면 여기서 나눠 내보낸다) ──

/// `medications` 행. `created_at`은 tz-aware(`server_default=now()`)라
/// `chrono::DateTime<chrono::Utc>`로 받는다.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MedicationRow {
    pub id: i32,
    pub user_id: i32,
    pub drug_name: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// `chat_messages` 행. `extra`는 JSONB라
/// `sqlx::types::Json<serde_json::Value>`로 받는다 (NULL 가능).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ChatMessageRow {
    pub id: i32,
    pub conversation_id: i32,
    pub role: String,
    pub content: String,
    pub status: String,
    pub extra: Option<sqlx::types::Json<serde_json::Value>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// `chat_photos` 행. 사진 바이트(`LargeBinary`)는 `Vec<u8>`로 받는다.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ChatPhotoRow {
    pub id: i32,
    pub message_id: i32,
    pub mime: String,
    pub data: Vec<u8>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// `ocr_jobs` 행. id는 UUID 기본키라 `uuid::Uuid`로 받는다.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OcrJobRow {
    pub id: uuid::Uuid,
    pub status: String,
    pub extracted_names: Vec<String>,
    pub error: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// `drug_safety_lookups` 행. `value`는 NOT NULL JSONB라
/// `serde_json::Value`로 직접 받는다.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DrugSafetyLookupRow {
    pub kind: String,
    pub lookup_key: String,
    pub value: serde_json::Value,
    pub fetched_at: chrono::DateTime<chrono::Utc>,
}

/// 복약 한 건의 생성 시각을 읽는다 (timestamptz 매핑 확인용).
/// 풀·트랜잭션 모두 받는다 (테스트는 트랜잭션 안에서 읽어야 보인다).
pub async fn medication_created_at<'e>(
    ex: impl sqlx::PgExecutor<'e>,
    id: i32,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, RepoError> {
    let row = sqlx::query!("SELECT created_at FROM medications WHERE id = $1", id)
        .fetch_optional(ex)
        .await?;
    Ok(row.map(|r| r.created_at))
}

/// 채팅 말 한 건을 읽는다 (JSONB `extra` 매핑 확인용).
/// 풀·트랜잭션 모두 받는다 (테스트는 트랜잭션 안에서 읽어야 보인다).
pub async fn chat_message_by_id<'e>(
    ex: impl sqlx::PgExecutor<'e>,
    id: i32,
) -> Result<Option<ChatMessageRow>, RepoError> {
    sqlx::query_as!(
        ChatMessageRow,
        r#"SELECT id, conversation_id, role, content, status,
                  extra AS "extra: sqlx::types::Json<serde_json::Value>",
                  created_at
             FROM chat_messages WHERE id = $1"#,
        id
    )
    .fetch_optional(ex)
    .await
    .map_err(RepoError::from)
}

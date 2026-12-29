//! F05 봉투 사진 분석 기록(`ocr_jobs`) 저장소. 원본 사진은 저장하지 않는다.
//! Python `repositories/ocr_jobs.py`의 Rust 대응이다.
//!
//! `OcrJobsRepository`(Protocol 그대로) + `InMemoryOcrJobsRepository` +
//! `SqlOcrJobsRepository`를 둔다. Sql은 async라 트레이트 대신 같은 이름의
//! 고유 메서드를 둔다. 오류 변환은 `crate::db::RepoError: From<sqlx::Error>`를 가정한다.

use std::sync::Mutex;

use crate::db::RepoError;

/// 봉투 분석 진행·결과 종류.
pub const OCR_STATUSES: [&str; 2] = ["done", "failed"];

/// 봉투 분석 기록 하나.
#[derive(Debug, Clone)]
pub struct OcrJobRecord {
    pub job_id: String,
    pub status: String,
    pub extracted_names: Vec<String>,
    pub error: Option<String>,
}

impl OcrJobRecord {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        if !OCR_STATUSES.contains(&self.status.as_str()) {
            return Err("status는 done·failed 중 하나여야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 봉투 분석 기록 인터페이스. Python `OcrJobsRepository` 그대로다.
pub trait OcrJobsRepository {
    fn save(&self, job: OcrJobRecord);
}

/// mock 저장소. 서버를 다시 시작하면 초기화된다.
#[derive(Debug, Default)]
pub struct InMemoryOcrJobsRepository {
    inner: Mutex<Vec<OcrJobRecord>>,
}

impl InMemoryOcrJobsRepository {
    /// 빈 저장소를 만든다.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Vec::new()),
        }
    }

    /// 저장된 기록을 순서대로 꺼낸다 (테스트용).
    pub fn jobs(&self) -> Vec<OcrJobRecord> {
        self.inner.lock().expect("잠금 오류").clone()
    }
}

impl OcrJobsRepository for InMemoryOcrJobsRepository {
    fn save(&self, job: OcrJobRecord) {
        self.inner.lock().expect("잠금 오류").push(job);
    }
}

/// `ocr_jobs` 테이블 저장소. `job_id`(hex)를 UUID PK로 쓴다. 같은 작업 저장은 멱등 처리한다.
pub struct SqlOcrJobsRepository {
    pool: sqlx::PgPool,
}

impl SqlOcrJobsRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// 기록을 저장한다. 이미 기록된 작업은 롤백하고 성공으로 본다.
    pub async fn save(&self, job: OcrJobRecord) -> Result<(), RepoError> {
        // `job_id`(hex)를 UUID로 바꿔 묶는다. 잘못된 값은 인자 오류로 실패한다.
        let id = uuid::Uuid::parse_str(&job.job_id)
            .map_err(|e| RepoError::from(sqlx::Error::InvalidArgument(e.to_string())))?;
        let done = sqlx::query!(
            r#"INSERT INTO ocr_jobs (id, status, extracted_names, error)
                VALUES ($1, $2, $3, $4)"#,
            id,
            job.status,
            job.extracted_names.as_slice(),
            job.error.as_deref()
        )
        .execute(&self.pool)
        .await;
        match done {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(db))
                if db.code().map(|c| c.as_ref() == "23505").unwrap_or(false) =>
            {
                Ok(())
            }
            Err(e) => Err(RepoError::from(e)),
        }
    }
}

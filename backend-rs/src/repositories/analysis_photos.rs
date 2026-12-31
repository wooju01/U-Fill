//! 알약·약봉투 분석 사진(`analysis_photos`) 저장소. Python `repositories/analysis_photos.py`의 대응이다.
//!
//! 사진은 서비스(`services/analysis_photos`)가 보기용으로 줄인 JPEG만 넘긴다.
//! 새 SQL은 `sqlx::query`(실행 시점 검사)를 쓴다 (`rag/retriever.rs`와 같은 이유:
//! 오프라인 캐시에 없는 `query!` 매크로는 빌드하지 못한다).

use std::sync::Mutex;

use crate::db::RepoError;

/// 분석 사진 종류. DB 체크 제약(`ck_analysis_photos_kind`)과 같다.
pub const ANALYSIS_PHOTO_KINDS: [&str; 3] = ["envelope", "pill_front", "pill_back"];

/// 분석 사진 저장소 인터페이스. `user_id`는 `users.id` (숫자)다.
pub trait AnalysisPhotosRepository {
    fn add(&self, user_id: i64, kind: &str, data: Vec<u8>, mime: &str);
    fn delete_user(&self, user_id: i64) -> i64;
    fn count_user(&self, user_id: i64) -> i64;
}

/// 저장 한 장 (사용자·종류·줄인 JPEG·형식).
type StoredPhoto = (i64, String, Vec<u8>, String);

/// mock 저장소. 서버를 다시 시작하면 초기화된다.
#[derive(Debug, Default)]
pub struct InMemoryAnalysisPhotosRepository {
    items: Mutex<Vec<StoredPhoto>>,
}

impl InMemoryAnalysisPhotosRepository {
    /// 빈 저장소를 만든다.
    pub fn new() -> Self {
        Self {
            items: Mutex::new(Vec::new()),
        }
    }
}

impl AnalysisPhotosRepository for InMemoryAnalysisPhotosRepository {
    fn add(&self, user_id: i64, kind: &str, data: Vec<u8>, mime: &str) {
        self.items.lock().expect("잠금 오류").push((
            user_id,
            kind.to_string(),
            data,
            mime.to_string(),
        ));
    }

    fn delete_user(&self, user_id: i64) -> i64 {
        let mut items = self.items.lock().expect("잠금 오류");
        let before = items.len();
        items.retain(|p| p.0 != user_id);
        (before - items.len()) as i64
    }

    fn count_user(&self, user_id: i64) -> i64 {
        self.items
            .lock()
            .expect("잠금 오류")
            .iter()
            .filter(|p| p.0 == user_id)
            .count() as i64
    }
}

/// `analysis_photos` 테이블 저장소.
pub struct SqlAnalysisPhotosRepository {
    pool: sqlx::PgPool,
}

impl SqlAnalysisPhotosRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// 줄인 사진을 저장한다.
    pub async fn add(
        &self,
        user_id: i64,
        kind: &str,
        data: &[u8],
        mime: &str,
    ) -> Result<(), RepoError> {
        sqlx::query(
            "INSERT INTO analysis_photos (user_id, kind, data, mime) VALUES ($1, $2, $3, $4)",
        )
        .bind(user_id as i32)
        .bind(kind)
        .bind(data)
        .bind(mime)
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(())
    }

    /// 사용자의 분석 사진을 모두 지우고 지운 개수를 돌려준다.
    pub async fn delete_user(&self, user_id: i64) -> Result<i64, RepoError> {
        let done = sqlx::query("DELETE FROM analysis_photos WHERE user_id = $1")
            .bind(user_id as i32)
            .execute(&self.pool)
            .await
            .map_err(RepoError::from)?;
        Ok(done.rows_affected() as i64)
    }

    /// 사용자의 분석 사진 개수를 센다.
    pub async fn count_user(&self, user_id: i64) -> Result<i64, RepoError> {
        let row = sqlx::query("SELECT COUNT(*) AS n FROM analysis_photos WHERE user_id = $1")
            .bind(user_id as i32)
            .fetch_one(&self.pool)
            .await
            .map_err(RepoError::from)?;
        use sqlx::Row;
        row.try_get::<i64, _>("n").map_err(RepoError::from)
    }
}

//! 일자별 메모 저장소. Python `repositories/date_memos.py`의 Rust 대응이다.
//!
//! `DateMemosRepository`(Protocol 그대로) + `InMemoryDateMemosRepository` +
//! `SqlDateMemosRepository`를 둔다. Sql은 async라 트레이트 대신 같은 이름의
//! 고유 메서드를 두며, 못 찾음은 `Ok(None)`·`Ok(false)`로 돌린다.
//! 오류 변환은 `crate::db::RepoError: From<sqlx::Error>`를 가정한다.
//!
//! // TX: 회원 탈퇴처럼 여러 저장소를 함께 지울 때는
//! // services 단계에서 pool.begin()으로 묶는다.

use chrono::{DateTime, Utc};

use crate::schemas::date_memos::DateMemo;

/// 일자별 메모 저장소 인터페이스. Python `DateMemosRepository` 그대로다.
pub trait DateMemosRepository {
    fn list(&self, user_id: &str) -> Vec<DateMemo>;
    fn get(&self, user_id: &str, memo_date: &str) -> Option<DateMemo>;
    fn upsert(&mut self, memo: DateMemo) -> DateMemo;
    fn delete(&mut self, user_id: &str, memo_date: &str) -> bool;
    fn delete_all(&mut self, user_id: &str) -> i64;
}

/// mock 저장소. 서버를 재시작하면 초기화된다.
#[derive(Debug, Default)]
pub struct InMemoryDateMemosRepository {
    items: Vec<DateMemo>,
}

impl InMemoryDateMemosRepository {
    /// 빈 저장소를 만든다.
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    /// 씨앗 목록으로 시작한다 (`seed or []`와 같다).
    pub fn with_seed(seed: Vec<DateMemo>) -> Self {
        Self { items: seed }
    }
}

impl DateMemosRepository for InMemoryDateMemosRepository {
    fn list(&self, user_id: &str) -> Vec<DateMemo> {
        self.items
            .iter()
            .filter(|m| m.user_id == user_id)
            .cloned()
            .collect()
    }

    fn get(&self, user_id: &str, memo_date: &str) -> Option<DateMemo> {
        self.items
            .iter()
            .find(|m| m.user_id == user_id && m.memo_date == memo_date)
            .cloned()
    }

    fn upsert(&mut self, memo: DateMemo) -> DateMemo {
        if let Some(pos) = self
            .items
            .iter()
            .position(|m| m.user_id == memo.user_id && m.memo_date == memo.memo_date)
        {
            self.items[pos] = memo.clone();
            return memo;
        }
        self.items.push(memo.clone());
        memo
    }

    fn delete(&mut self, user_id: &str, memo_date: &str) -> bool {
        if let Some(pos) = self
            .items
            .iter()
            .position(|m| m.user_id == user_id && m.memo_date == memo_date)
        {
            self.items.remove(pos);
            return true;
        }
        false
    }

    fn delete_all(&mut self, user_id: &str) -> i64 {
        let before = self.items.len();
        self.items.retain(|m| m.user_id != user_id);
        (before - self.items.len()) as i64
    }
}

/// DB 행 모양 (`date_memos` 테이블). user_id는 DB에서 숫자다.
struct DateMemoRow {
    id: i32,
    user_id: i32,
    memo_date: String,
    text: String,
    created_at: Option<DateTime<Utc>>,
}

impl DateMemoRow {
    /// 행을 스키마로 바꾼다 (user_id 숫자를 글자로, NULL은 빈 글자로 둔다).
    fn into_schema(self) -> DateMemo {
        DateMemo {
            id: self.id as i64,
            user_id: self.user_id.to_string(),
            memo_date: self.memo_date,
            text: self.text,
            created_at: self.created_at,
        }
    }
}

/// 글자 user_id를 숫자 id로 바꾼다. 서비스는 항상 숫자 글자를 넘기므로,
/// 잘못된 값은 0으로 바꿔 못 찾음으로 처리한다 (DB `CHECK (user_id > 0)`).
fn parse_user_id(user_id: &str) -> i32 {
    user_id.parse::<i32>().unwrap_or(0)
}

/// `date_memos` 테이블 저장소. id는 DB 자동 번호를 쓴다.
pub struct SqlDateMemosRepository {
    pool: sqlx::PgPool,
}

impl SqlDateMemosRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// 사용자의 메모를 날짜 오름차순으로 돌린다.
    pub async fn list(&self, user_id: &str) -> Result<Vec<DateMemo>, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let rows = sqlx::query_as!(
            DateMemoRow,
            r#"SELECT id, user_id, memo_date, text, created_at
               FROM date_memos WHERE user_id = $1 ORDER BY memo_date"#,
            uid
        )
        .fetch_all(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(rows.into_iter().map(DateMemoRow::into_schema).collect())
    }

    /// 날짜 메모 한 건을 찾는다. 없으면 `Ok(None)`이다.
    pub async fn get(
        &self,
        user_id: &str,
        memo_date: &str,
    ) -> Result<Option<DateMemo>, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let row = sqlx::query_as!(
            DateMemoRow,
            r#"SELECT id, user_id, memo_date, text, created_at
               FROM date_memos WHERE user_id = $1 AND memo_date = $2"#,
            uid,
            memo_date
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.map(DateMemoRow::into_schema))
    }

    /// 날짜 메모를 넣거나 덮어쓴다. 한 문장으로 원자 처리하므로 별도 트랜잭션이 필요 없다.
    /// Python은 먼저 찾아보고 없으면 넣고 있으면 본문만 고치는데, 결과는 같다.
    pub async fn upsert(&self, memo: DateMemo) -> Result<DateMemo, crate::db::RepoError> {
        let uid = parse_user_id(&memo.user_id);
        let row = sqlx::query_as!(
            DateMemoRow,
            r#"INSERT INTO date_memos (user_id, memo_date, text) VALUES ($1, $2, $3)
               ON CONFLICT (user_id, memo_date) DO UPDATE SET text = EXCLUDED.text
               RETURNING id, user_id, memo_date, text, created_at"#,
            uid,
            memo.memo_date,
            memo.text
        )
        .fetch_one(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.into_schema())
    }

    /// 날짜 메모를 지운다. 없었으면 `Ok(false)`이다.
    pub async fn delete(
        &self,
        user_id: &str,
        memo_date: &str,
    ) -> Result<bool, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let done = sqlx::query!(
            r#"DELETE FROM date_memos WHERE user_id = $1 AND memo_date = $2"#,
            uid,
            memo_date
        )
        .execute(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() > 0)
    }

    /// 사용자의 메모를 모두 지우고 지운 개수를 돌린다.
    pub async fn delete_all(&self, user_id: &str) -> Result<i64, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let done = sqlx::query!(r#"DELETE FROM date_memos WHERE user_id = $1"#, uid)
            .execute(&self.pool)
            .await
            .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() as i64)
    }
}

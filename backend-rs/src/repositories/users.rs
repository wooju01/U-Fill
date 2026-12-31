//! 사용자 저장소. Python `repositories/users.py`의 Rust 대응이다.
//!
//! `UsersRepository`(Protocol 그대로) + `InMemoryUsersRepository` +
//! `SqlUsersRepository`를 둔다. Sql은 async라 트레이트 대신 같은 이름의
//! 고유 메서드를 두며, 못 찾음은 `Ok(None)`·`Ok(false)`로 돌린다.
//! 오류 변환은 `crate::db::RepoError: From<sqlx::Error>`를 가정한다.

use crate::schemas::auth::User;

/// 사용자 저장소 인터페이스. Python `UsersRepository` 그대로다.
pub trait UsersRepository {
    fn get_by_id(&self, user_id: i64) -> Option<User>;
    fn get_by_login_id(&self, login_id: &str) -> Option<User>;
    fn add(&mut self, user: User) -> User;
    fn delete(&mut self, user_id: i64) -> bool;
    fn next_id(&self) -> i64;
    /// 승인 상태를 바꾼다. 없으면 `false`다.
    fn set_status(&mut self, user_id: i64, status: &str) -> bool;
    /// 관리자 플래그를 바꾼다. 없으면 `false`다.
    fn set_admin(&mut self, user_id: i64, is_admin: bool) -> bool;
    /// 상태별 목록 (관리자 대기 목록용).
    fn list_by_status(&self, status: &str) -> Vec<User>;
}

/// mock 저장소. 서버를 재시작하면 초기화된다.
#[derive(Debug, Default)]
pub struct InMemoryUsersRepository {
    items: Vec<User>,
}

impl InMemoryUsersRepository {
    /// 빈 저장소를 만든다.
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    /// 씨앗 목록으로 시작한다 (`seed or []`와 같다).
    pub fn with_seed(seed: Vec<User>) -> Self {
        Self { items: seed }
    }
}

impl UsersRepository for InMemoryUsersRepository {
    fn get_by_id(&self, user_id: i64) -> Option<User> {
        self.items.iter().find(|u| u.id == user_id).cloned()
    }

    fn get_by_login_id(&self, login_id: &str) -> Option<User> {
        self.items.iter().find(|u| u.login_id == login_id).cloned()
    }

    fn add(&mut self, user: User) -> User {
        self.items.push(user.clone());
        user
    }

    fn delete(&mut self, user_id: i64) -> bool {
        if let Some(pos) = self.items.iter().position(|u| u.id == user_id) {
            self.items.remove(pos);
            return true;
        }
        false
    }

    fn next_id(&self) -> i64 {
        self.items.iter().map(|u| u.id).max().unwrap_or(0) + 1
    }

    fn set_status(&mut self, user_id: i64, status: &str) -> bool {
        if let Some(u) = self.items.iter_mut().find(|u| u.id == user_id) {
            u.status = status.to_string();
            return true;
        }
        false
    }

    fn list_by_status(&self, status: &str) -> Vec<User> {
        self.items
            .iter()
            .filter(|u| u.status == status)
            .cloned()
            .collect()
    }

    fn set_admin(&mut self, user_id: i64, is_admin: bool) -> bool {
        if let Some(u) = self.items.iter_mut().find(|u| u.id == user_id) {
            u.is_admin = is_admin;
            return true;
        }
        false
    }
}

/// DB 행을 서비스용 모델로 옮기기 위한 중간 행 (`users` 테이블 모양).
struct UserRow {
    id: i32,
    login_id: String,
    password_hash: String,
    nickname: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
    status: String,
    is_admin: bool,
}

impl UserRow {
    /// 행을 스키마로 바꾼다.
    fn into_schema(self) -> User {
        User {
            id: self.id as i64,
            login_id: self.login_id,
            password_hash: self.password_hash,
            nickname: self.nickname,
            created_at: self.created_at,
            status: self.status,
            is_admin: self.is_admin,
        }
    }
}

/// `users` 테이블 저장소. id는 DB 자동 번호를 쓰고, 서비스가 준 id는 무시한다.
pub struct SqlUsersRepository {
    pool: sqlx::PgPool,
}

impl SqlUsersRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// id로 한 건을 찾는다. 없으면 `Ok(None)`이다.
    pub async fn get_by_id(&self, user_id: i64) -> Result<Option<User>, crate::db::RepoError> {
        let row = sqlx::query_as!(
            UserRow,
            r#"SELECT id, login_id, password_hash, nickname, created_at, status, is_admin AS "is_admin: bool" FROM users WHERE id = $1"#,
            user_id as i32
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.map(UserRow::into_schema))
    }

    /// 로그인 id로 한 건을 찾는다. 없으면 `Ok(None)`이다.
    pub async fn get_by_login_id(
        &self,
        login_id: &str,
    ) -> Result<Option<User>, crate::db::RepoError> {
        let row = sqlx::query_as!(
            UserRow,
            r#"SELECT id, login_id, password_hash, nickname, created_at, status, is_admin AS "is_admin: bool" FROM users WHERE login_id = $1"#,
            login_id
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.map(UserRow::into_schema))
    }

    /// 한 건을 넣는다. id는 DB 자동 번호를 쓴다.
    pub async fn add(&self, user: User) -> Result<User, crate::db::RepoError> {
        let row = sqlx::query_as!(
            UserRow,
            r#"INSERT INTO users (login_id, password_hash, nickname)
               VALUES ($1, $2, $3)
               RETURNING id, login_id, password_hash, nickname, created_at, status, is_admin AS "is_admin: bool""#,
            user.login_id,
            user.password_hash,
            user.nickname
        )
        .fetch_one(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.into_schema())
    }

    /// 한 건을 지운다. 없었으면 `Ok(false)`이다.
    pub async fn delete(&self, user_id: i64) -> Result<bool, crate::db::RepoError> {
        let done = sqlx::query!(r#"DELETE FROM users WHERE id = $1"#, user_id as i32)
            .execute(&self.pool)
            .await
            .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() > 0)
    }

    /// 다음 id 자리표시자다. SQL 추가는 DB 자동 번호를 쓰므로 서비스가 id를 미리 붙일 때만 쓴다.
    pub async fn next_id(&self) -> Result<i64, crate::db::RepoError> {
        let row = sqlx::query!(r#"SELECT COALESCE(MAX(id), 0) + 1 AS "next_id!" FROM users"#)
            .fetch_one(&self.pool)
            .await
            .map_err(crate::db::RepoError::from)?;
        Ok(row.next_id as i64)
    }

    /// 승인 상태를 바꾼다. 없으면 `Ok(false)`다.
    pub async fn set_status(
        &self,
        user_id: i64,
        status: &str,
    ) -> Result<bool, crate::db::RepoError> {
        let done = sqlx::query!(
            r#"UPDATE users SET status = $2 WHERE id = $1"#,
            user_id as i32,
            status
        )
        .execute(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() > 0)
    }

    /// 관리자 플래그를 바꾼다. 없으면 `Ok(false)`다.
    pub async fn set_admin(
        &self,
        user_id: i64,
        is_admin: bool,
    ) -> Result<bool, crate::db::RepoError> {
        let done = sqlx::query!(
            r#"UPDATE users SET is_admin = $2 WHERE id = $1"#,
            user_id as i32,
            is_admin
        )
        .execute(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() > 0)
    }

    /// 상태별 목록 (관리자 대기 목록용).
    pub async fn list_by_status(&self, status: &str) -> Result<Vec<User>, crate::db::RepoError> {
        let rows = sqlx::query_as!(
            UserRow,
            r#"SELECT id, login_id, password_hash, nickname, created_at, status, is_admin AS "is_admin: bool" FROM users WHERE status = $1 ORDER BY id"#,
            status
        )
        .fetch_all(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(rows.into_iter().map(UserRow::into_schema).collect())
    }
}

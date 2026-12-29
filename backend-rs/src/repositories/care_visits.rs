//! 진료(기본진료정보) 저장소. Python `repositories/care_visits.py`의 Rust 대응이다.
//!
//! `CareVisitsRepository`(Protocol 그대로) + `InMemoryCareVisitsRepository` +
//! `SqlCareVisitsRepository`를 둔다. Sql은 async라 트레이트 대신 같은 이름의
//! 고유 메서드를 두며, 못 찾음은 `Ok(None)`·`Ok(false)`로 돌린다.
//! 오류 변환은 `crate::db::RepoError: From<sqlx::Error>`를 가정한다.
//!
//! // TX: 가져오기·회원 탈퇴·동의 철회처럼 여러 저장소를 함께 바꾸는 묶음은
//! // services 단계에서 pool.begin()으로 묶는다.

use chrono::{DateTime, Utc};

use crate::schemas::care_visits::CareVisit;

/// 진료 저장소 인터페이스. Python `CareVisitsRepository` 그대로다.
pub trait CareVisitsRepository {
    fn list(&self, user_id: &str) -> Vec<CareVisit>;
    fn add(&mut self, visit: CareVisit) -> CareVisit;
    fn get(&self, user_id: &str, visit_id: i64) -> Option<CareVisit>;
    fn update(&mut self, visit: CareVisit) -> CareVisit;
    fn delete(&mut self, user_id: &str, visit_id: i64) -> bool;
    fn delete_by_date(&mut self, user_id: &str, visit_date: &str) -> i64;
    fn delete_all(&mut self, user_id: &str) -> i64;
    fn next_id(&self) -> i64;
}

/// mock 저장소. 서버를 재시작하면 초기화된다.
#[derive(Debug, Default)]
pub struct InMemoryCareVisitsRepository {
    items: Vec<CareVisit>,
}

impl InMemoryCareVisitsRepository {
    /// 빈 저장소를 만든다.
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    /// 씨앗 목록으로 시작한다 (`seed or []`와 같다).
    pub fn with_seed(seed: Vec<CareVisit>) -> Self {
        Self { items: seed }
    }
}

impl CareVisitsRepository for InMemoryCareVisitsRepository {
    fn list(&self, user_id: &str) -> Vec<CareVisit> {
        self.items
            .iter()
            .filter(|v| v.user_id == user_id)
            .cloned()
            .collect()
    }

    fn add(&mut self, visit: CareVisit) -> CareVisit {
        self.items.push(visit.clone());
        visit
    }

    fn get(&self, user_id: &str, visit_id: i64) -> Option<CareVisit> {
        self.items
            .iter()
            .find(|v| v.id == visit_id && v.user_id == user_id)
            .cloned()
    }

    fn update(&mut self, visit: CareVisit) -> CareVisit {
        // 못 찾으면 그대로 돌린다 (Python과 같다).
        if let Some(pos) = self
            .items
            .iter()
            .position(|v| v.id == visit.id && v.user_id == visit.user_id)
        {
            self.items[pos] = visit.clone();
        }
        visit
    }

    fn delete(&mut self, user_id: &str, visit_id: i64) -> bool {
        if let Some(pos) = self
            .items
            .iter()
            .position(|v| v.id == visit_id && v.user_id == user_id)
        {
            self.items.remove(pos);
            return true;
        }
        false
    }

    fn delete_by_date(&mut self, user_id: &str, visit_date: &str) -> i64 {
        let before = self.items.len();
        self.items
            .retain(|v| !(v.user_id == user_id && v.visit_date == visit_date));
        (before - self.items.len()) as i64
    }

    fn delete_all(&mut self, user_id: &str) -> i64 {
        let before = self.items.len();
        self.items.retain(|v| v.user_id != user_id);
        (before - self.items.len()) as i64
    }

    fn next_id(&self) -> i64 {
        self.items.iter().map(|v| v.id).max().unwrap_or(0) + 1
    }
}

/// DB 행 모양 (`care_visits` 테이블). user_id는 DB에서 숫자다.
struct CareVisitRow {
    id: i32,
    user_id: i32,
    visit_date: Option<String>,
    institution: Option<String>,
    department: Option<String>,
    visit_type: Option<String>,
    disease_code: Option<String>,
    disease_name: Option<String>,
    visit_days: Option<String>,
    total_cost: Option<String>,
    benefit_amount: Option<String>,
    self_cost: Option<String>,
    row_hash: Option<String>,
    created_at: DateTime<Utc>,
}

impl CareVisitRow {
    /// 행을 스키마로 바꾼다. user_id 숫자는 글자로, NULL 글자는 빈 글자로 둔다.
    fn into_schema(self) -> CareVisit {
        CareVisit {
            id: self.id as i64,
            user_id: self.user_id.to_string(),
            visit_date: self.visit_date.unwrap_or_default(),
            institution: self.institution.unwrap_or_default(),
            department: self.department.unwrap_or_default(),
            visit_type: self.visit_type.unwrap_or_default(),
            disease_code: self.disease_code.unwrap_or_default(),
            disease_name: self.disease_name.unwrap_or_default(),
            visit_days: self.visit_days.unwrap_or_default(),
            total_cost: self.total_cost.unwrap_or_default(),
            benefit_amount: self.benefit_amount.unwrap_or_default(),
            self_cost: self.self_cost.unwrap_or_default(),
            row_hash: self.row_hash,
            created_at: self.created_at,
        }
    }
}

/// 글자 user_id를 숫자 id로 바꾼다. 서비스는 항상 숫자 글자를 넘기므로,
/// 잘못된 값은 0으로 바꿔 못 찾음으로 처리한다 (DB `CHECK (user_id > 0)`).
fn parse_user_id(user_id: &str) -> i32 {
    user_id.parse::<i32>().unwrap_or(0)
}

/// `care_visits` 테이블 저장소. id는 DB 자동 번호를 쓰고, 서비스가 준 id는 무시한다.
pub struct SqlCareVisitsRepository {
    pool: sqlx::PgPool,
}

impl SqlCareVisitsRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// 사용자의 진료를 id 오름차순으로 돌린다.
    pub async fn list(&self, user_id: &str) -> Result<Vec<CareVisit>, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let rows = sqlx::query_as!(
            CareVisitRow,
            r#"SELECT id, user_id, visit_date, institution, department, visit_type,
                      disease_code, disease_name, visit_days, total_cost,
                      benefit_amount, self_cost, row_hash, created_at
               FROM care_visits WHERE user_id = $1 ORDER BY id"#,
            uid
        )
        .fetch_all(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(rows.into_iter().map(CareVisitRow::into_schema).collect())
    }

    /// 한 건을 넣는다. id는 DB 자동 번호를 쓴다.
    pub async fn add(&self, visit: CareVisit) -> Result<CareVisit, crate::db::RepoError> {
        let uid = parse_user_id(&visit.user_id);
        let row = sqlx::query_as!(
            CareVisitRow,
            r#"INSERT INTO care_visits
                 (user_id, visit_date, institution, department, visit_type,
                  disease_code, disease_name, visit_days, total_cost,
                  benefit_amount, self_cost, row_hash)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
               RETURNING id, user_id, visit_date, institution, department, visit_type,
                         disease_code, disease_name, visit_days, total_cost,
                         benefit_amount, self_cost, row_hash, created_at"#,
            uid,
            visit.visit_date,
            visit.institution,
            visit.department,
            visit.visit_type,
            visit.disease_code,
            visit.disease_name,
            visit.visit_days,
            visit.total_cost,
            visit.benefit_amount,
            visit.self_cost,
            visit.row_hash
        )
        .fetch_one(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.into_schema())
    }

    /// 다음 id 자리표시자다. SQL 추가는 DB 자동 번호를 쓰므로 서비스가 id를 미리 붙일 때만 쓴다.
    pub async fn next_id(&self) -> Result<i64, crate::db::RepoError> {
        let row = sqlx::query!(r#"SELECT COALESCE(MAX(id), 0) + 1 AS "next_id!" FROM care_visits"#)
            .fetch_one(&self.pool)
            .await
            .map_err(crate::db::RepoError::from)?;
        Ok(row.next_id as i64)
    }

    /// 한 건을 찾는다. 없으면 `Ok(None)`이다.
    pub async fn get(
        &self,
        user_id: &str,
        visit_id: i64,
    ) -> Result<Option<CareVisit>, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let row = sqlx::query_as!(
            CareVisitRow,
            r#"SELECT id, user_id, visit_date, institution, department, visit_type,
                      disease_code, disease_name, visit_days, total_cost,
                      benefit_amount, self_cost, row_hash, created_at
               FROM care_visits WHERE user_id = $1 AND id = $2"#,
            uid,
            visit_id as i32
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.map(CareVisitRow::into_schema))
    }

    /// 한 건을 고친다. Python과 같은 칸을 덮는다.
    /// 행이 없으면 `RowNotFound` 오류를 돌린다 (Python은 그 자리에서 AttributeError가 난다).
    pub async fn update(&self, visit: CareVisit) -> Result<CareVisit, crate::db::RepoError> {
        let uid = parse_user_id(&visit.user_id);
        let row = sqlx::query_as!(
            CareVisitRow,
            r#"UPDATE care_visits
               SET visit_date = $3, institution = $4, department = $5, visit_type = $6,
                   disease_code = $7, disease_name = $8, visit_days = $9, total_cost = $10,
                   benefit_amount = $11, self_cost = $12, row_hash = $13
               WHERE user_id = $1 AND id = $2
               RETURNING id, user_id, visit_date, institution, department, visit_type,
                         disease_code, disease_name, visit_days, total_cost,
                         benefit_amount, self_cost, row_hash, created_at"#,
            uid,
            visit.id as i32,
            visit.visit_date,
            visit.institution,
            visit.department,
            visit.visit_type,
            visit.disease_code,
            visit.disease_name,
            visit.visit_days,
            visit.total_cost,
            visit.benefit_amount,
            visit.self_cost,
            visit.row_hash
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        match row {
            Some(row) => Ok(row.into_schema()),
            None => Err(crate::db::RepoError::from(sqlx::Error::RowNotFound)),
        }
    }

    /// 한 건을 지운다. 없었으면 `Ok(false)`이다.
    pub async fn delete(&self, user_id: &str, visit_id: i64) -> Result<bool, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let done = sqlx::query!(
            r#"DELETE FROM care_visits WHERE user_id = $1 AND id = $2"#,
            uid,
            visit_id as i32
        )
        .execute(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() > 0)
    }

    /// 진찰일자가 같은 진료를 모두 지우고 지운 개수를 돌린다.
    pub async fn delete_by_date(
        &self,
        user_id: &str,
        visit_date: &str,
    ) -> Result<i64, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let done = sqlx::query!(
            r#"DELETE FROM care_visits WHERE user_id = $1 AND visit_date = $2"#,
            uid,
            visit_date
        )
        .execute(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() as i64)
    }

    /// 사용자의 진료를 모두 지우고 지운 개수를 돌린다.
    pub async fn delete_all(&self, user_id: &str) -> Result<i64, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let done = sqlx::query!(r#"DELETE FROM care_visits WHERE user_id = $1"#, uid)
            .execute(&self.pool)
            .await
            .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() as i64)
    }
}

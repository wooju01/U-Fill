//! F01 복약 목록 저장소. Python `repositories/medications.py`의 Rust 대응이다.
//!
//! `MedicationsRepository`(Protocol 그대로) + `InMemoryMedicationsRepository` +
//! `SqlMedicationsRepository`를 둔다. Sql은 async라 트레이트 대신 같은 이름의
//! 고유 메서드를 두며, 못 찾음은 `Ok(None)`·`Ok(false)`로 돌린다.
//! 오류 변환은 `crate::db::RepoError: From<sqlx::Error>`를 가정한다.
//!
//! // TX: 가져오기·회원 탈퇴·동의 철회처럼 여러 저장소를 함께 바꾸는 묶음은
//! // services 단계에서 pool.begin()으로 묶는다.

use chrono::{DateTime, Utc};

use crate::schemas::medications::Medication;

/// 복약 목록 저장소 인터페이스. Python `MedicationsRepository` 그대로다.
pub trait MedicationsRepository {
    fn list(&self, user_id: &str) -> Vec<Medication>;
    fn add(&mut self, med: Medication) -> Medication;
    fn get(&self, user_id: &str, med_id: i64) -> Option<Medication>;
    fn update(&mut self, med: Medication) -> Medication;
    fn delete(&mut self, user_id: &str, med_id: i64) -> bool;
    fn delete_by_date(&mut self, user_id: &str, dispense_date: &str) -> i64;
    fn delete_all(&mut self, user_id: &str) -> i64;
    fn next_id(&self) -> i64;
}

/// mock 저장소. 서버를 재시작하면 초기화된다.
#[derive(Debug, Default)]
pub struct InMemoryMedicationsRepository {
    items: Vec<Medication>,
}

impl InMemoryMedicationsRepository {
    /// 빈 저장소를 만든다.
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    /// 씨앗 목록으로 시작한다 (`seed or []`와 같다).
    pub fn with_seed(seed: Vec<Medication>) -> Self {
        Self { items: seed }
    }
}

impl MedicationsRepository for InMemoryMedicationsRepository {
    fn list(&self, user_id: &str) -> Vec<Medication> {
        self.items
            .iter()
            .filter(|m| m.user_id == user_id)
            .cloned()
            .collect()
    }

    fn add(&mut self, med: Medication) -> Medication {
        self.items.push(med.clone());
        med
    }

    fn get(&self, user_id: &str, med_id: i64) -> Option<Medication> {
        self.items
            .iter()
            .find(|m| m.id == med_id && m.user_id == user_id)
            .cloned()
    }

    fn update(&mut self, med: Medication) -> Medication {
        // 못 찾으면 그대로 돌린다 (Python과 같다).
        if let Some(pos) = self
            .items
            .iter()
            .position(|m| m.id == med.id && m.user_id == med.user_id)
        {
            self.items[pos] = med.clone();
        }
        med
    }

    fn delete(&mut self, user_id: &str, med_id: i64) -> bool {
        if let Some(pos) = self
            .items
            .iter()
            .position(|m| m.id == med_id && m.user_id == user_id)
        {
            self.items.remove(pos);
            return true;
        }
        false
    }

    fn delete_by_date(&mut self, user_id: &str, dispense_date: &str) -> i64 {
        let before = self.items.len();
        self.items
            .retain(|m| !(m.user_id == user_id && m.dispense_date == dispense_date));
        (before - self.items.len()) as i64
    }

    fn delete_all(&mut self, user_id: &str) -> i64 {
        let before = self.items.len();
        self.items.retain(|m| m.user_id != user_id);
        (before - self.items.len()) as i64
    }

    fn next_id(&self) -> i64 {
        self.items.iter().map(|m| m.id).max().unwrap_or(0) + 1
    }
}

/// DB 행 모양 (`medications` 테이블). user_id는 DB에서 숫자다.
struct MedicationRow {
    id: i32,
    user_id: i32,
    drug_id: Option<i32>,
    origin: Option<String>,
    drug_name: Option<String>,
    time_slots: Vec<String>,
    memo: Option<String>,
    dispense_date: Option<String>,
    prescriber: Option<String>,
    dispenser: Option<String>,
    product_name: Option<String>,
    efficacy_class: Option<String>,
    ingredient_text: Option<String>,
    item_code: Option<String>,
    unit: Option<String>,
    dose_once: Option<String>,
    doses_daily: Option<String>,
    days_total: Option<String>,
    row_hash: Option<String>,
    created_at: DateTime<Utc>,
}

impl MedicationRow {
    /// 행을 스키마로 바꾼다. user_id 숫자는 글자로, NULL 글자는 빈 글자로 둔다.
    fn into_schema(self) -> Medication {
        Medication {
            id: self.id as i64,
            user_id: self.user_id.to_string(),
            drug_id: self.drug_id.map(|v| v as i64),
            origin: self.origin.unwrap_or_default(),
            drug_name: self.drug_name.unwrap_or_default(),
            time_slots: self.time_slots,
            memo: self.memo,
            dispense_date: self.dispense_date.unwrap_or_default(),
            prescriber: self.prescriber.unwrap_or_default(),
            dispenser: self.dispenser.unwrap_or_default(),
            product_name: self.product_name.unwrap_or_default(),
            efficacy_class: self.efficacy_class.unwrap_or_default(),
            ingredient_text: self.ingredient_text.unwrap_or_default(),
            item_code: self.item_code.unwrap_or_default(),
            unit: self.unit.unwrap_or_default(),
            dose_once: self.dose_once.unwrap_or_default(),
            doses_daily: self.doses_daily.unwrap_or_default(),
            days_total: self.days_total.unwrap_or_default(),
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

/// `medications` 테이블 저장소. id는 DB 자동 번호를 쓰고, 서비스가 준 id는 무시한다.
pub struct SqlMedicationsRepository {
    pool: sqlx::PgPool,
}

impl SqlMedicationsRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// 사용자의 복약을 id 오름차순으로 돌린다.
    pub async fn list(&self, user_id: &str) -> Result<Vec<Medication>, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let rows = sqlx::query_as!(
            MedicationRow,
            r#"SELECT id, user_id, drug_id, origin, drug_name, time_slots AS "time_slots!",
                      memo, dispense_date, prescriber, dispenser, product_name,
                      efficacy_class, ingredient_text, item_code, unit,
                      dose_once, doses_daily, days_total, row_hash, created_at
               FROM medications WHERE user_id = $1 ORDER BY id"#,
            uid
        )
        .fetch_all(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(rows.into_iter().map(MedicationRow::into_schema).collect())
    }

    /// 한 건을 넣는다. id는 DB 자동 번호를 쓴다.
    pub async fn add(&self, med: Medication) -> Result<Medication, crate::db::RepoError> {
        let uid = parse_user_id(&med.user_id);
        let row = sqlx::query_as!(
            MedicationRow,
            r#"INSERT INTO medications
                 (user_id, drug_id, origin, drug_name, time_slots, memo, dispense_date,
                  prescriber, dispenser, product_name, efficacy_class, ingredient_text,
                  item_code, unit, dose_once, doses_daily, days_total, row_hash)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)
               RETURNING id, user_id, drug_id, origin, drug_name,
                         time_slots AS "time_slots!",
                         memo, dispense_date, prescriber, dispenser, product_name,
                         efficacy_class, ingredient_text, item_code, unit,
                         dose_once, doses_daily, days_total, row_hash, created_at"#,
            uid,
            med.drug_id.map(|v| v as i32),
            med.origin,
            med.drug_name,
            med.time_slots.as_slice(),
            med.memo,
            med.dispense_date,
            med.prescriber,
            med.dispenser,
            med.product_name,
            med.efficacy_class,
            med.ingredient_text,
            med.item_code,
            med.unit,
            med.dose_once,
            med.doses_daily,
            med.days_total,
            med.row_hash
        )
        .fetch_one(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.into_schema())
    }

    /// 다음 id 자리표시자다. SQL 추가는 DB 자동 번호를 쓰므로 서비스가 id를 미리 붙일 때만 쓴다.
    pub async fn next_id(&self) -> Result<i64, crate::db::RepoError> {
        let row = sqlx::query!(r#"SELECT COALESCE(MAX(id), 0) + 1 AS "next_id!" FROM medications"#)
            .fetch_one(&self.pool)
            .await
            .map_err(crate::db::RepoError::from)?;
        Ok(row.next_id as i64)
    }

    /// 한 건을 찾는다. 없으면 `Ok(None)`이다.
    pub async fn get(
        &self,
        user_id: &str,
        med_id: i64,
    ) -> Result<Option<Medication>, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let row = sqlx::query_as!(
            MedicationRow,
            r#"SELECT id, user_id, drug_id, origin, drug_name, time_slots AS "time_slots!",
                      memo, dispense_date, prescriber, dispenser, product_name,
                      efficacy_class, ingredient_text, item_code, unit,
                      dose_once, doses_daily, days_total, row_hash, created_at
               FROM medications WHERE user_id = $1 AND id = $2"#,
            uid,
            med_id as i32
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(row.map(MedicationRow::into_schema))
    }

    /// 한 건을 고친다. 가져오기 원본·해시는 손대지 않고 편집 가능한 칸만 덮는다 (Python과 같다).
    /// 행이 없으면 `RowNotFound` 오류를 돌린다 (Python은 그 자리에서 AttributeError가 난다).
    pub async fn update(&self, med: Medication) -> Result<Medication, crate::db::RepoError> {
        let uid = parse_user_id(&med.user_id);
        let row = sqlx::query_as!(
            MedicationRow,
            r#"UPDATE medications
               SET drug_id = $3, drug_name = $4, product_name = $5, time_slots = $6,
                   memo = $7, dispense_date = $8, days_total = $9
               WHERE user_id = $1 AND id = $2
               RETURNING id, user_id, drug_id, origin, drug_name,
                         time_slots AS "time_slots!",
                         memo, dispense_date, prescriber, dispenser, product_name,
                         efficacy_class, ingredient_text, item_code, unit,
                         dose_once, doses_daily, days_total, row_hash, created_at"#,
            uid,
            med.id as i32,
            med.drug_id.map(|v| v as i32),
            med.drug_name,
            med.product_name,
            med.time_slots.as_slice(),
            med.memo,
            med.dispense_date,
            med.days_total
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
    pub async fn delete(&self, user_id: &str, med_id: i64) -> Result<bool, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let done = sqlx::query!(
            r#"DELETE FROM medications WHERE user_id = $1 AND id = $2"#,
            uid,
            med_id as i32
        )
        .execute(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() > 0)
    }

    /// 조제일자가 같은 복약을 모두 지우고 지운 개수를 돌린다.
    pub async fn delete_by_date(
        &self,
        user_id: &str,
        dispense_date: &str,
    ) -> Result<i64, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let done = sqlx::query!(
            r#"DELETE FROM medications WHERE user_id = $1 AND dispense_date = $2"#,
            uid,
            dispense_date
        )
        .execute(&self.pool)
        .await
        .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() as i64)
    }

    /// 사용자의 복약을 모두 지우고 지운 개수를 돌린다.
    pub async fn delete_all(&self, user_id: &str) -> Result<i64, crate::db::RepoError> {
        let uid = parse_user_id(user_id);
        let done = sqlx::query!(r#"DELETE FROM medications WHERE user_id = $1"#, uid)
            .execute(&self.pool)
            .await
            .map_err(crate::db::RepoError::from)?;
        Ok(done.rows_affected() as i64)
    }
}

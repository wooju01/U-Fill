//! 낱알식별 정보 저장소 (`pill_identities`).
//! Python `repositories/pill_identities.py`의 Rust 대응이다.
//!
//! 각인으로 찾을 때 SQL은 pg_trgm 유사도(비슷한 글자도)와 포함 관계로 후보를 고르고,
//! 점수는 코드가 다시 매긴다.
//!
//! `PillIdentitiesRepository`(Protocol 그대로) + `InMemoryPillIdentitiesRepository` +
//! `SqlPillIdentitiesRepository`를 둔다. Sql은 async라 트레이트 대신 같은 이름의
//! 고유 메서드를 두며, 못 찾음은 `Ok(None)`·빈 목록으로 돌린다.
//! 오류 변환은 `crate::db::RepoError: From<sqlx::Error>`를 가정한다.

use std::collections::HashMap;
use std::sync::Mutex;

use chrono::{DateTime, Utc};

use crate::db::RepoError;
use crate::rules::pill_match;
use crate::schemas::pill::PillIdentity;

/// 각인으로 찾을 때 이만큼 닮았으면 후보 (pg_trgm similarity).
pub const TRGM_MIN: f64 = 0.3;
/// 한 번에 가져올 후보 수 (점수는 코드가 다시 매긴다).
pub const CANDIDATE_LIMIT: i64 = 100;

/// 낱알식별 정보 인터페이스. Python `PillIdentitiesRepository` 그대로다.
pub trait PillIdentitiesRepository {
    fn upsert_many(&self, pills: Vec<PillIdentity>) -> i64;
    fn find_by_imprint(&self, keys: &[String], limit: i64) -> Vec<PillIdentity>;
    fn find_by_look(&self, shapes: &[String], colors: &[String], limit: i64) -> Vec<PillIdentity>;
    fn count(&self) -> i64;
    fn count_containing(&self, key: &str) -> i64;
    fn last_refresh(&self) -> Option<DateTime<Utc>>;
    fn record_refresh(&self, total: i64);
}

/// mock 저장소. 서버를 다시 켜면 비워진다.
#[derive(Debug, Default)]
pub struct InMemoryPillIdentitiesRepository {
    inner: Mutex<InMemoryPills>,
}

#[derive(Debug, Default)]
struct InMemoryPills {
    items: HashMap<String, PillIdentity>,
    refreshed: Option<DateTime<Utc>>,
}

impl InMemoryPillIdentitiesRepository {
    /// 빈 저장소를 만든다.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(InMemoryPills::default()),
        }
    }

    /// 씨앗 목록으로 시작한다 (`seed or None` 자리).
    pub fn with_seed(seed: Vec<PillIdentity>) -> Self {
        let repo = Self::new();
        {
            let mut inner = repo.inner.lock().expect("잠금 오류");
            for p in seed {
                inner.items.insert(p.item_seq.clone(), p);
            }
        }
        repo
    }
}

/// 메모리 구현의 닮은 정도: 포함되면 1, 아니면 글자 비교.
fn near(key: &str, side: &str) -> f64 {
    if key.contains(side) || side.contains(key) {
        1.0
    } else {
        pill_match::similarity(key, side)
    }
}

/// 각인 키들로 점수를 매긴다. 양쪽이 모두 비면 0이다.
fn best_score(keys: &[String], front_key: &str, back_key: &str) -> f64 {
    keys.iter()
        .flat_map(|k| [front_key, back_key].into_iter().map(move |s| (k, s)))
        .filter(|(_, s)| !s.is_empty())
        .map(|(k, s)| near(k, s))
        .fold(0.0, f64::max)
}

impl PillIdentitiesRepository for InMemoryPillIdentitiesRepository {
    /// 품목일련번호가 같으면 덮어쓴다 (식약처가 바꾼 값을 따라감).
    fn upsert_many(&self, pills: Vec<PillIdentity>) -> i64 {
        let mut inner = self.inner.lock().expect("잠금 오류");
        let count = pills.len() as i64;
        for p in pills {
            inner.items.insert(p.item_seq.clone(), p);
        }
        count
    }

    fn find_by_imprint(&self, keys: &[String], limit: i64) -> Vec<PillIdentity> {
        let inner = self.inner.lock().expect("잠금 오류");
        let mut scored: Vec<(f64, &PillIdentity)> = inner
            .items
            .values()
            .map(|p| {
                let score = best_score(
                    keys,
                    &pill_match::imprint_key(&p.print_front),
                    &pill_match::imprint_key(&p.print_back),
                );
                (score, p)
            })
            .collect();
        // 동점은 품목일련번호 순 (메모리라 순서가 정해져 재현된다).
        scored.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| a.1.item_seq.cmp(&b.1.item_seq))
        });
        scored
            .into_iter()
            .filter(|(s, _)| *s >= TRGM_MIN)
            .take(limit.max(0) as usize)
            .map(|(_, p)| p.clone())
            .collect()
    }

    fn find_by_look(&self, shapes: &[String], colors: &[String], limit: i64) -> Vec<PillIdentity> {
        let inner = self.inner.lock().expect("잠금 오류");
        let mut rows: Vec<PillIdentity> = inner
            .items
            .values()
            .filter(|p| {
                (shapes.is_empty() || shapes.iter().any(|s| s == &p.drug_shape))
                    && (colors.is_empty()
                        || colors
                            .iter()
                            .any(|c| pill_match::color_set(&p.color_front).contains(c)))
            })
            .cloned()
            .collect();
        rows.sort_by(|a, b| a.item_seq.cmp(&b.item_seq));
        rows.truncate(limit.max(0) as usize);
        rows
    }

    fn count(&self) -> i64 {
        let inner = self.inner.lock().expect("잠금 오류");
        inner.items.len() as i64
    }

    /// 다듬은 각인(앞면·뒷면)에 key가 그대로 들어 있는 약 수.
    fn count_containing(&self, key: &str) -> i64 {
        if key.is_empty() {
            return 0;
        }
        let inner = self.inner.lock().expect("잠금 오류");
        inner
            .items
            .values()
            .filter(|p| {
                pill_match::imprint_key(&p.print_front).contains(key)
                    || pill_match::imprint_key(&p.print_back).contains(key)
            })
            .count() as i64
    }

    fn last_refresh(&self) -> Option<DateTime<Utc>> {
        let inner = self.inner.lock().expect("잠금 오류");
        inner.refreshed
    }

    fn record_refresh(&self, _total: i64) {
        let mut inner = self.inner.lock().expect("잠금 오류");
        inner.refreshed = Some(Utc::now());
    }
}

/// `pill_identities` 테이블 저장소. `query!`만 쓴다.
pub struct SqlPillIdentitiesRepository {
    pool: sqlx::PgPool,
}

impl SqlPillIdentitiesRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    // 행 → 스키마 변환이라 열 개수만큼 인자를 받는다.
    #[allow(clippy::too_many_arguments)]
    fn to_schema(
        item_seq: String,
        item_name: String,
        entp_name: String,
        print_front: String,
        print_back: String,
        drug_shape: String,
        color_front: String,
        color_back: String,
        line_front: String,
        line_back: String,
        form_name: String,
        chart: String,
        image_url: String,
        etc_otc: String,
        class_name: String,
        change_date: String,
    ) -> PillIdentity {
        PillIdentity {
            item_seq,
            item_name,
            entp_name,
            print_front,
            print_back,
            drug_shape,
            color_front,
            color_back,
            line_front,
            line_back,
            form_name,
            chart,
            image_url,
            etc_otc,
            class_name,
            change_date,
        }
    }

    /// 품목일련번호가 같으면 덮어쓴다 (식약처가 바꾼 값을 따라감).
    pub async fn upsert_many(&self, pills: Vec<PillIdentity>) -> Result<i64, RepoError> {
        if pills.is_empty() {
            return Ok(0);
        }
        let count = pills.len() as i64;
        // 행 개수가 바뀌므로 `unnest` 배열로 한 번에 넣는다.
        let mut item_seqs = Vec::with_capacity(pills.len());
        let mut item_names = Vec::with_capacity(pills.len());
        let mut entp_names = Vec::with_capacity(pills.len());
        let mut print_fronts = Vec::with_capacity(pills.len());
        let mut print_backs = Vec::with_capacity(pills.len());
        let mut print_front_keys = Vec::with_capacity(pills.len());
        let mut print_back_keys = Vec::with_capacity(pills.len());
        let mut drug_shapes = Vec::with_capacity(pills.len());
        let mut color_fronts = Vec::with_capacity(pills.len());
        let mut color_backs = Vec::with_capacity(pills.len());
        let mut line_fronts = Vec::with_capacity(pills.len());
        let mut line_backs = Vec::with_capacity(pills.len());
        let mut form_names = Vec::with_capacity(pills.len());
        let mut charts = Vec::with_capacity(pills.len());
        let mut image_urls = Vec::with_capacity(pills.len());
        let mut etc_otcs = Vec::with_capacity(pills.len());
        let mut class_names = Vec::with_capacity(pills.len());
        let mut change_dates = Vec::with_capacity(pills.len());
        for p in &pills {
            item_seqs.push(p.item_seq.clone());
            item_names.push(p.item_name.clone());
            entp_names.push(p.entp_name.clone());
            print_fronts.push(p.print_front.clone());
            print_backs.push(p.print_back.clone());
            print_front_keys.push(pill_match::imprint_key(&p.print_front));
            print_back_keys.push(pill_match::imprint_key(&p.print_back));
            drug_shapes.push(p.drug_shape.clone());
            color_fronts.push(p.color_front.clone());
            color_backs.push(p.color_back.clone());
            line_fronts.push(p.line_front.clone());
            line_backs.push(p.line_back.clone());
            form_names.push(p.form_name.clone());
            charts.push(p.chart.clone());
            image_urls.push(p.image_url.clone());
            etc_otcs.push(p.etc_otc.clone());
            class_names.push(p.class_name.clone());
            change_dates.push(p.change_date.clone());
        }
        sqlx::query!(
            r#"INSERT INTO pill_identities (item_seq, item_name, entp_name,
                    print_front, print_back, print_front_key, print_back_key,
                    drug_shape, color_front, color_back, line_front, line_back,
                    form_name, chart, image_url, etc_otc, class_name, change_date)
                SELECT * FROM unnest($1::text[], $2::text[], $3::text[], $4::text[], $5::text[],
                    $6::text[], $7::text[], $8::text[], $9::text[], $10::text[], $11::text[],
                    $12::text[], $13::text[], $14::text[], $15::text[], $16::text[],
                    $17::text[], $18::text[])
                ON CONFLICT (item_seq) DO UPDATE SET
                    item_name = EXCLUDED.item_name, entp_name = EXCLUDED.entp_name,
                    print_front = EXCLUDED.print_front, print_back = EXCLUDED.print_back,
                    print_front_key = EXCLUDED.print_front_key,
                    print_back_key = EXCLUDED.print_back_key,
                    drug_shape = EXCLUDED.drug_shape, color_front = EXCLUDED.color_front,
                    color_back = EXCLUDED.color_back, line_front = EXCLUDED.line_front,
                    line_back = EXCLUDED.line_back, form_name = EXCLUDED.form_name,
                    chart = EXCLUDED.chart, image_url = EXCLUDED.image_url,
                    etc_otc = EXCLUDED.etc_otc, class_name = EXCLUDED.class_name,
                    change_date = EXCLUDED.change_date, fetched_at = now()"#,
            item_seqs.as_slice(),
            item_names.as_slice(),
            entp_names.as_slice(),
            print_fronts.as_slice(),
            print_backs.as_slice(),
            print_front_keys.as_slice(),
            print_back_keys.as_slice(),
            drug_shapes.as_slice(),
            color_fronts.as_slice(),
            color_backs.as_slice(),
            line_fronts.as_slice(),
            line_backs.as_slice(),
            form_names.as_slice(),
            charts.as_slice(),
            image_urls.as_slice(),
            etc_otcs.as_slice(),
            class_names.as_slice(),
            change_dates.as_slice()
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(count)
    }

    /// 각인으로 후보를 찾는다. 점수는 코드가 다시 매긴다.
    pub async fn find_by_imprint(
        &self,
        keys: &[String],
        limit: i64,
    ) -> Result<Vec<PillIdentity>, RepoError> {
        let keys: Vec<String> = keys.iter().filter(|k| !k.is_empty()).cloned().collect();
        if keys.is_empty() {
            return Ok(vec![]);
        }
        // 비슷한 글자(pg_trgm) 또는 한쪽이 다른 쪽을 품음 ('YH' ↔ 'YHL').
        // `strpos`는 와일드카드 걱정 없는 `LIKE`와 같다.
        let rows = sqlx::query!(
            r#"SELECT item_seq AS "item_seq: String", item_name AS "item_name: String",
                entp_name AS "entp_name: String", print_front AS "print_front: String",
                print_back AS "print_back: String",
                print_front_key AS "print_front_key: String",
                print_back_key AS "print_back_key: String",
                drug_shape AS "drug_shape: String", color_front AS "color_front: String",
                color_back AS "color_back: String", line_front AS "line_front: String",
                line_back AS "line_back: String", form_name AS "form_name: String",
                chart AS "chart: String", image_url AS "image_url: String",
                etc_otc AS "etc_otc: String", class_name AS "class_name: String",
                change_date AS "change_date: String"
                FROM pill_identities, unnest($1::text[]) AS k(v)
                WHERE similarity(print_front_key, v) >= 0.3 OR similarity(print_back_key, v) >= 0.3
                    OR strpos(print_front_key, v) > 0 OR strpos(print_back_key, v) > 0
                    OR (print_front_key <> '' AND strpos(v, print_front_key) > 0)
                    OR (print_back_key <> '' AND strpos(v, print_back_key) > 0)"#,
            keys.as_slice()
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        // 같은 약은 가장 닮은 점수만 남긴다.
        let mut best: HashMap<String, (f64, PillIdentity)> = HashMap::new();
        for r in rows {
            let pill = Self::to_schema(
                r.item_seq,
                r.item_name,
                r.entp_name,
                r.print_front,
                r.print_back,
                r.drug_shape,
                r.color_front,
                r.color_back,
                r.line_front,
                r.line_back,
                r.form_name,
                r.chart,
                r.image_url,
                r.etc_otc,
                r.class_name,
                r.change_date,
            );
            let score = best_score(
                &keys,
                &pill_match::imprint_key(&pill.print_front),
                &pill_match::imprint_key(&pill.print_back),
            );
            best.entry(pill.item_seq.clone())
                .and_modify(|e| {
                    if score > e.0 {
                        *e = (score, pill.clone());
                    }
                })
                .or_insert((score, pill));
        }
        let mut scored: Vec<(f64, PillIdentity)> = best.into_values().collect();
        scored.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| a.1.item_seq.cmp(&b.1.item_seq))
        });
        Ok(scored
            .into_iter()
            .filter(|(s, _)| *s >= TRGM_MIN)
            .take(limit.max(0) as usize)
            .map(|(_, p)| p)
            .collect())
    }

    /// 모양·색으로 후보를 찾는다.
    pub async fn find_by_look(
        &self,
        shapes: &[String],
        colors: &[String],
        limit: i64,
    ) -> Result<Vec<PillIdentity>, RepoError> {
        // 캡슐이면 타원형·장방형을 함께 본다 (호출하는 쪽에서 넓혀서 준다).
        // 색 칸은 '초록, 투명'처럼 꾸밈 말이 붙어 와서 앞부분으로 견준다.
        // 빈 목록은 조건 없음 (배열이 비면 `array_length`가 NULL).
        let rows = sqlx::query!(
            r#"SELECT item_seq AS "item_seq: String", item_name AS "item_name: String",
                entp_name AS "entp_name: String", print_front AS "print_front: String",
                print_back AS "print_back: String", drug_shape AS "drug_shape: String",
                color_front AS "color_front: String", color_back AS "color_back: String",
                line_front AS "line_front: String", line_back AS "line_back: String",
                form_name AS "form_name: String", chart AS "chart: String",
                image_url AS "image_url: String", etc_otc AS "etc_otc: String",
                class_name AS "class_name: String", change_date AS "change_date: String"
                FROM pill_identities
                WHERE (array_length($1::text[], 1) IS NULL OR drug_shape = ANY($1))
                    AND (array_length($2::text[], 1) IS NULL
                        OR EXISTS (SELECT 1 FROM unnest($2::text[]) AS c(v)
                            WHERE strpos(color_front, v) = 1))
                ORDER BY item_name LIMIT $3"#,
            shapes,
            colors,
            limit.max(0)
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                Self::to_schema(
                    r.item_seq,
                    r.item_name,
                    r.entp_name,
                    r.print_front,
                    r.print_back,
                    r.drug_shape,
                    r.color_front,
                    r.color_back,
                    r.line_front,
                    r.line_back,
                    r.form_name,
                    r.chart,
                    r.image_url,
                    r.etc_otc,
                    r.class_name,
                    r.change_date,
                )
            })
            .collect())
    }

    /// 저장된 건수를 돌린다.
    pub async fn count(&self) -> Result<i64, RepoError> {
        let row = sqlx::query!(r#"SELECT COUNT(*) AS "count!: i64" FROM pill_identities"#)
            .fetch_one(&self.pool)
            .await
            .map_err(RepoError::from)?;
        Ok(row.count)
    }

    /// 다듬은 각인(앞면·뒷면)에 key가 그대로 들어 있는 약 수.
    pub async fn count_containing(&self, key: &str) -> Result<i64, RepoError> {
        if key.is_empty() {
            return Ok(0);
        }
        // 새 쿼리는 동적 쿼리로 쓴다 (`sqlx::query!`는 오프라인 캐시에 없는 새 쿼리에서 깨짐).
        let row = sqlx::query(
            "SELECT COUNT(*) AS c FROM pill_identities WHERE strpos(print_front_key, $1) > 0 OR strpos(print_back_key, $1) > 0",
        )
        .bind(key)
        .fetch_one(&self.pool)
        .await
        .map_err(RepoError::from)?;
        use sqlx::Row;
        Ok(row.try_get::<i64, _>("c").unwrap_or(0))
    }

    /// 마지막으로 전체를 받고 끝낸 시각을 돌린다. 없으면 `Ok(None)`이다.
    pub async fn last_refresh(&self) -> Result<Option<DateTime<Utc>>, RepoError> {
        let row = sqlx::query!(
            r#"SELECT MAX(finished_at) AS "finished_at: chrono::DateTime<chrono::Utc>"
                FROM pill_identity_refreshes"#
        )
        .fetch_one(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(row.finished_at)
    }

    /// 전체 받기를 끝낸 기록을 남긴다.
    pub async fn record_refresh(&self, total: i64) -> Result<(), RepoError> {
        sqlx::query!(
            r#"INSERT INTO pill_identity_refreshes (total) VALUES ($1)"#,
            total as i32
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(())
    }
}

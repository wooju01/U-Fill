//! 검색기 (mock + pgvector 실구현). Python `rag/retriever.py`의 Rust 대응이다.
//!
//! 순서는 ILIKE 정확일치 → pg_trgm `word_similarity ≥ 0.5` → 벡터 코사인(`<=>`)이다.
//! 약 하나당 결과는 하나다. 제품명 일치는 임베딩이 아직 없는 약도 찾는다.
//!
//! 새 SQL은 `query!` 매크로가 아니라 `sqlx::query`(실행 시점 검사)를 쓴다.
//! 컴파일 시점 매크로(`query!`·`query_as!`)는 오프라인 캐시에 없는 새 쿼리를
//! 빌드하지 못해서다 (매크로는 이 둘만 쓴다는 규칙은 그대로 지킨다).

use std::collections::HashSet;

use sqlx::Row;

use crate::{
    db::PgPool,
    errors::AppError,
    schemas::{drugs::DrugDetail, search::SearchHit},
};

/// pg_trgm `word_similarity` 기준 (0~1). Python `NAME_SIMILARITY`와 같다.
/// '타이레롤' → '타이레놀정…'이 0.6 정도다.
pub const NAME_SIMILARITY: f64 = 0.5;
/// 제품명 일치 결과의 본문 미리보기 길이. Python `SNIPPET_CHARS`와 같다.
pub const SNIPPET_CHARS: i32 = 300;
/// 의미 검색에서 '효능' 항목에 주는 가산점(거리에서 뺌). Python `EFFICACY_BOOST`와 같다.
/// '속이 쓰릴 때' 검색에 속쓰림이 '부작용'으로 적힌 약이 먼저 나오지 않게 한다.
pub const EFFICACY_BOOST: f64 = 0.05;

/// 검색기. Python `Retriever`와 같다.
pub trait Retriever {
    /// 관련 청크를 찾는다.
    fn search(
        &self,
        query: &str,
        query_vector: &[f32],
        kind: Option<&str>,
        top_k: usize,
    ) -> impl std::future::Future<Output = Result<Vec<SearchHit>, AppError>> + Send;
    /// 임베딩 없이 제품명 일치만 찾는다. Python `search_by_name`과 같다.
    fn search_by_name(
        &self,
        query: &str,
        kind: Option<&str>,
        top_k: usize,
    ) -> impl std::future::Future<Output = Result<Vec<SearchHit>, AppError>> + Send;
}

/// 약 하나당 결과 하나. Python `PgVectorRetriever.search`의 `seen` 모음과 같다.
pub fn dedupe_by_drug(hits: Vec<SearchHit>, top_k: usize) -> Vec<SearchHit> {
    let mut seen: HashSet<i64> = HashSet::new();
    let mut out = Vec::new();
    for h in hits {
        if seen.insert(h.drug_id) {
            out.push(h);
            if out.len() >= top_k {
                break;
            }
        }
    }
    out
}

/// 파이썬 `round(x, 3)`과 같은 반올림 (딱 절반은 짝수 쪽으로).
fn round3(x: f64) -> f64 {
    let m = x * 1000.0;
    let f = m.floor();
    let d = m - f;
    let r = if d < 0.5 {
        f
    } else if d > 0.5 {
        f + 1.0
    } else if (f as i64) % 2 == 0 {
        f
    } else {
        f + 1.0
    };
    r / 1000.0
}

/// 벡터 대신 단순 글자 포함 여부로 찾는 mock. Python `MockRetriever`와 같다.
pub struct MockRetriever {
    drugs: Vec<DrugDetail>,
}

impl MockRetriever {
    /// 찾을 약 목록을 받아 만든다.
    pub fn new(drugs: Vec<DrugDetail>) -> Self {
        Self { drugs }
    }

    /// Python `MockRetriever.search`와 같다.
    fn search_sync(&self, query: &str, kind: Option<&str>, top_k: usize) -> Vec<SearchHit> {
        let q = query.trim();
        let mut hits = Vec::new();
        for d in &self.drugs {
            if kind.is_some_and(|k| d.kind != k) {
                continue;
            }
            // 질문이 이름의 일부이거나, 문장 속에 성분명·제품명(첫 단어)이 들어 있으면 일치로 본다.
            let mut keywords: Vec<&str> = d.ingredients.iter().map(String::as_str).collect();
            if let Some(first) = d.product_name.split(' ').next() {
                keywords.push(first);
            }
            let name_match = d.product_name.contains(q)
                || keywords.iter().any(|i| q.contains(i) || i.contains(q));
            for s in &d.sections {
                if name_match || s.body.contains(q) {
                    hits.push(SearchHit {
                        drug_id: d.id,
                        kind: d.kind.clone(),
                        product_name: d.product_name.clone(),
                        section_type: s.section_type.clone(),
                        snippet: s.body.clone(),
                        score: if name_match { 0.9 } else { 0.5 },
                        source: s.source.clone(),
                        match_: if name_match {
                            "name".to_string()
                        } else {
                            "semantic".to_string()
                        },
                        permit_status: d.permit_status.clone(),
                    });
                }
            }
        }
        // 점수 높은 순 (같은 점수는 약 순서 유지).
        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        hits.into_iter().take(top_k).collect()
    }
}

impl Retriever for MockRetriever {
    async fn search(
        &self,
        query: &str,
        _query_vector: &[f32],
        kind: Option<&str>,
        top_k: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        Ok(self.search_sync(query, kind, top_k))
    }

    async fn search_by_name(
        &self,
        query: &str,
        kind: Option<&str>,
        top_k: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        Ok(self
            .search_sync(query, kind, top_k)
            .into_iter()
            .filter(|h| h.match_ == "name")
            .collect())
    }
}

/// 실DB 검색기. Python `PgVectorRetriever`와 같다.
pub struct SqlRetriever {
    pool: PgPool,
}

/// 행 → `SearchHit` 재료 묶음.
struct HitRow {
    drug_id: i64,
    kind: String,
    product_name: String,
    section_type: String,
    snippet: String,
    source: String,
    permit_status: Option<String>,
}

/// 제품명 일치 SQL (전체). Python `search_by_name`과 같다.
const SEARCH_BY_NAME_ALL: &str = "SELECT d.id AS drug_id, d.kind AS kind, d.product_name AS product_name, \
    d.permit_status AS permit_status, s.section_type AS section_type, \
    s.source AS source, s.body AS body, \
    (CASE WHEN d.product_name ILIKE $1 THEN 1.0 \
        ELSE word_similarity($2, d.product_name) END)::float8 AS name_score \
FROM drugs d \
JOIN LATERAL ( \
    SELECT section_type, source, left(body, $3) AS body FROM drug_sections \
    WHERE drug_id = d.id ORDER BY (section_type = '효능') DESC, id LIMIT 1 \
) s ON true \
WHERE (d.product_name ILIKE $1 OR word_similarity($2, d.product_name) >= $4) \
ORDER BY name_score DESC, length(d.product_name), d.product_name \
LIMIT $5";

/// 제품명 일치 SQL (종류 좁힘). Python `search_by_name`과 같다.
const SEARCH_BY_NAME_KIND: &str = "SELECT d.id AS drug_id, d.kind AS kind, d.product_name AS product_name, \
    d.permit_status AS permit_status, s.section_type AS section_type, \
    s.source AS source, s.body AS body, \
    (CASE WHEN d.product_name ILIKE $1 THEN 1.0 \
        ELSE word_similarity($2, d.product_name) END)::float8 AS name_score \
FROM drugs d \
JOIN LATERAL ( \
    SELECT section_type, source, left(body, $3) AS body FROM drug_sections \
    WHERE drug_id = d.id ORDER BY (section_type = '효능') DESC, id LIMIT 1 \
) s ON true \
WHERE (d.product_name ILIKE $1 OR word_similarity($2, d.product_name) >= $4) AND d.kind = $5 \
ORDER BY name_score DESC, length(d.product_name), d.product_name \
LIMIT $6";

/// 의미 검색 SQL (전체). Python `_search_by_vector`와 같다.
const SEARCH_BY_VECTOR_ALL: &str = "WITH ranked AS ( \
    SELECT d.id AS drug_id, d.kind AS kind, d.product_name AS product_name, \
        d.permit_status AS permit_status, s.section_type AS section_type, \
        s.source AS source, c.body AS body, \
        (c.embedding <=> $1)::float8 AS distance, \
        ((c.embedding <=> $1) \
            - CASE WHEN s.section_type = '효능' THEN $2 ELSE 0 END)::float8 AS rank_distance \
    FROM drug_chunks c \
    JOIN drug_sections s ON s.id = c.section_id \
    JOIN drugs d ON d.id = s.drug_id \
    WHERE c.embedding IS NOT NULL \
), best AS ( \
    SELECT DISTINCT ON (drug_id) * FROM ranked ORDER BY drug_id, rank_distance \
) \
SELECT * FROM best ORDER BY rank_distance LIMIT $3";

/// 의미 검색 SQL (종류 좁힘). Python `_search_by_vector`와 같다.
const SEARCH_BY_VECTOR_KIND: &str = "WITH ranked AS ( \
    SELECT d.id AS drug_id, d.kind AS kind, d.product_name AS product_name, \
        d.permit_status AS permit_status, s.section_type AS section_type, \
        s.source AS source, c.body AS body, \
        (c.embedding <=> $1)::float8 AS distance, \
        ((c.embedding <=> $1) \
            - CASE WHEN s.section_type = '효능' THEN $2 ELSE 0 END)::float8 AS rank_distance \
    FROM drug_chunks c \
    JOIN drug_sections s ON s.id = c.section_id \
    JOIN drugs d ON d.id = s.drug_id \
    WHERE c.embedding IS NOT NULL AND d.kind = $4 \
), best AS ( \
    SELECT DISTINCT ON (drug_id) * FROM ranked ORDER BY drug_id, rank_distance \
) \
SELECT * FROM best ORDER BY rank_distance LIMIT $3";

impl SqlRetriever {
    /// 연결 풀을 받아 만든다.
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// 행 → `SearchHit`. Python `_hit`과 같다.
    fn hit(row: HitRow, score: f64, match_: &str) -> SearchHit {
        SearchHit {
            drug_id: row.drug_id,
            kind: row.kind,
            product_name: row.product_name,
            section_type: row.section_type,
            snippet: row.snippet,
            score: round3(score),
            source: row.source,
            match_: match_.to_string(),
            permit_status: row.permit_status,
        }
    }

    /// 의미 검색. Python `_search_by_vector`와 같다.
    async fn search_by_vector(
        &self,
        query_vector: &[f32],
        kind: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SearchHit>, AppError> {
        let embedding = pgvector::Vector::from(query_vector.to_vec());
        let limit = limit.max(0);
        let rows = if let Some(k) = kind {
            sqlx::query(SEARCH_BY_VECTOR_KIND)
                .bind(embedding)
                .bind(EFFICACY_BOOST)
                .bind(limit)
                .bind(k)
                .fetch_all(&self.pool)
                .await
                .map_err(|_| AppError::internal())?
        } else {
            sqlx::query(SEARCH_BY_VECTOR_ALL)
                .bind(embedding)
                .bind(EFFICACY_BOOST)
                .bind(limit)
                .fetch_all(&self.pool)
                .await
                .map_err(|_| AppError::internal())?
        };
        let mut hits = Vec::with_capacity(rows.len());
        for r in rows {
            let distance: f64 = r.try_get("distance").map_err(|_| AppError::internal())?;
            let row = HitRow {
                drug_id: r
                    .try_get::<i32, _>("drug_id")
                    .map_err(|_| AppError::internal())? as i64,
                kind: r.try_get("kind").map_err(|_| AppError::internal())?,
                product_name: r
                    .try_get("product_name")
                    .map_err(|_| AppError::internal())?,
                section_type: r
                    .try_get("section_type")
                    .map_err(|_| AppError::internal())?,
                snippet: r.try_get("body").map_err(|_| AppError::internal())?,
                source: r.try_get("source").map_err(|_| AppError::internal())?,
                permit_status: r
                    .try_get("permit_status")
                    .map_err(|_| AppError::internal())?,
            };
            hits.push(Self::hit(row, 1.0 - distance, "semantic"));
        }
        Ok(hits)
    }
}

impl Retriever for SqlRetriever {
    async fn search(
        &self,
        query: &str,
        query_vector: &[f32],
        kind: Option<&str>,
        top_k: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        let mut hits = self.search_by_name(query, kind, top_k).await?;
        if hits.len() < top_k && !query_vector.is_empty() {
            // 벡터 검색으로 빈자리를 채운다. 약 하나당 결과는 하나다.
            let limit = top_k.saturating_add(hits.len()) as i64;
            let extra = self.search_by_vector(query_vector, kind, limit).await?;
            hits = dedupe_by_drug(hits.into_iter().chain(extra).collect(), top_k);
        }
        Ok(hits)
    }

    async fn search_by_name(
        &self,
        query: &str,
        kind: Option<&str>,
        top_k: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(vec![]);
        }
        // 임베딩이 아직 없는 약(막 받아 온 약)도 찾는다.
        let name_like = format!("%{q}%");
        let top_k = top_k as i64;
        let rows = if let Some(k) = kind {
            sqlx::query(SEARCH_BY_NAME_KIND)
                .bind(name_like)
                .bind(q)
                .bind(SNIPPET_CHARS)
                .bind(NAME_SIMILARITY)
                .bind(k)
                .bind(top_k)
                .fetch_all(&self.pool)
                .await
                .map_err(|_| AppError::internal())?
        } else {
            sqlx::query(SEARCH_BY_NAME_ALL)
                .bind(name_like)
                .bind(q)
                .bind(SNIPPET_CHARS)
                .bind(NAME_SIMILARITY)
                .bind(top_k)
                .fetch_all(&self.pool)
                .await
                .map_err(|_| AppError::internal())?
        };
        let mut hits = Vec::with_capacity(rows.len());
        for r in rows {
            let name_score: f64 = r.try_get("name_score").map_err(|_| AppError::internal())?;
            let row = HitRow {
                drug_id: r
                    .try_get::<i32, _>("drug_id")
                    .map_err(|_| AppError::internal())? as i64,
                kind: r.try_get("kind").map_err(|_| AppError::internal())?,
                product_name: r
                    .try_get("product_name")
                    .map_err(|_| AppError::internal())?,
                section_type: r
                    .try_get("section_type")
                    .map_err(|_| AppError::internal())?,
                snippet: r.try_get("body").map_err(|_| AppError::internal())?,
                source: r.try_get("source").map_err(|_| AppError::internal())?,
                permit_status: r
                    .try_get("permit_status")
                    .map_err(|_| AppError::internal())?,
            };
            hits.push(Self::hit(row, name_score, "name"));
        }
        Ok(hits)
    }
}

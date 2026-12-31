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
    rules::animal_classes::class_pattern_matches,
    rules::animal_query::{AnimalQuery, species_query_mentioned, word_mentioned},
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

    /// 사람 약에서 그 항목(효능·부작용 등)의 조각만 의미 검색한다. 약 하나당 하나, snippet은 그 항목 본문 전체.
    /// 기본은 빈 목록 (지원하지 않는 검색기면 부르는 쪽이 다른 방법으로 찾는다).
    fn search_section(
        &self,
        query_vector: &[f32],
        section: &str,
        limit: usize,
        otc_only: bool,
        efficacy_words: &[String],
    ) -> impl std::future::Future<Output = Result<Vec<SearchHit>, AppError>> + Send {
        let _ = (query_vector, section, limit, otc_only, efficacy_words);
        async { Ok(Vec::new()) }
    }

    /// 사람 약의 효능 글에 나오는 말인지 ('심근경색'). 기본은 아니오.
    fn is_efficacy_word(
        &self,
        word: &str,
    ) -> impl std::future::Future<Output = Result<bool, AppError>> + Send {
        let _ = word;
        async { Ok(false) }
    }

    /// 효능 글에 그 말이 그대로 적힌 사람 약 (임베딩 없이 DB에서 바로). 약 하나당 하나. 기본은 빈 목록.
    fn search_by_efficacy_words(
        &self,
        words: &[String],
        limit: usize,
    ) -> impl std::future::Future<Output = Result<Vec<SearchHit>, AppError>> + Send {
        let _ = (words, limit);
        async { Ok(Vec::new()) }
    }

    /// 제품명·성분에 찾을 낱말이 모두 적힌 동물용 약 (임베딩 없이 DB에서 바로). 약 하나당 하나.
    /// Python `search_animal_words`와 같다. 기본은 빈 목록.
    fn search_animal_words(
        &self,
        query: &AnimalQuery,
        limit: usize,
    ) -> impl std::future::Future<Output = Result<Vec<SearchHit>, AppError>> + Send {
        let _ = (query, limit);
        async { Ok(Vec::new()) }
    }
}

/// 낱말이 시작하는 자리에서만 맞는 정규식 ('반하'가 '수반하는'에 걸리지 않게). 글자 사이 띄어쓰기는 무시한다.
/// Python `_word_pattern`과 같다.
#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn _word_pattern(word: &str) -> String {
    let escaped: Vec<String> = word
        .chars()
        .map(|c| regex::escape(&c.to_string()))
        .collect();
    format!("(^|[^가-힣A-Za-z0-9]){}", escaped.join("\\s*"))
}

/// 항목 조각 의미 검색 SQL. Python `search_section`과 같다.
///
/// 약마다 그 항목 조각 하나씩 보고, 리랭커에 넘길 글은 그 약의 그 항목 본문(가장 짧은 것).
/// $1 질문 벡터, $2 항목(효능·부작용…), $3 일반의약품만, $4 효능 낱말 좁힘 여부,
/// $5 효능에 있어야 할 낱말들(`ILIKE ANY`, $4가 거짓이면 쓰이지 않음), $6 개수.
pub fn search_section_sql() -> &'static str {
    "WITH ranked AS ( \
        SELECT d.id AS drug_id, d.kind AS kind, d.product_name AS product_name, \
            d.permit_status AS permit_status, s.section_type AS section_type, \
            s.source AS source, \
            (c.embedding <=> $1)::float8 AS distance \
        FROM drug_chunks c \
        JOIN drug_sections s ON s.id = c.section_id \
        JOIN drugs d ON d.id = s.drug_id \
        WHERE c.embedding IS NOT NULL AND d.kind = 'human' AND s.section_type = $2 \
            AND (NOT $3 OR d.etc_otc IS DISTINCT FROM '전문의약품') \
            AND (NOT $4 OR EXISTS ( \
                SELECT 1 FROM drug_sections e WHERE e.drug_id = d.id AND e.section_type = '효능' \
                    AND e.body ILIKE ANY(CAST($5 AS text[])))) \
    ), best AS ( \
        SELECT DISTINCT ON (drug_id) * FROM ranked ORDER BY drug_id, distance \
    ) \
    SELECT b.*, (SELECT body FROM drug_sections \
        WHERE drug_id = b.drug_id AND section_type = $2 ORDER BY length(body) LIMIT 1) AS body \
    FROM best b ORDER BY distance LIMIT $6"
}

/// 견줄 효능 글. DUR의 효능은 '약효 분류: …. 성분: ….'이라 성분 이름이 걸리지 않게 성분 앞까지만 보고,
/// 나머지는 화면에 보이는 앞부분만 본다. Python `_EFFICACY_TEXT`와 같다.
fn _efficacy_text(dur_param: &str, snippet_param: &str) -> String {
    format!(
        "CASE WHEN s.source = {dur_param} THEN split_part(s.body, '성분:', 1) \
        ELSE left(s.body, {snippet_param}) END"
    )
}

/// 효능 낱말 확인 SQL을 만든다. Python `is_efficacy_word`와 같다.
///
/// 자리는 $1 찾을 정규식(`_word_pattern`), $2 낱말(성분 이름 제외용), $3 DUR 출처, $4 미리보기 길이.
pub fn is_efficacy_word_sql() -> String {
    format!(
        "SELECT EXISTS ( \
            SELECT 1 FROM drug_sections s JOIN drugs d ON d.id = s.drug_id \
            WHERE d.kind = 'human' AND s.section_type = '효능' AND {} ~* $1 \
        ) AND NOT EXISTS (SELECT 1 FROM drugs WHERE kind = 'human' AND $2 = ANY(ingredients))",
        _efficacy_text("$3", "$4")
    )
}

/// 효능 낱말 검색 자리(SQL, 묶을 값 차례대로 — 낱말 정규식들, 합친 정규식).
/// Python `search_by_efficacy_words`의 자리·값 부분과 같다.
///
/// SQL의 나머지 자리(합친 정규식 다음)는 DUR 출처·미리보기 길이·개수 차례다.
/// 낱말이 비면 부르지 않는다 (빈 `AND ()`가 되므로).
pub fn search_by_efficacy_words_query(words: &[String]) -> (String, Vec<String>) {
    let n = words.len();
    let eff = _efficacy_text(&format!("${}", n + 2), &format!("${}", n + 3));
    let matched: Vec<String> = (1..=n).map(|i| format!("({eff} ~* ${i})")).collect();
    let patterns: Vec<String> = words.iter().map(|w| _word_pattern(w)).collect();
    let any_inner: Vec<String> = patterns
        .iter()
        .map(|p| p.replacen("(^|", "(?:^|", 1))
        .collect();
    let binds: Vec<String> = patterns
        .into_iter()
        .chain(std::iter::once(format!("(?:{})", any_inner.join("|"))))
        .collect();
    let found_sum = (1..=n)
        .map(|i| format!("({eff} ~* ${i})::int"))
        .collect::<Vec<_>>()
        .join(" + ");
    let sql = format!(
        "WITH matched AS ( \
            SELECT s.drug_id, s.section_type, s.source, s.body, d.kind, d.product_name, d.permit_status, \
                {found_sum} AS found, \
                (s.source = ${}) AS dur, \
                length(substring(regexp_replace({eff}, '^\\s*이 약은\\s*', '') FROM '(?i)^(.*?)' || ${})) AS place \
            FROM drug_sections s JOIN drugs d ON d.id = s.drug_id \
            WHERE d.kind = 'human' AND s.section_type = '효능' AND ({}) \
        ), best AS ( \
            SELECT DISTINCT ON (drug_id) * FROM matched ORDER BY drug_id, found DESC, dur, place \
        ) \
        SELECT drug_id, kind, product_name, permit_status, section_type, source, left(body, ${}) AS body \
        FROM best ORDER BY found DESC, dur, place, length(body), product_name, drug_id LIMIT ${}",
        n + 2,
        n + 1,
        matched.join(" OR "),
        n + 3,
        n + 4
    );
    (sql, binds)
}

/// 동물용 약 낱말 검색 SQL. Python `PgVectorRetriever.search_animal_words`와 같다.
///
/// 동물을 말했으면 그 동물이 적힌 약만 본다 (적히지 않은 약은 다른 동물 약일 수 있어 뺀다).
/// $1.. 찾을 낱말 정규식(제품명·성분), 그다음 약 종류 성분 정규식(성분만),
/// 그다음 미리보기 길이, 마지막 개수.
pub fn search_animal_words_sql(words: usize, classes: usize) -> String {
    let ingredients = "array_to_string(d.ingredients, ' ')";
    let mut conds = vec!["d.kind = 'animal'".to_string()];
    for i in 0..words {
        conds.push(format!(
            "(d.product_name || ' ' || {ingredients}) ~* ${}",
            i + 1
        ));
    }
    for i in 0..classes {
        conds.push(format!("{ingredients} ~* ${}", words + i + 1));
    }
    // 약 종류는 수천 개가 맞을 수 있어, 한 성분만 늘어서지 않게 성분마다 하나씩 돌아가며 보여 준다.
    let order = if classes > 0 {
        format!(
            "row_number() OVER (PARTITION BY {ingredients} ORDER BY length(d.product_name), d.id), "
        )
    } else {
        String::new()
    };
    format!(
        "SELECT d.id AS drug_id, d.kind AS kind, d.product_name AS product_name, \
            d.permit_status AS permit_status, s.section_type AS section_type, \
            s.source AS source, s.body AS body \
        FROM drugs d \
        JOIN LATERAL ( \
            SELECT section_type, source, left(body, ${}) AS body FROM drug_sections \
            WHERE drug_id = d.id ORDER BY id LIMIT 1 \
        ) s ON true \
        WHERE {} \
        ORDER BY {order}length(d.product_name), d.product_name, d.id LIMIT ${}",
        words + classes + 1,
        conds.join(" AND "),
        words + classes + 2
    )
}

/// mock 동물용 약 낱말 찾기. `MockRetriever`는 원본처럼 비워 두고, 동기 mock 경로(스트림·검색 mock)가 쓴다.
///
/// 제품명·성분에 찾을 낱말이 모두 적혀 있어야 하고, 약 종류는 성분에만 견준다.
/// Python `search_animal_words`의 조건·순서(종류가 있으면 성분별 돌아가며)와 같다.
pub fn mock_animal_words(
    drugs: &[DrugDetail],
    query: &AnimalQuery,
    top_k: usize,
) -> Vec<SearchHit> {
    if query.words.is_empty() && query.species.is_none() && query.classes.is_empty() {
        return Vec::new();
    }
    let mut order: Vec<usize> = Vec::new();
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, drug) in drugs.iter().enumerate() {
        if drug.kind != "animal" {
            continue;
        }
        let haystack = format!("{} {}", drug.product_name, drug.ingredients.join(" "));
        if query
            .species
            .as_deref()
            .is_some_and(|s| !species_query_mentioned(s, &haystack))
        {
            continue;
        }
        if !query.words.iter().all(|w| word_mentioned(w, &haystack)) {
            continue;
        }
        let ingredients = drug.ingredients.join(" ");
        if !query
            .classes
            .iter()
            .all(|c| class_pattern_matches(c, &ingredients))
        {
            continue;
        }
        if query.classes.is_empty() {
            order.push(i);
        } else if let Some(group) = groups.iter_mut().find(|(key, _)| *key == ingredients) {
            group.1.push(i);
        } else {
            groups.push((ingredients, vec![i]));
        }
    }
    if query.classes.is_empty() {
        // 제품명 짧은 순.
        order.sort_by_key(|&i| {
            (
                drugs[i].product_name.chars().count(),
                drugs[i].product_name.clone(),
                drugs[i].id,
            )
        });
    } else {
        // 성분마다 하나씩 돌아가며 (PARTITION BY + row_number와 같다).
        for (_, group) in groups.iter_mut() {
            group.sort_by_key(|&i| {
                (
                    drugs[i].product_name.chars().count(),
                    drugs[i].product_name.clone(),
                    drugs[i].id,
                )
            });
        }
        let depth = groups.iter().map(|(_, g)| g.len()).max().unwrap_or(0);
        for round in 0..depth {
            for (_, group) in groups.iter() {
                if let Some(&i) = group.get(round) {
                    order.push(i);
                }
            }
        }
    }
    order
        .into_iter()
        .take(top_k)
        .filter_map(|i| {
            let drug = &drugs[i];
            drug.sections.first().map(|section| SearchHit {
                drug_id: drug.id,
                kind: drug.kind.clone(),
                product_name: drug.product_name.clone(),
                section_type: section.section_type.clone(),
                snippet: section.body.clone(),
                score: 1.0,
                source: section.source.clone(),
                match_: "word".to_string(),
                permit_status: drug.permit_status.clone(),
            })
        })
        .collect()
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

/// 벡터 인덱스(HNSW)로 먼저 뽑는 조각 수. 이 안에서 가산점과 약별 묶기를 한다.
/// Python `CANDIDATES`와 같다.
pub const CANDIDATES: i64 = 400;

/// 의미 검색 SQL을 만든다. Python `_nearest`와 같다.
///
/// `candidates`가 있으면 벡터 인덱스로 가까운 조각만 먼저 뽑고(`near`),
/// 없으면(`None`) 전부 견준다. ORDER BY 식이 인덱스
/// `ix_drug_chunks_embedding_hnsw`의 식(halfvec)과 같아야 인덱스를 쓴다.
/// 차원·후보 수는 SQL 글자에 직접 넣는다 (형 변환 자릿수는 묶을 값으로 못 넣음).
/// $1 질문 벡터(글자 `'[..]'`, halfvec·vector로 각각 변환), $2 효능 가산점,
/// $3 개수, $4 종류(좁힐 때만).
pub fn search_by_vector_sql(dim: usize, candidates: Option<i64>, narrow_kind: bool) -> String {
    let near = if let Some(n) = candidates {
        format!(
            "SELECT id, section_id, body, embedding FROM drug_chunks WHERE embedding IS NOT NULL \
             ORDER BY embedding::halfvec({dim}) <=> CAST($1 AS halfvec({dim})) LIMIT {n}"
        )
    } else {
        "SELECT id, section_id, body, embedding FROM drug_chunks WHERE embedding IS NOT NULL"
            .to_string()
    };
    let where_clause = if narrow_kind { "WHERE d.kind = $4" } else { "" };
    format!(
        "WITH near AS ({near}), ranked AS ( \
            SELECT d.id AS drug_id, d.kind AS kind, d.product_name AS product_name, \
                d.permit_status AS permit_status, s.section_type AS section_type, \
                s.source AS source, c.body AS body, \
                (c.embedding <=> CAST($1 AS vector))::float8 AS distance, \
                ((c.embedding <=> CAST($1 AS vector)) \
                    - CASE WHEN s.section_type = '효능' THEN $2 ELSE 0 END)::float8 AS rank_distance \
            FROM near c \
            JOIN drug_sections s ON s.id = c.section_id \
            JOIN drugs d ON d.id = s.drug_id \
            {where_clause} \
        ), best AS ( \
            SELECT DISTINCT ON (drug_id) * FROM ranked ORDER BY drug_id, rank_distance \
        ) \
        SELECT * FROM best ORDER BY rank_distance LIMIT $3"
    )
}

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

    /// `candidates`개의 가까운 조각에서만 고른다 (`None`이면 모든 조각).
    /// Python `_nearest`와 같다. `ef_search`는 같은 트랜잭션에서만 건다.
    async fn nearest(
        &self,
        query_vector: &[f32],
        kind: Option<&str>,
        limit: i64,
        candidates: Option<i64>,
    ) -> Result<Vec<sqlx::postgres::PgRow>, AppError> {
        let dim = query_vector.len();
        if dim == 0 {
            return Ok(Vec::new());
        }
        let qv = format!(
            "[{}]",
            query_vector
                .iter()
                .map(|v| format!("{v:.7}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        let sql = search_by_vector_sql(dim, candidates, kind.is_some());
        let mut tx = self.pool.begin().await.map_err(|_| AppError::internal())?;
        if let Some(n) = candidates {
            // 이 트랜잭션에서만. 기본값 40이면 후보가 40개쯤에서 끊긴다.
            sqlx::query("SELECT set_config('hnsw.ef_search', $1, true)")
                .bind(n.to_string())
                .execute(&mut *tx)
                .await
                .map_err(|_| AppError::internal())?;
        }
        // 자리($1…)는 글자에 직접 있고 값만 묶는다. 글자에 들어가는 동적 부분은
        // 차원·후보 수(정수)와 고정 조각뿐이라 주입 걱정이 없다 (`AssertSqlSafe` 감사).
        // (`QueryBuilder`는 `push_bind`이 자리표시를 뒤에 덧붙이므로, 자리가 박힌 글자에는 못 쓴다.)
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(qv)
            .bind(EFFICACY_BOOST)
            .bind(limit);
        if let Some(k) = kind {
            q = q.bind(k);
        }
        let rows = q
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| AppError::internal())?;
        tx.commit().await.map_err(|_| AppError::internal())?;
        Ok(rows)
    }

    /// 의미 검색. Python `_search_by_vector`와 같다.
    async fn search_by_vector(
        &self,
        query_vector: &[f32],
        kind: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SearchHit>, AppError> {
        let limit = limit.max(0);
        let mut rows = self
            .nearest(query_vector, kind, limit, Some(CANDIDATES))
            .await?;
        if rows.len() < limit as usize {
            // 후보에 다른 종류(동물용 약)나 같은 약의 조각이 많아 모자라면 전부 견준다.
            rows = self.nearest(query_vector, kind, limit, None).await?;
        }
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

    /// 행 → `HitRow`. Python `_hit`의 재료 묶음과 같다.
    fn read_row(
        r: &sqlx::postgres::PgRow,
        score: f64,
        match_: &str,
    ) -> Result<SearchHit, AppError> {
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
        Ok(Self::hit(row, score, match_))
    }

    /// 항목 조각 의미 검색. Python `search_section`과 같다.
    pub async fn search_section(
        &self,
        query_vector: &[f32],
        section: &str,
        limit: usize,
        otc_only: bool,
        efficacy_words: &[String],
    ) -> Result<Vec<SearchHit>, AppError> {
        let embedding = pgvector::Vector::from(query_vector.to_vec());
        // efficacy_words: 효능에 이 낱말 중 하나가 적힌 약만 ('콧물약 먹으면 졸려?' → 효능에 '콧물'이 있는 약의 부작용).
        // 좁히지 않을 때는 더미 '%'를 묶는다 (NOT $4가 먼저 걸러 쓰이지 않음 — 원본과 같게).
        let likes: Vec<String> = efficacy_words.iter().map(|w| format!("%{w}%")).collect();
        let likes = if likes.is_empty() {
            vec!["%".to_string()]
        } else {
            likes
        };
        let rows = sqlx::query(search_section_sql())
            .bind(embedding)
            .bind(section)
            .bind(otc_only)
            .bind(!efficacy_words.is_empty())
            .bind(likes)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| AppError::internal())?;
        let mut hits = Vec::with_capacity(rows.len());
        for r in rows {
            let distance: f64 = r.try_get("distance").map_err(|_| AppError::internal())?;
            hits.push(Self::read_row(&r, 1.0 - distance, "semantic")?);
        }
        Ok(hits)
    }

    /// 효능 글에 나오는 말인지. Python `is_efficacy_word`와 같다.
    pub async fn is_efficacy_word(&self, word: &str) -> Result<bool, AppError> {
        // 성분 이름('비타민E')은 효능 글에 나와도 증상·병 이름이 아니다.
        // 자리($1…)는 글자에 직접 있고 값만 묶는다 (`QueryBuilder`는 자리표시를
        // 뒤에 덧붙여 자리가 박힌 글자에는 못 쓴다 — 실DB에서 구문 오류로 확인).
        let row = sqlx::query(sqlx::AssertSqlSafe(is_efficacy_word_sql()))
            .bind(_word_pattern(word))
            .bind(word)
            .bind(crate::repositories::drugs::DUR_SOURCE)
            .bind(SNIPPET_CHARS)
            .fetch_one(&self.pool)
            .await
            .map_err(|_| AppError::internal())?;
        row.try_get::<bool, _>(0).map_err(|_| AppError::internal())
    }

    /// 효능 글에 그 말이 그대로 적힌 사람 약. Python `search_by_efficacy_words`와 같다.
    ///
    /// 순서: 말한 증상이 많이 적힌 약 → 설명 글이 있는 약(DUR은 약효 분류뿐이라 뒤로) → 그 말이 앞쪽에 적힌 약(주된 효능)
    /// → 효능 글이 짧은 약.
    pub async fn search_by_efficacy_words(
        &self,
        words: &[String],
        limit: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        if words.is_empty() {
            return Ok(vec![]);
        }
        let (sql, binds) = search_by_efficacy_words_query(words);
        // 자리($1…)는 글자에 직접 있고 값만 묶는다 (`QueryBuilder`는 자리표시를
        // 뒤에 덧붙여 자리가 박힌 글자에는 못 쓴다 — 실DB에서 구문 오류로 확인).
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for b in &binds {
            q = q.bind(b);
        }
        let rows = q
            .bind(crate::repositories::drugs::DUR_SOURCE)
            .bind(SNIPPET_CHARS)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| AppError::internal())?;
        let mut hits = Vec::with_capacity(rows.len());
        for r in rows {
            hits.push(Self::read_row(&r, 1.0, "word")?);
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

    async fn search_animal_words(
        &self,
        query: &AnimalQuery,
        limit: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        // 동물을 말했으면 그 동물이 적힌 약만 본다. 찾을 낱말·종류가 모두 비면 빈 목록.
        let written: Vec<&str> = query
            .words
            .iter()
            .map(String::as_str)
            .chain(query.species.as_deref())
            .collect();
        if written.is_empty() && query.classes.is_empty() {
            return Ok(vec![]);
        }
        // 자리($1…)는 글자에 직접 있고 값만 묶는다 (`QueryBuilder`는 자리표시를
        // 뒤에 덧붙여 자리가 박힌 글자에는 못 쓴다 — 실DB에서 구문 오류로 확인).
        let mut q = sqlx::query(sqlx::AssertSqlSafe(search_animal_words_sql(
            written.len(),
            query.classes.len(),
        )));
        for word in &written {
            q = q.bind(*word);
        }
        for class in &query.classes {
            q = q.bind(class);
        }
        let rows = q
            .bind(SNIPPET_CHARS)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| AppError::internal())?;
        let mut hits = Vec::with_capacity(rows.len());
        for r in rows {
            hits.push(Self::read_row(&r, 1.0, "word")?);
        }
        Ok(hits)
    }
}

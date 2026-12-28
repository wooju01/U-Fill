//! F06 통합 검색. Python `services/search.unified_search`의 대응이다.
//!
//! mock 경로(`MOCK_DRUG_DB=true`)는 글자 포함 여부로 예시 약 8개에서 찾는다.
//! 실DB 경로(`MOCK_DRUG_DB=false`)는 임베딩 + `rag::retriever::SqlRetriever`로 찾는다.
//! 공공 API 적재(`load_by_name`)·실시간 스트리밍(`/search/stream`)은 통합 때 연결한다.

use std::collections::HashSet;

use crate::{
    errors::AppError,
    providers::{
        embedding::make_embedding,
        llm::{Llm, make_llm},
    },
    rag::retriever::{Retriever, SqlRetriever, mock_animal_words},
    rules::animal_query::{AnimalQuery, parse_animal_query},
    schemas::{
        common::default_disclaimer,
        search::{SearchHit, SearchResponse},
    },
    services::{mock_clients::LlmClient, mock_data},
    state::AppState,
};

const SYSTEM: &str = "검색된 약 정보만 근거로, 의학적 판단 없이 2문장 이내로 설명하라.";
const NOT_FOUND: &str = "관련 정보를 찾지 못했습니다.";

/// 동물용 약 자료 출처. Python `providers/public_data/animal_csv.SOURCE`와 같다.
pub const ANIMAL_SOURCE: &str = "농림축산검역본부 동물용의약품 허가";
/// 동물용 약 자료에는 효능·대상 동물 칸이 없어 제품명·성분에 적힌 글자로만 찾는다는 안내.
/// Python `services/search.ANIMAL_NO_EFFICACY`와 같다.
pub const ANIMAL_NO_EFFICACY: &str = "동물용 약 자료에는 어떤 병에 쓰는지(효능)와 대상 동물이 따로 적혀 있지 않아서, 제품명이나 성분에 검색어가 적힌 약만 찾을 수 있어요. 성분으로 찾을 때는 동물 이름을 빼고 검색해 보세요. 증상에 맞는 약은 동물병원에서 확인해 주세요.";
/// 약 종류 이름을 대표 성분으로 찾았다는 안내. Python `services/search.ANIMAL_BY_CLASS`와 같다.
pub const ANIMAL_BY_CLASS: &str = "약 종류 이름은 대표 성분으로 찾은 결과예요. 자료에 약 종류가 적혀 있지 않아서 목록에 없는 성분의 약은 빠질 수 있어요. 어떤 약을 쓸지는 수의사와 상담하세요.";
/// 문장 검색에서 오타로 볼 만큼 제품명이 비슷한 기준.
/// Python `services/search._ANIMAL_NAME_SIMILARITY`와 같다.
pub const ANIMAL_NAME_SIMILARITY: f64 = 0.65;

/// 의미 검색 코사인 점수를 로그에 남긴다 (실제 사용에서 점수가 어떻게 나오는지 보려고).
/// Python `_log_semantic_scores`와 같다.
///
/// 검색어는 개인 건강 정보일 수 있어 남기지 않고 점수·개수·대상만. 스트림도 쓴다.
pub fn log_semantic_scores(hits: &[SearchHit], kind: Option<&str>) {
    let scores: Vec<f64> = hits
        .iter()
        .filter(|h| h.match_ == "semantic")
        .map(|h| h.score)
        .collect();
    if !scores.is_empty() {
        let sum: f64 = scores.iter().sum();
        tracing::info!(
            "의미 검색 점수: 대상 {} · 결과 {}개 · 1등 {:.3} · 평균 {:.3} · 꼴찌 {:.3}",
            kind.unwrap_or("전체"),
            scores.len(),
            scores[0],
            sum / scores.len() as f64,
            scores[scores.len() - 1],
        );
    }
}

/// 통합 검색. `kind`가 있으면 사람·동물로 좁혀 검색 (`None`이면 전체).
pub async fn unified_search(
    state: &AppState,
    query: &str,
    kind: Option<&str>,
    top_k: usize,
) -> Result<SearchResponse, AppError> {
    // 동물용 약은 효능 글이 없어 의미 검색을 쓰지 않고 제품명·성분에 적힌 글자로만 찾는다.
    if kind == Some("animal") {
        return animal_search(state, query, top_k).await;
    }
    if state.settings.is_mock("drug_db") {
        return Ok(mock_search_response(query, kind, top_k));
    }
    real_search(state, query, kind, top_k).await
}

/// 동물용 약 검색. Python `_animal_stream`의 저장된-정보 부분과 같다.
///
/// 제품명이 맞는 약 → 성분에 적힌 약·약 종류의 성분이 든 약. 의미 검색은 상관없는 약을 내므로 쓰지 않고,
/// 공공 API·오타 분기는 스트림(`search_stream`)이 맡는다.
async fn animal_search(
    state: &AppState,
    query: &str,
    top_k: usize,
) -> Result<SearchResponse, AppError> {
    let q = query.trim();
    let parsed = parse_animal_query(q);
    let mut hits = if state.settings.is_mock("drug_db") {
        mock_animal_search(q, &parsed, top_k)
    } else {
        real_animal_search(state, q, &parsed, top_k).await?
    };
    hits.truncate(top_k);
    let llm = make_llm(&state.settings, None);
    let answer = answer(&llm, q, &hits).await?;
    Ok(SearchResponse {
        disclaimer: default_disclaimer(),
        query: query.to_string(),
        answer,
        hits,
    })
}

/// 실DB 동물용 약 검색. Python `_animal_stream`의 저장된-정보 부분과 같다.
async fn real_animal_search(
    state: &AppState,
    query: &str,
    parsed: &AnimalQuery,
    top_k: usize,
) -> Result<Vec<SearchHit>, AppError> {
    let pool = state.pool.clone().ok_or_else(AppError::internal)?;
    let retriever = SqlRetriever::new(pool);
    let named: Vec<SearchHit> = retriever
        .search_by_name(query, Some("animal"), top_k)
        .await?
        .into_iter()
        .filter(|h| h.score >= 1.0)
        .collect();
    let seen: HashSet<i64> = named.iter().map(|h| h.drug_id).collect();
    let mut written = retriever.search_animal_words(parsed, top_k).await?;
    written.retain(|h| !seen.contains(&h.drug_id));
    Ok(named.into_iter().chain(written).collect())
}

/// mock 동물용 약 검색: 제품명이 맞는 약 + 낱말·종류가 맞는 약.
fn mock_animal_search(query: &str, parsed: &AnimalQuery, top_k: usize) -> Vec<SearchHit> {
    let drugs = mock_data::mock_drugs();
    let mut named = Vec::new();
    if !query.is_empty() {
        for drug in drugs.iter().filter(|d| d.kind == "animal") {
            if drug.product_name.contains(query)
                && let Some(section) = drug.sections.first()
            {
                named.push(SearchHit {
                    drug_id: drug.id,
                    kind: drug.kind.clone(),
                    product_name: drug.product_name.clone(),
                    section_type: section.section_type.clone(),
                    snippet: section.body.clone(),
                    score: 1.0,
                    source: section.source.clone(),
                    match_: "name".to_string(),
                    permit_status: drug.permit_status.clone(),
                });
            }
        }
    }
    let seen: HashSet<i64> = named.iter().map(|h| h.drug_id).collect();
    let mut written = mock_animal_words(&drugs, parsed, top_k);
    written.retain(|h| !seen.contains(&h.drug_id));
    named.into_iter().chain(written).collect()
}

/// 실DB 경로. Python `unified_search`와 같다.
async fn real_search(
    state: &AppState,
    query: &str,
    kind: Option<&str>,
    top_k: usize,
) -> Result<SearchResponse, AppError> {
    let pool = state.pool.clone().ok_or_else(AppError::internal)?;
    let q = query.trim();
    let embedder = make_embedding(&state.settings);
    let llm = make_llm(&state.settings, None);
    let retriever = SqlRetriever::new(pool);
    let owned = q.to_string();
    let mut vectors = embedder.embed(std::slice::from_ref(&owned)).await?;
    let vector = if vectors.is_empty() {
        Vec::new()
    } else {
        vectors.remove(0)
    };
    let found = retriever.search(q, &vector, kind, top_k).await?;
    log_semantic_scores(&found, kind);
    let hits = only_exact_if_any(found);
    let answer_text = answer(&llm, q, &hits).await?;
    Ok(SearchResponse {
        disclaimer: default_disclaimer(),
        query: query.to_string(),
        answer: answer_text,
        hits,
    })
}

/// mock 경로 응답. 기존 픽스처(`search_human`)와 같은 모양을 유지한다.
fn mock_search_response(query: &str, kind: Option<&str>, top_k: usize) -> SearchResponse {
    let q = query.trim();
    let found = mock_search(q, kind, top_k);
    log_semantic_scores(&found, kind);
    let hits = only_exact_if_any(found);
    let answer = if hits.is_empty() {
        NOT_FOUND.to_string()
    } else {
        let context: Vec<&str> = hits.iter().map(|h| h.snippet.as_str()).collect();
        LlmClient::generate(SYSTEM, &format!("질문: {q}\n근거: {}", context.join(" / ")))
    };
    SearchResponse {
        disclaimer: default_disclaimer(),
        query: query.to_string(),
        answer,
        hits,
    }
}

/// 띄어쓰기 없는 짧은 검색어만 제품명으로 보고 API를 부른다. Python `looks_like_product_name`과 같다.
pub fn looks_like_product_name(query: &str) -> bool {
    let q = query.trim();
    let len = q.chars().count();
    (2..=30).contains(&len) && !q.chars().any(|c| c.is_whitespace())
}

/// AI 설명. Python `_answer`와 같다.
async fn answer(llm: &Llm, query: &str, hits: &[SearchHit]) -> Result<String, AppError> {
    if hits.is_empty() {
        return Ok(NOT_FOUND.to_string());
    }
    let context: Vec<&str> = hits.iter().map(|h| h.snippet.as_str()).collect();
    llm.generate(
        SYSTEM,
        &format!("질문: {query}\n근거: {}", context.join(" / ")),
    )
    .await
}

/// 제품명 검색이면(이름에 검색어가 그대로 들어간 약이 있으면) 그 약들만 보여 준다.
///
/// 의미 검색 결과로 빈자리를 채우면 '콜대원'에 상관없는 약이 섞인다.
/// Python `_only_exact_if_any`와 같다.
pub fn only_exact_if_any(hits: Vec<SearchHit>) -> Vec<SearchHit> {
    let exact: Vec<SearchHit> = hits
        .iter()
        .filter(|h| h.match_ == "name" && h.score >= 1.0)
        .cloned()
        .collect();
    if exact.is_empty() { hits } else { exact }
}

/// 벡터 대신 단순 글자 포함 여부로 찾는 mock. Python `MockRetriever.search`와 같다.
fn mock_search(query: &str, kind: Option<&str>, top_k: usize) -> Vec<SearchHit> {
    let q = query.trim();
    let mut hits = Vec::new();
    for drug in mock_data::mock_drugs() {
        if let Some(k) = kind
            && drug.kind != k
        {
            continue;
        }
        // 질문이 이름의 일부이거나, 문장 속에 성분명·제품명(첫 단어)이 들어 있으면 일치로 본다
        let mut keywords: Vec<String> = drug.ingredients.clone();
        if let Some(first) = drug.product_name.split(' ').next() {
            keywords.push(first.to_string());
        }
        let name_match = drug.product_name.contains(q)
            || keywords.iter().any(|i| q.contains(i) || i.contains(q));
        for section in &drug.sections {
            if name_match || section.body.contains(q) {
                hits.push(SearchHit {
                    drug_id: drug.id,
                    kind: drug.kind.clone(),
                    product_name: drug.product_name.clone(),
                    section_type: section.section_type.clone(),
                    snippet: section.body.clone(),
                    score: if name_match { 0.9 } else { 0.5 },
                    source: section.source.clone(),
                    match_: if name_match {
                        "name".to_string()
                    } else {
                        "semantic".to_string()
                    },
                    permit_status: None,
                });
            }
        }
    }
    // 점수 높은 순 (같은 점수는 mock 약 순서 유지)
    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits.into_iter().take(top_k).collect()
}

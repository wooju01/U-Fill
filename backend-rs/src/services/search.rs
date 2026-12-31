//! F06 통합 검색. Python `services/search.unified_search`의 대응이다.
//!
//! mock 경로(`MOCK_DRUG_DB=true`)는 글자 포함 여부로 예시 약 8개에서 찾는다.
//! 실DB 경로(`MOCK_DRUG_DB=false`)는 임베딩 + `rag::retriever::SqlRetriever`로 찾고,
//! 제품명 검색이면 공공 API에서 같은 이름을 찾아 저장한 뒤 다시 검색한다
//! (Python `load_by_name` 상당). 실시간 스트리밍(`/search/stream`)은
//! `services/search_stream`에 있다.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::{
    db::PgPool,
    errors::AppError,
    providers::{
        embedding::make_embedding,
        llm::{Llm, make_llm},
        public_data::{animal, dur, e_drug},
    },
    rag::retriever::{Retriever, SqlRetriever},
    repositories::drugs::SqlDrugsRepository,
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
    // 비스트림은 동물도 일반 경로다 (dev `unified_search`에 animal 분기 없음).
    // 동물 전용 흐름은 스트림(`search_stream`)에만 있다.
    if state.settings.is_mock("drug_db") {
        return Ok(mock_search_response(query, kind, top_k));
    }
    real_search(state, query, kind, top_k).await
}

/// 한 번에 받아 오는 최대 건수. Python `drug_loader.FETCH_LIMIT`과 같다.
pub const FETCH_LIMIT: i64 = 30;
/// 공공 API에서 최근에 찾아본 (종류, 제품명) → 찾은 시각. 같은 검색을 짧은 시간에
/// 되풀이해 API를 두드리지 않게 한다. Python `dependencies._looked_up`과 같다.
static LOOKED_UP: LazyLock<Mutex<HashMap<(String, String), Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// 되풀이 조회로 보지 않는 간격(초). Python `LOOKUP_TTL_SECONDS`와 같다.
const LOOKUP_TTL: Duration = Duration::from_secs(600);

/// 제품명 실시간 조회를 시도할 종류. Python `load_by_name`의 `targets`와 같다.
///
/// `human`이면 사람 약만, `animal`이면 동물용 약만, 그 밖(`None`·보조제·식물)은 둘 다 본다.
pub fn load_targets(kind: Option<&str>) -> Vec<&'static str> {
    match kind {
        Some("human") => vec!["human"],
        Some("animal") => vec!["animal"],
        _ => vec!["human", "animal"],
    }
}

/// 공공 API 설정이 하나라도 있는지 (사람: e약은요·DUR, 동물: 검역본부).
/// 없으면 키가 없어 `load_by_name`이 바로 0을 돌려준다 — 오류가 아니라 안내로 떨어진다.
pub fn has_public_api(settings: &crate::config::Settings, kind: Option<&str>) -> bool {
    load_targets(kind).iter().any(|t| match *t {
        "human" => {
            (!settings.e_drug_api_url.is_empty() && !settings.data_go_kr_api_key.is_empty())
                || (!settings.dur_api_url.is_empty() && !settings.dur_api_key.is_empty())
        }
        _ => !settings.animal_api_url.is_empty() && !settings.animal_api_key.is_empty(),
    })
}

/// 공공 API에서 같은 이름의 약을 찾아 DB에 없는 것은 저장한다 (임베딩 없이).
/// 새로 저장한 건수를 돌려준다. Python `load_by_name` 상당.
///
/// - 제품명으로 보이지 않으면 0 (문장 검색은 의미 검색만).
/// - 키가 없거나 짧은 시간에 같은 검색을 되풀이하면 0 (API를 부르지 않음).
/// - API가 잠깐 안 되면 DB에 있는 결과만 보여 주려고 0을 돌려준다 (오류를 내지 않음).
pub async fn load_by_name_real(
    pool: &PgPool,
    settings: &crate::config::Settings,
    query: &str,
    kind: Option<&str>,
) -> usize {
    let name = query.trim();
    if !looks_like_product_name(name) {
        return 0;
    }
    if !has_public_api(settings, kind) {
        return 0;
    }
    // 같은 검색을 짧은 시간에 되풀이하면 API를 부르지 않는다.
    let key = (kind.unwrap_or("all").to_string(), name.to_lowercase());
    {
        let mut seen = LOOKED_UP.lock().expect("잠금 오류");
        if let Some(at) = seen.get(&key)
            && at.elapsed() < LOOKUP_TTL
        {
            return 0;
        }
        seen.insert(key.clone(), Instant::now());
    }
    let repo = SqlDrugsRepository::new(pool.clone());
    let mut saved = 0usize;
    for target in load_targets(kind) {
        if target == "human" {
            saved += load_human_by_name(&repo, settings, name).await;
        } else {
            saved += load_animal_by_name(&repo, settings, name).await;
        }
    }
    saved
}

/// 사람 약을 e약은요·DUR에서 찾아 저장한다. 실패하면 건너뛰고 0을 더한다.
async fn load_human_by_name(
    repo: &SqlDrugsRepository,
    settings: &crate::config::Settings,
    name: &str,
) -> usize {
    let mut saved = 0usize;
    // e약은요를 먼저 둔다 (DUR은 e약은요가 있는 약에 '주의사항'만 보탠다 — Python과 같다).
    if !settings.e_drug_api_url.is_empty() && !settings.data_go_kr_api_key.is_empty() {
        match e_drug::make_e_drug_client(settings) {
            Ok(client) => match client.search_by_name(name, FETCH_LIMIT).await {
                Ok(found) => {
                    saved += store_fetched(repo, found, "human", e_drug::SOURCE).await;
                }
                Err(error) => {
                    tracing::warn!(
                        "공공 API 실시간 조회 실패: {} ({})",
                        e_drug::SOURCE,
                        error.message
                    );
                }
            },
            Err(_) => {}
        }
    }
    if !settings.dur_api_url.is_empty() && !settings.dur_api_key.is_empty() {
        match dur::make_dur_client(settings) {
            Ok(client) => match client.search_by_name(name, FETCH_LIMIT).await {
                Ok(found) => {
                    saved += store_fetched(repo, found, "human", dur::SOURCE).await;
                }
                Err(error) => {
                    tracing::warn!(
                        "공공 API 실시간 조회 실패: {} ({})",
                        dur::SOURCE,
                        error.message
                    );
                }
            },
            Err(_) => {}
        }
    }
    saved
}

/// 동물용 약을 검역본부에서 찾아 저장한다. 실패하면 건너뛰고 0을 더한다.
async fn load_animal_by_name(
    repo: &SqlDrugsRepository,
    settings: &crate::config::Settings,
    name: &str,
) -> usize {
    if settings.animal_api_url.is_empty() || settings.animal_api_key.is_empty() {
        return 0;
    }
    let client = animal::make_animal_client(settings);
    // 최신 자료가 아니면 DB에 없던 약은 '2023 허가 목록에 없음'으로 적는다 (Python과 같다).
    let status = if client.is_latest() {
        animal::LISTED
    } else {
        animal::UNLISTED
    };
    match client.search_by_name(name, FETCH_LIMIT).await {
        Ok(found) => {
            let mut saved = 0usize;
            for mut d in found {
                if d.item_code.is_empty() {
                    continue;
                }
                let has = repo.has_drug(&d.item_code).await.unwrap_or(true);
                if has
                    && repo
                        .has_source(&d.item_code, animal::SOURCE)
                        .await
                        .unwrap_or(true)
                {
                    continue;
                }
                if !has && d.permit_status.is_none() {
                    d.permit_status = Some(status.to_string());
                }
                let repo_drug = crate::ingest::to_repo_drug(d);
                let stored = match repo.sections_to_store(repo_drug, animal::SOURCE).await {
                    Ok(stored) => stored,
                    Err(_) => continue,
                };
                if repo
                    .save_drug("animal", stored, animal::SOURCE, vec![])
                    .await
                    .is_ok()
                {
                    saved += 1;
                }
            }
            saved
        }
        Err(error) => {
            tracing::warn!(
                "공공 API 실시간 조회 실패: {} ({})",
                animal::SOURCE,
                error.message
            );
            0
        }
    }
}

/// 받은 약 중 DB에 없던 것은 저장한다 (임베딩 없이, 제품명 검색에 곧장 나옴).
async fn store_fetched(
    repo: &SqlDrugsRepository,
    found: Vec<crate::providers::public_data::FetchedDrug>,
    kind: &str,
    source: &str,
) -> usize {
    let mut saved = 0usize;
    for d in found {
        if d.item_code.is_empty() {
            continue;
        }
        let has_source = repo.has_source(&d.item_code, source).await.unwrap_or(true);
        if has_source {
            continue;
        }
        let repo_drug = crate::ingest::to_repo_drug(d);
        let stored = match repo.sections_to_store(repo_drug, source).await {
            Ok(stored) => stored,
            Err(_) => continue,
        };
        if repo.save_drug(kind, stored, source, vec![]).await.is_ok() {
            saved += 1;
        }
    }
    saved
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
    let retriever = SqlRetriever::new(pool.clone());
    let owned = q.to_string();
    let mut vectors = embedder.embed(std::slice::from_ref(&owned)).await?;
    let vector = if vectors.is_empty() {
        Vec::new()
    } else {
        vectors.remove(0)
    };
    let found = retriever.search(q, &vector, kind, top_k).await?;
    log_semantic_scores(&found, kind);
    // 공공 API에서 같은 이름의 약을 더 받아 온다 (DB에 일부만 있어도 나머지를 채움).
    // 언제 실제로 API를 부를지(제품명처럼 보이는지, 이미 찾아본 이름인지)는
    // `load_by_name_real`이 정한다. 키가 없거나 실패하면 DB 결과만 쓴다.
    let mut hits = found;
    if load_by_name_real(&pool, &state.settings, q, kind).await > 0 {
        hits = retriever.search(q, &vector, kind, top_k).await?;
    }
    let hits = only_exact_if_any(hits);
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

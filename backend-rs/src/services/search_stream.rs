//! F06 검색 스트림 상태 기계. Python `services/search.unified_search_stream`의 대응이다.
//!
//! 저장된 정보(db) → 공공 API(api) → 의미 검색(semantic) → 설명(answer) → 끝(done) 순서로
//! 사건을 돌려준다. 사건 dict의 순서·키 이름은 Python과 같다.
//! `unified_search` 실경로는 다른 작업자가 `search.rs`에 넣으므로 여기서는 스트림만 둔다.
//! DB 모드가 붙기 전까지는 아래 mock 조회(`mock_stream_deps`)로 돌린다 (sqlx 없음).

use serde_json::{Value, json};

use crate::{
    errors::AppError,
    schemas::search::SearchHit,
    services::{mock_clients::LlmClient, mock_data},
};

/// Python `services/search._SYSTEM`과 같다.
const SYSTEM: &str = "검색된 약 정보만 근거로, 의학적 판단 없이 2문장 이내로 설명하라.";
/// Python `services/search._answer`의 빈 결과 문구와 같다.
const NOT_FOUND: &str = "관련 정보를 찾지 못했습니다.";
/// Python `providers/public_data/dur.SOURCE`와 같다.
pub const DUR_SOURCE: &str = "식약처 DUR";

/// API 하나의 결과: (출처 이름, 검색 결과). 결과가 `None`이면 그 API는 실패·지연으로 건너뛴다.
/// Python `services/search.ApiResult`와 같다.
pub type ApiResult = (String, Option<Vec<SearchHit>>);

/// 저장된 제품명 조회 자리 (Python `retriever.search_by_name` 자리).
pub type SearchByName = fn(&str, Option<&str>, usize) -> Result<Vec<SearchHit>, AppError>;
/// 임베딩 의미 검색 자리 (Python `retriever.search` 자리).
pub type SearchSemantic = fn(&str, Option<&str>, usize) -> Result<Vec<SearchHit>, AppError>;
/// 설명 문장 생성 자리 (Python `_answer` 자리).
pub type GenerateAnswer = fn(&str, &[SearchHit]) -> Result<String, AppError>;
/// 공공 API 조회 자리 (Python `api_search` 자리).
/// 셋째 인자는 DUR만 있는 약을 허가정보로 채울 때의 다시 찾기다 (Python `permit_only`와 같다).
pub type ApiSearch = fn(&str, Option<&str>, bool) -> Vec<ApiResult>;

/// 스트리밍 한 번에 필요한 조회 자리. 함수 포인터라 그대로 들고 다닌다.
pub struct StreamDeps {
    /// 저장된 정보에서 제품명이 그대로 맞는 약을 찾는다.
    pub search_by_name: SearchByName,
    /// 임베딩 의미 검색을 한다.
    pub search_semantic: SearchSemantic,
    /// 찾은 약으로 설명 문장을 만든다.
    pub generate_answer: GenerateAnswer,
    /// 공공 API를 부른다. 없으면 건너뛴다.
    pub api_search: Option<ApiSearch>,
}

/// Python `services/drug_loader.looks_like_product_name`과 같다.
/// 띄어쓰기 없는 짧은 검색어만 제품명으로 보고 API를 부른다 (문장 검색은 의미 검색만).
pub fn looks_like_product_name(query: &str) -> bool {
    let q = query.trim();
    let len = q.chars().count();
    (2..=30).contains(&len) && !q.chars().any(|ch| ch.is_whitespace())
}

/// 미리보기가 DUR에서 온 사람 약이 있는지 (Python `_has_dur_only`와 같다).
fn has_dur_only(hits: &[SearchHit]) -> bool {
    hits.iter()
        .any(|h| h.kind == "human" && h.source == DUR_SOURCE)
}

/// 늦은 API를 건너뛸 때의 안내 문구. Python warning `message`와 같다.
pub fn late_warning(source: &str) -> String {
    format!(
        "{source} 응답이 늦어 화면에는 빼고, 뒤에서 계속 받아 저장합니다. 잠시 뒤 다시 검색하면 나옵니다."
    )
}

/// 사건 한 줄을 만든다. Python `{"type": "hits", "stage": "db", "hits": [...]}`와 같다.
fn hits_event(stage: &str, hits: &[SearchHit]) -> Value {
    json!({"type": "hits", "stage": stage, "hits": hits})
}

/// API 결과 사건. Python `{"type": "hits", "stage": "api", "source": ..., "hits": [...]}`와 같다.
fn api_hits_event(source: &str, hits: &[SearchHit]) -> Value {
    json!({"type": "hits", "stage": "api", "source": source, "hits": hits})
}

/// 설명 사건. Python `{"type": "answer", "answer": ...}`와 같다.
fn answer_event(answer: &str) -> Value {
    json!({"type": "answer", "answer": answer})
}

/// 건너뛴 API 알림. Python `{"type": "warning", "source": ..., "message": ...}`와 같다.
fn warning_event(source: &str) -> Value {
    json!({"type": "warning", "source": source, "message": late_warning(source)})
}

/// 실패 사건. Python `{"type": "error", "code": ..., "message": ...}`와 같다 (앞서 보낸 결과는 그대로 둔다).
fn error_event(error: &AppError) -> Value {
    json!({"type": "error", "code": error.code, "message": error.message})
}

/// 끝 사건. Python `{"type": "done"}`과 같다.
fn done_event() -> Value {
    json!( {"type": "done"})
}

/// 통합 검색 스트림. 사건 순서는 Python `unified_search_stream`과 같다.
/// - 저장된 정보에 제품명이 그대로 맞는 약이 있으면: db → (DUR만 있으면 db 한 번 더) → answer → done
/// - 없으면: api 결과마다 hits(api) → 못 찾았으면 semantic → answer → done
/// - 늦은 API마다 warning, 실패한 단계에서는 error (앞 결과는 둔다)
/// - 문장 검색(띄어쓰기 있음)은 제품명 API로 찾을 수 없어 바로 의미 검색으로 간다
pub fn unified_search_stream(
    query: &str,
    kind: Option<&str>,
    top_k: usize,
    deps: &StreamDeps,
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    // 1) 저장된 정보에서 제품명이 그대로 맞는 약을 먼저 찾는다 (임베딩 없이, 바로).
    let saved: Vec<SearchHit> = match (deps.search_by_name)(query, kind, top_k) {
        Ok(found) => found.into_iter().filter(|h| h.score >= 1.0).collect(),
        Err(error) => {
            out.push(error_event(&error));
            out.push(done_event());
            return out;
        }
    };
    if !saved.is_empty() {
        out.push(hits_event("db", &saved));
        let mut saved = saved;
        // DUR만 있는 약은 약효 분류·성분뿐이라 허가정보를 찾아 채운다. 실패·지연이면 먼저 보여 준 결과 그대로.
        if let Some(api_search) = deps.api_search
            && has_dur_only(&saved)
        {
            let refreshed = api_search(query, kind, true);
            let any_found = refreshed
                .iter()
                .any(|(_, found)| found.as_ref().is_some_and(|hits| !hits.is_empty()));
            if any_found {
                match (deps.search_by_name)(query, kind, top_k) {
                    Ok(again) => {
                        let again: Vec<SearchHit> =
                            again.into_iter().filter(|h| h.score >= 1.0).collect();
                        if !again.is_empty() {
                            saved = again;
                        }
                        out.push(hits_event("db", &saved));
                    }
                    Err(error) => {
                        out.push(error_event(&error));
                        out.push(done_event());
                        return out;
                    }
                }
            }
        }
        match (deps.generate_answer)(query, &saved) {
            Ok(answer) => out.push(answer_event(&answer)),
            Err(error) => out.push(error_event(&error)),
        }
        out.push(done_event());
        return out;
    }
    // 2) 저장된 정보에 없으면 공공 API를 부른다.
    let mut hits: Vec<SearchHit> = Vec::new();
    if let Some(api_search) = deps.api_search {
        for (source, found) in api_search(query, kind, false) {
            match found {
                None => out.push(warning_event(&source)),
                Some(found) => {
                    out.push(api_hits_event(&source, &found));
                    hits.extend(found);
                }
            }
        }
    }
    if hits.is_empty() {
        // API에서 못 찾았거나 늦으면 저장된 정보에서 찾는다.
        // 제품명 검색(띄어쓰기 없는 짧은 단어)은 이름이 비슷한 약(오타 허용)만 — 의미 검색은 제품명에 엉뚱한 약을 낸다.
        // 문장 검색만 의미 검색.
        let found = if looks_like_product_name(query) {
            (deps.search_by_name)(query, kind, top_k)
        } else {
            (deps.search_semantic)(query, kind, top_k)
        };
        match found {
            Ok(found) => {
                hits = found;
            }
            Err(error) => {
                out.push(error_event(&error));
                out.push(done_event());
                return out;
            }
        }
        out.push(hits_event("semantic", &hits));
    }
    let shown: Vec<SearchHit> = hits.into_iter().take(top_k).collect();
    match (deps.generate_answer)(query, &shown) {
        Ok(answer) => out.push(answer_event(&answer)),
        Err(error) => out.push(error_event(&error)),
    }
    out.push(done_event());
    out
}

/// mock 약에서 찾는 자리. `search.rs`의 mock 규칙과 같다.
/// - `exact_only`가 참이면 제품명이 그대로 맞는 것만 점수 1.0으로 돌려준다
///   (Python `search_by_name` + `score >= 1.0` 자리).
/// - 거짓이면 글자 포함 여부로 찾는다 (이름 일치는 0.9, 본문 일치는 0.5).
fn mock_hits(query: &str, kind: Option<&str>, top_k: usize, exact_only: bool) -> Vec<SearchHit> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for drug in mock_data::mock_drugs() {
        if let Some(k) = kind
            && drug.kind != k
        {
            continue;
        }
        // 질문이 이름의 일부이면 일치로 본다 (`search.rs`의 mock과 같은 규칙).
        let mut keywords: Vec<String> = drug.ingredients.clone();
        if let Some(first) = drug.product_name.split(' ').next() {
            keywords.push(first.to_string());
        }
        let name_match = drug.product_name.contains(q)
            || keywords.iter().any(|i| q.contains(i) || i.contains(q));
        if exact_only && !drug.product_name.contains(q) {
            continue;
        }
        for section in &drug.sections {
            if exact_only || name_match || section.body.contains(q) {
                let (score, match_) = if exact_only || name_match {
                    (if exact_only { 1.0 } else { 0.9 }, "name")
                } else {
                    (0.5, "semantic")
                };
                hits.push(SearchHit {
                    drug_id: drug.id,
                    kind: drug.kind.clone(),
                    product_name: drug.product_name.clone(),
                    section_type: section.section_type.clone(),
                    snippet: section.body.clone(),
                    score,
                    source: section.source.clone(),
                    match_: match_.to_string(),
                    permit_status: None,
                });
            }
        }
    }
    // 점수 높은 순 (같은 점수는 mock 약 순서 유지).
    hits.sort_by(|a: &SearchHit, b: &SearchHit| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits.into_iter().take(top_k).collect()
}

/// mock 제품명 조회. DB 모드가 붙기 전까지 `search_by_name` 자리에 둔다.
fn mock_search_by_name(
    query: &str,
    kind: Option<&str>,
    top_k: usize,
) -> Result<Vec<SearchHit>, AppError> {
    Ok(mock_hits(query, kind, top_k, true))
}

/// mock 의미 검색. DB 모드가 붙기 전까지 `search_semantic` 자리에 둔다.
fn mock_search_semantic(
    query: &str,
    kind: Option<&str>,
    top_k: usize,
) -> Result<Vec<SearchHit>, AppError> {
    Ok(mock_hits(query, kind, top_k, false))
}

/// mock 설명. Python `_answer`와 같은 빈 결과 문구를 쓴다.
fn mock_answer(query: &str, hits: &[SearchHit]) -> Result<String, AppError> {
    if hits.is_empty() {
        return Ok(NOT_FOUND.to_string());
    }
    let context: Vec<&str> = hits.iter().map(|h| h.snippet.as_str()).collect();
    Ok(LlmClient::generate(
        SYSTEM,
        &format!("질문: {query}\n근거: {}", context.join(" / ")),
    ))
}

/// mock 경로 기본 조회 묶음. 공공 API는 mock에서 부르지 않는다 (`api_search: None`).
/// 라우터 `GET /api/v1/search/stream`이 쓴다.
pub fn mock_stream_deps() -> StreamDeps {
    StreamDeps {
        search_by_name: mock_search_by_name,
        search_semantic: mock_search_semantic,
        generate_answer: mock_answer,
        api_search: None,
    }
}

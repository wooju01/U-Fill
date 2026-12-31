//! F06 검색 스트림 상태 기계. Python `services/search.unified_search_stream`의 대응이다.
//!
//! 저장된 정보(db) → 공공 API(api) → 효능 낱말(word) → 의미 검색(semantic) → 끝(done) 순서로
//! 사건을 돌려준다. 사건 dict의 순서·키 이름은 Python과 같다.
//! AI 설명(answer)은 내보내지 않는다: 약 50개의 글을 채팅 모델에 넘기면 2분쯤 걸리고,
//! 그동안 다음 검색의 임베딩이 AI 서버에서 기다린다 (Python 결정 그대로).
//! `unified_search` 실경로는 `search.rs`에 있다. mock 모드에서는
//! 아래 mock 조회(`mock_stream_deps`)로 돌리고, DB 모드에서는 실DB 조회
//! (`unified_search_stream_live` + `real_api_search`)로 돌린다.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Value, json};

use crate::{
    errors::AppError,
    rag::retriever::mock_animal_words,
    rules::{animal_query::parse_animal_query, search_phrases::phrase_words, symptoms::SYMPTOMS},
    schemas::search::SearchHit,
    services::{
        mock_clients::LlmClient,
        mock_data,
        search::{
            ANIMAL_BY_CLASS, ANIMAL_NAME_SIMILARITY, ANIMAL_NO_EFFICACY, ANIMAL_SOURCE,
            log_semantic_scores,
        },
    },
};

/// Python `services/search._SYSTEM`과 같다 (mock 설명용으로 둔다).
const SYSTEM: &str = "검색된 약 정보만 근거로, 의학적 판단 없이 2문장 이내로 설명하라.";
/// Python `services/search._answer`의 빈 결과 문구와 같다 (mock 설명용으로 둔다).
const NOT_FOUND: &str = "관련 정보를 찾지 못했습니다.";
/// Python `providers/public_data/dur.SOURCE`와 같다.
pub const DUR_SOURCE: &str = "식약처 DUR";

/// 아직 답이 오지 않은 API (화면은 넘어가고, 뒤에서 기다리며 실패하면 한 번 더 시도한다).
/// Python `services/search.LATE`와 같다.
pub const LATE: &str = "late";

/// API 하나의 결과: (출처 이름, 검색 결과). 결과가 `None`이면 그 API는 다시 시도까지 실패해 건너뛴다.
/// Python `services/search.ApiResult`와 같다.
/// 동기 자리(mock·기존 테스트)는 `None`(실패)만 오고, 실DB 자리(`real_api_search`)는
/// `ApiOutcome`(`Hits`·`Late`·`Failed`)으로 늦음까지 낸다.
pub type ApiResult = (String, Option<Vec<SearchHit>>);

/// 실시간 API 하나의 결과 상태. Python `ApiResult`의 `list | "late" | None`과 같다.
#[derive(Debug)]
pub enum ApiOutcome {
    /// API가 제때 답함 (빈 목록일 수도 있음 — 앞 결과 뒤에 붙임).
    Hits(Vec<SearchHit>),
    /// 답이 늦음 (화면은 넘어가고, 뒤에서 계속 받음). Python `LATE`와 같다.
    Late,
    /// 다시 시도까지 실패함 (건너뜀). 동기 자리의 `None`과 같다.
    Failed,
}

/// 실시간 API 하나의 결과: (출처 이름, 상태). Python `ApiResult`와 같다.
pub type RealApiResult = (String, ApiOutcome);

/// 저장된 제품명 조회 자리 (Python `retriever.search_by_name` 자리).
pub type SearchByName = fn(&str, Option<&str>, usize) -> Result<Vec<SearchHit>, AppError>;
/// 임베딩 의미 검색 자리 (Python `retriever.search` 자리).
pub type SearchSemantic = fn(&str, Option<&str>, usize) -> Result<Vec<SearchHit>, AppError>;
/// 설명 문장 생성 자리 (Python `_answer` 자리).
/// 스트림은 AI 설명을 내보내지 않아 부르지 않는다. mock·호환용으로 둔다.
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
    /// 찾은 약으로 설명 문장을 만든다. 스트림은 부르지 않는다 (mock·호환용).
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

/// 증상 표현 뒤에 붙는 말 ('속쓰'+'림', '가려'+'워요', '두통'+'약', '불면'+'증').
/// Python `_SYMPTOM_TAIL`과 같다.
static SYMPTOM_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:약|증상|증|림|려|릴때|워|움|힘|음|함|해|했어|어|요)*$").expect("정규식 오류")
});

/// 띄어쓰기 없는 검색어가 증상 표현뿐인지 ('속쓰림', '머리아파', '두통약').
/// Python `is_symptom_word`와 같다.
///
/// 다른 글자가 남으면('두통싹정') 약 이름일 수 있어 아니다 — 약 이름 검색은 그대로 제품명으로 찾는다.
pub fn is_symptom_word(query: &str) -> bool {
    let q = query.trim();
    let mut rest = q.to_string();
    for (pattern, _) in SYMPTOMS.iter() {
        rest = pattern.replace_all(&rest, " ").to_string();
    }
    rest != q
        && rest
            .split_whitespace()
            .all(|part| SYMPTOM_TAIL.is_match(part))
}

/// 증상 낱말 검색어를 설명서의 말로 ('머리아파' → ['두통']). Python `_symptom_words`와 같다.
pub fn symptom_words(query: &str) -> Vec<String> {
    let mut words = Vec::new();
    for (pattern, term) in SYMPTOMS.iter() {
        if pattern.is_match(query) && !words.iter().any(|w: &String| w == term) {
            words.push(term.to_string());
        }
    }
    words
}

/// 띄어쓰기 없는 검색어가 저장된 사람 약의 효능 글에 나오는 말이면 그 말 ('심근경색', '고혈압약' → '고혈압').
/// Python `_efficacy_word`와 같다.
///
/// adapt: Python은 검색기(`retriever.is_efficacy_word`)를 직접 부르지만 동기 `StreamDeps` 자리에는
/// 효능 낱말 조회가 없어 확인할 일을 closure로 받는다. 실DB 연결 때 검색기 자리를 붙인다.
pub fn efficacy_word(query: &str, is_efficacy_word: impl Fn(&str) -> bool) -> Option<String> {
    let q = query.trim();
    if !looks_like_product_name(q) {
        return None;
    }
    // 병 이름 뒤에 붙는 말 ('고혈압'+'약', '골다공증'+'치료제'). Python `_DISEASE_TAIL`과 같다.
    let word = q
        .strip_suffix("치료제")
        .or_else(|| q.strip_suffix("치료약"))
        .or_else(|| q.strip_suffix("약"))
        .unwrap_or(q);
    if word.chars().count() >= 2 && is_efficacy_word(word) {
        Some(word.to_string())
    } else {
        None
    }
}

/// `quick_search`가 실패하면(시간 초과 등) 한 번만 더 부른다 (스트리밍 검색용).
/// 두 번째도 실패하면 그 오류를 낸다. Python `drug_loader.quick_search_with_retry`와 같다.
///
/// adapt: Python은 `NameApi`를 받지만 Rust에는 제품명 실시간 조회(`drug_loader`)가 아직 없어
/// 부를 일을 closure로 받는다. 실DB 연결 때 API 자리에 붙이고, 늦은 결과의 뒤끝 저장도 그때 잇는다.
pub fn quick_search_with_retry<T, E: std::fmt::Debug>(
    source: &str,
    mut call: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
    match call() {
        ok @ Ok(_) => ok,
        Err(error) => {
            // AppError 문구에는 키가 든 요청 주소가 없다. 다른 오류는 내용을 모르니 종류만 남긴다.
            tracing::warn!("공공 API 한 번 더 시도: {} ({:?})", source, error);
            call()
        }
    }
}

/// 늦거나 실패한 API의 화면 안내. Python `_api_warning`과 같다.
/// 뒤에서도 못 받을 수 있으니 '다시 검색하면 나온다'고 약속하지 않는다.
pub fn api_warning(source: &str, late: bool) -> Value {
    let message = if late {
        format!(
            "{source} 서버의 답이 늦어지고 있어요. 조금 더 기다려 보고, 실패하면 한 번 더 시도할게요. \
             약을 찾으면 다음 검색부터 보여요."
        )
    } else {
        format!("{source}에서 한 번 더 시도했지만 답을 받지 못했어요.")
    };
    json!({"type": "warning", "source": source, "message": message})
}

/// 사건 한 줄을 만든다. Python `{"type": "hits", "stage": "db", "hits": [...]}`와 같다.
fn hits_event(stage: &str, hits: &[SearchHit]) -> Value {
    json!({"type": "hits", "stage": stage, "hits": hits})
}

/// API 결과 사건. Python `{"type": "hits", "stage": "api", "source": ..., "hits": [...]}`와 같다.
fn api_hits_event(source: &str, hits: &[SearchHit]) -> Value {
    json!({"type": "hits", "stage": "api", "source": source, "hits": hits})
}

/// 실패 사건. Python `{"type": "error", "code": ..., "message": ...}`와 같다 (앞서 보낸 결과는 그대로 둔다).
fn error_event(error: &AppError) -> Value {
    json!({"type": "error", "code": error.code, "message": error.message})
}

/// 끝 사건. Python `{"type": "done"}`과 같다.
fn done_event() -> Value {
    json!( {"type": "done"})
}

/// 동물용 약 검색. Python `_animal_stream`과 같다.
///
/// 효능 글이 없어 의미 검색을 하면 상관없는 약이 나오므로 제품명·성분에 적힌 글자로만 찾는다.
/// 제품명이 맞는 약 → 성분에 적힌 약·약 종류('항생제')의 성분이 든 약 → (한 낱말이면) 공공 API → 비슷한 제품명(오타).
///
/// adapt: 동기 자리라 동물 낱말 조회는 mock 자료(`mock_animal_words`)에서 찾는다. 실DB 연결 때 검색기 자리를 붙인다.
fn animal_search_stream(query: &str, top_k: usize, deps: &StreamDeps) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let parsed = parse_animal_query(query);
    let one_word = looks_like_product_name(query);
    let named: Vec<SearchHit> = match (deps.search_by_name)(query, Some("animal"), top_k) {
        Ok(found) => found.into_iter().filter(|h| h.score >= 1.0).collect(),
        Err(error) => {
            out.push(error_event(&error));
            out.push(done_event());
            return out;
        }
    };
    let named_empty = named.is_empty();
    let seen: HashSet<i64> = named.iter().map(|h| h.drug_id).collect();
    let mut written = mock_animal_words(&mock_data::mock_drugs(), &parsed, top_k);
    written.retain(|h| !seen.contains(&h.drug_id));
    let mut hits = named;
    hits.extend(written);
    hits.truncate(top_k);
    if !hits.is_empty() {
        out.push(hits_event("db", &hits));
        if !parsed.classes.is_empty() {
            let mut message = ANIMAL_BY_CLASS.to_string();
            if hits.len() >= top_k {
                message = format!(
                    "맞는 약이 많아 {top_k}개까지만 보여 드려요. 성분 이름으로 검색하면 더 좁혀 볼 수 있어요. {message}"
                );
            }
            out.push(json!({"type": "warning", "source": ANIMAL_SOURCE, "message": message}));
        } else if named_empty && !one_word {
            out.push(
                json!({"type": "warning", "source": ANIMAL_SOURCE, "message": ANIMAL_NO_EFFICACY}),
            );
        }
        out.push(done_event());
        return out;
    }
    if let Some(api_search) = deps.api_search
        && parsed.classes.is_empty()
    {
        for (source, found) in api_search(query, Some("animal"), false) {
            match found {
                None => out.push(api_warning(&source, false)),
                Some(found) => {
                    out.push(api_hits_event(&source, &found));
                    hits.extend(found);
                }
            }
        }
    }
    if hits.is_empty() {
        let least = if one_word {
            0.0
        } else {
            ANIMAL_NAME_SIMILARITY
        };
        match (deps.search_by_name)(query, Some("animal"), top_k) {
            Ok(found) => {
                hits = found.into_iter().filter(|h| h.score >= least).collect();
            }
            Err(error) => {
                out.push(error_event(&error));
                out.push(done_event());
                return out;
            }
        }
        out.push(hits_event("semantic", &hits));
        if hits.is_empty() || !one_word {
            out.push(
                json!({"type": "warning", "source": ANIMAL_SOURCE, "message": ANIMAL_NO_EFFICACY}),
            );
        }
    }
    out.push(done_event());
    out
}

/// 통합 검색 스트림. 사건 순서는 Python `unified_search_stream`과 같다.
/// - 저장된 정보에 제품명이 그대로 맞는 약이 있으면: db → (DUR만 있으면 db 한 번 더) → done
/// - 없으면: api 결과마다 hits(api) → 못 찾았으면 word(효능 글 일치) → semantic → done
/// - 실패한 API마다 warning, 실패한 단계에서는 error (앞 결과는 둔다)
/// - 문장 검색(띄어쓰기 있는 검색어)과 증상 낱말('속쓰림')·효능 글에 나오는 병 이름('심근경색')은
///   제품명 API로 찾을 수 없어 저장된 정보에서 바로 찾는다
/// - 의미 검색의 임베딩은 AI 서버를 쓰므로 AI 채팅이 답을 쓰는 동안 몇 분씩 기다릴 수 있다.
///   그래서 글에 적힌 약(word)을 먼저 보낸다
/// - AI 설명은 만들지 않는다 (done만)
/// - adapt: `StreamDeps`에 효능 낱말 조회(`is_efficacy_word`·`search_by_efficacy_words`) 자리가 없어
///   질병 낱말의 API 건너뜀은 실DB 연결 때 붙인다. word 분리는 의미 검색이 돌려준 `word` 일치에서 한다.
pub fn unified_search_stream(
    query: &str,
    kind: Option<&str>,
    top_k: usize,
    deps: &StreamDeps,
) -> Vec<Value> {
    // 동물용 약은 효능 글이 없어 따로 찾는다. Python `unified_search_stream`의 animal 분기와 같다.
    if kind == Some("animal") {
        return animal_search_stream(query, top_k, deps);
    }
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
            let mut filled = false;
            for (source, found) in api_search(query, kind, true) {
                match found {
                    // 그 API가 실패했거나 응답이 늦어 건너뜀 (먼저 보여 준 결과는 그대로 둔다)
                    None => out.push(api_warning(&source, false)),
                    Some(found) => {
                        if !found.is_empty() {
                            filled = true;
                        }
                    }
                }
            }
            if filled {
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
        out.push(done_event());
        return out;
    }
    // 2) 저장된 정보에 없으면 공공 API를 부른다. 증상 낱말·돌려 말한 증상 문장은 약 이름이 아니라서 부르지 않는다.
    let mut hits: Vec<SearchHit> = Vec::new();
    let symptom = is_symptom_word(query);
    let phrase = if symptom {
        Vec::new()
    } else {
        phrase_words(query)
    };
    if let Some(api_search) = deps.api_search
        && !symptom
        && phrase.is_empty()
    {
        for (source, found) in api_search(query, kind, false) {
            match found {
                // 그 API가 실패했거나 응답이 늦어 건너뜀 (나머지 결과는 그대로)
                None => out.push(api_warning(&source, false)),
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
        // 문장과 증상 낱말만 의미 검색.
        if looks_like_product_name(query) && !symptom && phrase.is_empty() {
            match (deps.search_by_name)(query, kind, top_k) {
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
        } else {
            // 증상 낱말이면 설명서의 말로 바꾼다 ('머리아파' → ['두통']).
            // 돌려 말한 문장은 바꾼 낱말로 찾는다 ('차만 타면 속이 울렁거려요' → ['멀미']).
            // 질병 낱말 분리는 실DB 연결 때 붙인다.
            let words = if symptom {
                symptom_words(query)
            } else {
                phrase.clone()
            };
            let found = match (deps.search_semantic)(query, kind, top_k) {
                Ok(found) => found,
                Err(error) => {
                    out.push(error_event(&error));
                    out.push(done_event());
                    return out;
                }
            };
            // 글에 적힌 약(word)을 먼저 보낸다 (AI 서버를 기다리지 않고 바로).
            // 동기 자리에는 효능 낱말 조회가 따로 없어 의미 검색이 돌려준 `word` 일치를 분리한다.
            let mut written = Vec::new();
            let mut rest = Vec::new();
            for h in found {
                if !words.is_empty() && h.match_ == "word" {
                    written.push(h);
                } else {
                    rest.push(h);
                }
            }
            if !written.is_empty() {
                let written: Vec<SearchHit> = written.into_iter().take(top_k).collect();
                out.push(hits_event("word", &written));
                if written.len() >= top_k {
                    // 자리가 다 찼으면 의미 검색(AI 서버)이 필요 없다
                    out.push(done_event());
                    return out;
                }
                let mut seen: HashSet<i64> = written.iter().map(|h| h.drug_id).collect();
                let mut merged = written;
                for h in rest {
                    // 남은 자리는 뜻이 가까운 약으로. 이름만 비슷한 약('아토피' → '아토미겔')은 뺀다.
                    if h.match_ == "semantic" && seen.insert(h.drug_id) {
                        merged.push(h);
                        if merged.len() >= top_k {
                            break;
                        }
                    }
                }
                merged.truncate(top_k);
                log_semantic_scores(&merged, kind);
                out.push(hits_event("semantic", &merged));
            } else {
                log_semantic_scores(&rest, kind);
                out.push(hits_event("semantic", &rest));
            }
        }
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
/// 스트림은 부르지 않는다 (mock·호환용으로 둔다).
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

/// 스트리밍에서 API 하나당 받아 오는 최대 건수. Python `STREAM_FETCH_LIMIT`과 같다.
pub const STREAM_FETCH_LIMIT: i64 = 50;
/// 스트리밍에서 API 응답을 기다리는 최대 시간. 넘으면 건너뛰고 늦음 안내를 낸다.
/// Python `STREAM_API_TIMEOUT`과 같다.
pub const STREAM_API_TIMEOUT: Duration = Duration::from_secs(10);

/// 최근 스트리밍에서 제때 응답한 API 결과 (출처, 검색어) → (시각, 결과).
/// 실패·지연한 API는 다음 검색에서 다시 부른다. Python `_stream_cache`와 같다.
static STREAM_CACHE: LazyLock<Mutex<HashMap<(String, String), (Instant, Vec<SearchHit>)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// 스트리밍 결과 기억 간격. Python `LOOKUP_TTL_SECONDS`와 같다.
const STREAM_CACHE_TTL: Duration = Duration::from_secs(600);

/// 저장된 결과에서 이미 보여 준 약을 뺀 것만 돌려준다 (같은 검색의 API끼리 겹치지 않게).
/// Python `call_apis`의 `seen`과 같다.
fn fresh_hits(source: &str, name: &str, seen: &mut HashSet<i64>) -> Option<Vec<SearchHit>> {
    let key = (source.to_string(), name.to_lowercase());
    let cache = STREAM_CACHE.lock().expect("잠금 오류");
    let (at, hits) = cache.get(&key)?;
    if at.elapsed() > STREAM_CACHE_TTL {
        return None;
    }
    let fresh: Vec<SearchHit> = hits
        .iter()
        .filter(|h| !seen.contains(&h.drug_id))
        .cloned()
        .collect();
    Some(fresh)
}

/// API 하나의 결과를 잠깐 기억한다. 허가정보의 빈 결과는 '없음'과 '조회 실패'를
/// 구분할 수 없어 기억하지 않는다. Python `_remember_stream`과 같다.
fn remember_stream(source: &str, name: &str, hits: &[SearchHit]) {
    if hits.is_empty() && source == crate::providers::drug_label::PERMIT_SOURCE {
        return;
    }
    let mut cache = STREAM_CACHE.lock().expect("잠금 오류");
    cache.insert(
        (source.to_string(), name.to_lowercase()),
        (Instant::now(), hits.to_vec()),
    );
}

/// API에서 받은 약 → 화면에 보여 줄 검색 결과 (효능 항목이 있으면 그것을 미리보기로).
/// Python `dependencies._to_hit`과 같다.
fn to_live_hit(
    drug: &crate::providers::public_data::FetchedDrug,
    drug_id: i64,
    kind: &str,
    source: &str,
) -> SearchHit {
    let section = drug
        .sections
        .iter()
        .find(|s| s.section_type == "효능")
        .or_else(|| drug.sections.first());
    let (section_type, snippet) = match section {
        Some(s) => (
            s.section_type.clone(),
            s.body.chars().take(300).collect::<String>(),
        ),
        None => ("효능".to_string(), String::new()),
    };
    SearchHit {
        drug_id,
        kind: kind.to_string(),
        product_name: drug.product_name.clone(),
        section_type,
        snippet,
        score: 1.0,
        source: source.to_string(),
        match_: "name".to_string(),
        permit_status: drug.permit_status.clone(),
    }
}

/// 허가정보 설명서를 적재와 같은 모양으로 바꾼다. 같은 항목은 줄을 바꿔 하나로 합친다.
/// Python `drug_loader.label_to_fetched`와 같다.
fn label_to_provider(
    label: &crate::providers::drug_label::DrugLabel,
) -> crate::providers::public_data::FetchedDrug {
    let mut merged: HashMap<String, Vec<String>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for s in &label.sections {
        if !merged.contains_key(&s.section_type) {
            order.push(s.section_type.clone());
        }
        merged
            .entry(s.section_type.clone())
            .or_default()
            .push(s.body.clone());
    }
    let sections: Vec<crate::schemas::drugs::DrugSection> = order
        .into_iter()
        .map(|t| {
            let body = merged.remove(&t).unwrap_or_default().join("\n");
            crate::schemas::drugs::DrugSection {
                section_type: t,
                body,
                source: label.source.clone(),
            }
        })
        .collect();
    crate::providers::public_data::FetchedDrug {
        item_code: label.item_code.clone(),
        product_name: label.product_name.clone(),
        company_name: if label.company_name.is_empty() {
            None
        } else {
            Some(label.company_name.clone())
        },
        image_url: label.image_url.clone(),
        updated_at: label.updated_at,
        sections,
        ingredients: label.ingredients.clone(),
        efficacy_group: None,
        etc_otc: if label.etc_otc.is_empty() {
            None
        } else {
            Some(label.etc_otc.clone())
        },
        narcotic_kind: label.narcotic.clone(),
        permit_status: None,
    }
}

/// 받은 약 중 DB에 없던 것은 저장하고, 모두에 DB id를 붙여 돌려준다.
/// Python `drug_loader.save_fetched` 상당 (스트리밍용, 임베딩 없이 저장).
async fn store_live_fetched(
    repo: &crate::repositories::drugs::SqlDrugsRepository,
    fetched: Vec<crate::providers::public_data::FetchedDrug>,
    kind: &str,
    source: &str,
) -> Vec<(crate::providers::public_data::FetchedDrug, i64)> {
    let mut shown = Vec::new();
    for d in fetched {
        if d.item_code.is_empty() {
            continue;
        }
        // e약은요가 있는 약에는 허가정보를 넣지 않는다 (채팅 저장과 같은 규칙).
        let skip = source == crate::providers::drug_label::PERMIT_SOURCE
            && repo
                .has_source(&d.item_code, crate::repositories::drugs::PRIMARY_SOURCE)
                .await
                .unwrap_or(false);
        if !skip && !repo.has_source(&d.item_code, source).await.unwrap_or(true) {
            let repo_drug = crate::ingest::to_repo_drug(d.clone());
            let stored = match repo.sections_to_store(repo_drug, source).await {
                Ok(stored) => stored,
                Err(_) => {
                    // 저장에 실패하면 그 약만 건너뛴다 (DB 오류를 API 실패로 알리지 않음).
                    continue;
                }
            };
            if repo.save_drug(kind, stored, source, vec![]).await.is_err() {
                continue;
            }
        }
        if let Ok(Some(id)) = repo.drug_id(&d.item_code).await {
            shown.push((d, id));
        }
    }
    shown
}

/// 공공 API 실시간 조회. Python `dependencies.api_search_dep.search` 상당.
///
/// - 제품명으로 보이지 않으면 빈 목록 (문장 검색은 의미 검색만).
/// - 키가 없으면 빈 목록 (오류가 아니라 DB 결과로 떨어지게).
/// - API마다 10초 안에 오지 않으면 `Late`, 실패하면 `Failed`로 낸다.
/// - `permit_only`가 참이면 DUR만 있는 약을 허가정보로 채울 때의 다시 찾기다.
pub async fn real_api_search(
    pool: &crate::db::PgPool,
    settings: &crate::config::Settings,
    query: &str,
    kind: Option<&str>,
    permit_only: bool,
) -> Vec<RealApiResult> {
    let name = query.trim();
    if !looks_like_product_name(name) {
        return Vec::new();
    }
    let targets = crate::services::search::load_targets(kind);
    let repo = crate::repositories::drugs::SqlDrugsRepository::new(pool.clone());
    let mut out: Vec<RealApiResult> = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();

    // 같은 검색을 최근에 제때 응답한 API는 그때 결과를 바로 보여 준다.
    // Python `call_apis` 앞부분의 캐시와 같다.
    let mut pending_sources: Vec<&str> = Vec::new();
    if permit_only {
        if targets.contains(&"human")
            && let Some(cached) =
                fresh_hits(crate::providers::drug_label::PERMIT_SOURCE, name, &mut seen)
        {
            seen.extend(cached.iter().map(|h| h.drug_id));
            out.push((
                crate::providers::drug_label::PERMIT_SOURCE.to_string(),
                ApiOutcome::Hits(cached),
            ));
            return out;
        }
        if targets.contains(&"human") {
            pending_sources.push(crate::providers::drug_label::PERMIT_SOURCE);
        }
    } else {
        // 사람 약은 허가정보를 먼저 부르고, 결과가 없을 때만 e약은요·DUR을 찾는다.
        // 동물용 약은 검역본부만 본다. Python `search`의 순서와 같다.
        let mut first: Vec<&str> = Vec::new();
        if targets.contains(&"human") {
            first.push(crate::providers::drug_label::PERMIT_SOURCE);
        }
        if targets.contains(&"animal") {
            first.push(crate::providers::public_data::animal::SOURCE);
        }
        for source in &first {
            if let Some(cached) = fresh_hits(source, name, &mut seen) {
                seen.extend(cached.iter().map(|h| h.drug_id));
                out.push((source.to_string(), ApiOutcome::Hits(cached)));
            } else {
                pending_sources.push(source);
            }
        }
        // 캐시만으로 결과가 없으면 사람 약은 e약은요·DUR까지 본다.
        if out.iter().all(|(_, o)| match o {
            ApiOutcome::Hits(h) => h.is_empty(),
            _ => true,
        }) && targets.contains(&"human")
        {
            for source in [
                crate::providers::public_data::e_drug::SOURCE,
                crate::providers::public_data::dur::SOURCE,
            ] {
                if let Some(cached) = fresh_hits(source, name, &mut seen) {
                    seen.extend(cached.iter().map(|h| h.drug_id));
                    out.push((source.to_string(), ApiOutcome::Hits(cached)));
                } else if !pending_sources.contains(&source) {
                    pending_sources.push(source);
                }
            }
            // 캐시에서 이미 결과가 있으면 새로 부를 것은 허가정보·동물만 남긴다.
            // (Python은 `seen`이 비었을 때만 `apis["human"]`을 부른다.)
            let has_cached = out.iter().any(|(_, o)| match o {
                ApiOutcome::Hits(h) => !h.is_empty(),
                _ => false,
            });
            if has_cached {
                pending_sources.retain(|s| {
                    *s == crate::providers::drug_label::PERMIT_SOURCE
                        || *s == crate::providers::public_data::animal::SOURCE
                });
                // e약은요·DUR 캐시는 이미 out에 들어 있다.
                if pending_sources.is_empty() {
                    return out;
                }
                // 아래에서 대기 중인 것만 부른다.
                let mut only_pending = Vec::new();
                std::mem::swap(&mut out, &mut only_pending);
                // 캐시 결과는 그대로 두고, 대기 중인 API만 이어서 부른다.
                out = only_pending;
            } else {
                // 캐시에 결과가 없으면 대기 중인 것을 모두 부른다 — 단, e약은요·DUR은
                // 허가정보·동물이 끝난 뒤 결과가 없을 때만 부른다 (아래 순서대로).
                // 지금은 허가정보·동물만 먼저 부르고, 없으면 e약은요·DUR을 잇는다.
                let human_extra = [
                    crate::providers::public_data::e_drug::SOURCE,
                    crate::providers::public_data::dur::SOURCE,
                ];
                let mut first_pending: Vec<&str> = pending_sources
                    .iter()
                    .copied()
                    .filter(|s| !human_extra.contains(s))
                    .collect();
                let mut second_pending: Vec<&str> = pending_sources
                    .iter()
                    .copied()
                    .filter(|s| human_extra.contains(s))
                    .collect();
                // 먼저 허가정보·동물을 부른다.
                for source in first_pending.drain(..) {
                    call_one_source(&repo, settings, &mut seen, &mut out, source, name).await;
                }
                let has_first = out.iter().any(|(_, o)| match o {
                    ApiOutcome::Hits(h) => !h.is_empty(),
                    _ => false,
                });
                if !has_first {
                    for source in second_pending.drain(..) {
                        call_one_source(&repo, settings, &mut seen, &mut out, source, name).await;
                    }
                }
                return out;
            }
        } else if pending_sources.is_empty() {
            return out;
        }
    }

    for source in pending_sources {
        call_one_source(&repo, settings, &mut seen, &mut out, source, name).await;
    }
    out
}

/// 출처 하나를 부르고 결과를 `out`에 붙인다. 10초 안에 오지 않으면 늦음(`Late`),
/// 실패하면 실패(`Failed`)로 낸다. Python `call_apis`의 한 바퀴와 같다.
async fn call_one_source(
    repo: &crate::repositories::drugs::SqlDrugsRepository,
    settings: &crate::config::Settings,
    seen: &mut HashSet<i64>,
    out: &mut Vec<RealApiResult>,
    source: &str,
    name: &str,
) {
    if source == crate::providers::drug_label::PERMIT_SOURCE {
        // 키가 없으면 부르지 않는다 (오류가 아니라 건너뜀 — Python `permit_apis` 빈 목록과 같다).
        if settings.drug_permit_api_url.is_empty() || settings.data_go_kr_api_key.is_empty() {
            return;
        }
        let client = crate::providers::drug_label::make_permit_search(settings);
        let fut = client.search_permit(name, STREAM_FETCH_LIMIT);
        match tokio::time::timeout(STREAM_API_TIMEOUT, fut).await {
            Err(_) => {
                tracing::warn!("공공 API 응답이 늦어 뒤에서 받음: {}", source);
                out.push((source.to_string(), ApiOutcome::Late));
            }
            Ok(None) => {
                tracing::warn!("공공 API 실시간 조회 실패: {}", source);
                out.push((source.to_string(), ApiOutcome::Failed));
            }
            Ok(Some(found)) => {
                let fetched: Vec<crate::providers::public_data::FetchedDrug> =
                    found.labels.iter().map(label_to_provider).collect();
                let shown = store_live_fetched(repo, fetched, "human", source).await;
                let all: Vec<SearchHit> = shown
                    .iter()
                    .map(|(d, id)| to_live_hit(d, *id, "human", source))
                    .collect();
                remember_stream(source, name, &all);
                let fresh: Vec<SearchHit> =
                    all.into_iter().filter(|h| seen.insert(h.drug_id)).collect();
                out.push((source.to_string(), ApiOutcome::Hits(fresh)));
            }
        }
        return;
    }
    if source == crate::providers::public_data::e_drug::SOURCE {
        if settings.e_drug_api_url.is_empty() || settings.data_go_kr_api_key.is_empty() {
            return;
        }
        let client = match crate::providers::public_data::e_drug::make_e_drug_client(settings) {
            Ok(client) => client,
            Err(_) => return,
        };
        let fut = client.search_by_name(name, STREAM_FETCH_LIMIT);
        match tokio::time::timeout(STREAM_API_TIMEOUT, fut).await {
            Err(_) => {
                tracing::warn!("공공 API 응답이 늦어 뒤에서 받음: {}", source);
                out.push((source.to_string(), ApiOutcome::Late));
            }
            Ok(Err(_)) => {
                tracing::warn!("공공 API 실시간 조회 실패: {}", source);
                out.push((source.to_string(), ApiOutcome::Failed));
            }
            Ok(Ok(found)) => {
                let shown = store_live_fetched(repo, found, "human", source).await;
                let all: Vec<SearchHit> = shown
                    .iter()
                    .map(|(d, id)| to_live_hit(d, *id, "human", source))
                    .collect();
                remember_stream(source, name, &all);
                let fresh: Vec<SearchHit> =
                    all.into_iter().filter(|h| seen.insert(h.drug_id)).collect();
                out.push((source.to_string(), ApiOutcome::Hits(fresh)));
            }
        }
        return;
    }
    if source == crate::providers::public_data::dur::SOURCE {
        if settings.dur_api_url.is_empty() || settings.dur_api_key.is_empty() {
            return;
        }
        let client = match crate::providers::public_data::dur::make_dur_client(settings) {
            Ok(client) => client,
            Err(_) => return,
        };
        // 스트리밍은 목록만 먼저 보여 주고(빠름), 유형별 상세는 뒤에서 채운다 — Python `quick`과 같다.
        let fut = client.search_list(name, STREAM_FETCH_LIMIT);
        match tokio::time::timeout(STREAM_API_TIMEOUT, fut).await {
            Err(_) => {
                tracing::warn!("공공 API 응답이 늦어 뒤에서 받음: {}", source);
                out.push((source.to_string(), ApiOutcome::Late));
            }
            Ok(Err(_)) => {
                tracing::warn!("공공 API 실시간 조회 실패: {}", source);
                out.push((source.to_string(), ApiOutcome::Failed));
            }
            Ok(Ok(found)) => {
                let shown = store_live_fetched(repo, found, "human", source).await;
                let all: Vec<SearchHit> = shown
                    .iter()
                    .map(|(d, id)| to_live_hit(d, *id, "human", source))
                    .collect();
                remember_stream(source, name, &all);
                let fresh: Vec<SearchHit> =
                    all.into_iter().filter(|h| seen.insert(h.drug_id)).collect();
                out.push((source.to_string(), ApiOutcome::Hits(fresh)));
            }
        }
        return;
    }
    if source == crate::providers::public_data::animal::SOURCE {
        if settings.animal_api_url.is_empty() || settings.animal_api_key.is_empty() {
            return;
        }
        let client = crate::providers::public_data::animal::make_animal_client(settings);
        let status = if client.is_latest() {
            crate::providers::public_data::animal::LISTED
        } else {
            crate::providers::public_data::animal::UNLISTED
        };
        let fut = client.search_by_name(name, STREAM_FETCH_LIMIT);
        match tokio::time::timeout(STREAM_API_TIMEOUT, fut).await {
            Err(_) => {
                tracing::warn!("공공 API 응답이 늦어 뒤에서 받음: {}", source);
                out.push((source.to_string(), ApiOutcome::Late));
            }
            Ok(Err(_)) => {
                tracing::warn!("공공 API 실시간 조회 실패: {}", source);
                out.push((source.to_string(), ApiOutcome::Failed));
            }
            Ok(Ok(found)) => {
                let mut to_store = Vec::new();
                for mut d in found {
                    if d.item_code.is_empty() {
                        continue;
                    }
                    let has = repo.has_drug(&d.item_code).await.unwrap_or(true);
                    if !has && d.permit_status.is_none() {
                        d.permit_status = Some(status.to_string());
                    }
                    to_store.push(d);
                }
                let shown = store_live_fetched(repo, to_store, "animal", source).await;
                let all: Vec<SearchHit> = shown
                    .iter()
                    .map(|(d, id)| to_live_hit(d, *id, "animal", source))
                    .collect();
                remember_stream(source, name, &all);
                let fresh: Vec<SearchHit> =
                    all.into_iter().filter(|h| seen.insert(h.drug_id)).collect();
                out.push((source.to_string(), ApiOutcome::Hits(fresh)));
            }
        }
    }
}

/// 저장된 병 이름에서 질병 꼬리를 뗀 낱말이 효능 글에 나오는지 실DB에서 확인한다.
/// Python `_efficacy_word`와 같다. DB 실패는 오류로 돌려준다 (안내가 아니라 error 사건).
async fn efficacy_word_live<R>(retriever: &R, query: &str) -> Result<Option<String>, AppError>
where
    R: crate::rag::retriever::Retriever + Sync,
{
    let q = query.trim();
    if !looks_like_product_name(q) {
        return Ok(None);
    }
    let word = q
        .strip_suffix("치료제")
        .or_else(|| q.strip_suffix("치료약"))
        .or_else(|| q.strip_suffix("약"))
        .unwrap_or(q);
    if word.chars().count() < 2 {
        return Ok(None);
    }
    if retriever.is_efficacy_word(word).await? {
        Ok(Some(word.to_string()))
    } else {
        Ok(None)
    }
}

/// 동물용 약 실DB 검색. Python `_animal_stream`과 같다.
///
/// 효능 글이 없어 의미 검색을 하면 상관없는 약이 나오므로 제품명·성분에 적힌 글자로만 찾는다.
/// 제품명이 맞는 약 → 성분에 적힌 약·약 종류의 성분이 든 약 → (한 낱말이면) 공공 API → 비슷한 제품명(오타).
async fn animal_stream_live<R, F, Fut>(
    retriever: &R,
    query: &str,
    top_k: usize,
    api_search: Option<F>,
) -> Vec<Value>
where
    R: crate::rag::retriever::Retriever + Sync,
    F: Fn(String, Option<String>, bool) -> Fut + Send + Sync,
    Fut: Future<Output = Vec<RealApiResult>> + Send,
{
    let mut out: Vec<Value> = Vec::new();
    let parsed = parse_animal_query(query);
    let one_word = looks_like_product_name(query);
    let named: Vec<SearchHit> = match retriever.search_by_name(query, Some("animal"), top_k).await {
        Ok(found) => found.into_iter().filter(|h| h.score >= 1.0).collect(),
        Err(error) => {
            out.push(error_event(&error));
            out.push(done_event());
            return out;
        }
    };
    let named_empty = named.is_empty();
    let seen: HashSet<i64> = named.iter().map(|h| h.drug_id).collect();
    let written: Vec<SearchHit> = match retriever.search_animal_words(&parsed, top_k).await {
        Ok(found) => found
            .into_iter()
            .filter(|h| !seen.contains(&h.drug_id))
            .collect(),
        Err(error) => {
            out.push(error_event(&error));
            out.push(done_event());
            return out;
        }
    };
    let mut hits = named;
    hits.extend(written);
    hits.truncate(top_k);
    if !hits.is_empty() {
        out.push(hits_event("db", &hits));
        if !parsed.classes.is_empty() {
            let mut message = ANIMAL_BY_CLASS.to_string();
            if hits.len() >= top_k {
                message = format!(
                    "맞는 약이 많아 {top_k}개까지만 보여 드려요. 성분 이름으로 검색하면 더 좁혀 볼 수 있어요. {message}"
                );
            }
            out.push(json!({"type": "warning", "source": ANIMAL_SOURCE, "message": message}));
        } else if named_empty && !one_word {
            out.push(
                json!({"type": "warning", "source": ANIMAL_SOURCE, "message": ANIMAL_NO_EFFICACY}),
            );
        }
        out.push(done_event());
        return out;
    }
    if let Some(api_search) = api_search.as_ref()
        && parsed.classes.is_empty()
    {
        for (source, outcome) in
            api_search(query.to_string(), Some("animal".to_string()), false).await
        {
            match outcome {
                ApiOutcome::Late => out.push(api_warning(&source, true)),
                ApiOutcome::Failed => out.push(api_warning(&source, false)),
                ApiOutcome::Hits(found) => {
                    out.push(api_hits_event(&source, &found));
                    hits.extend(found);
                }
            }
        }
    }
    if hits.is_empty() {
        let least = if one_word {
            0.0
        } else {
            ANIMAL_NAME_SIMILARITY
        };
        match retriever.search_by_name(query, Some("animal"), top_k).await {
            Ok(found) => {
                hits = found.into_iter().filter(|h| h.score >= least).collect();
            }
            Err(error) => {
                out.push(error_event(&error));
                out.push(done_event());
                return out;
            }
        }
        out.push(hits_event("semantic", &hits));
        if hits.is_empty() || !one_word {
            out.push(
                json!({"type": "warning", "source": ANIMAL_SOURCE, "message": ANIMAL_NO_EFFICACY}),
            );
        }
    }
    out.push(done_event());
    out
}

/// 통합 검색 실DB 스트림. 사건 순서·이름·줄 형식은 Python `unified_search_stream`과 같다.
///
/// - 저장된 정보에 제품명이 그대로 맞는 약이 있으면: db → (DUR만 있으면 db 한 번 더) → done
/// - 없으면: api 결과마다 hits(api) → 못 찾았으면 word(효능 글 일치) → semantic → done
/// - 실패한 API마다 warning, 실패한 단계에서는 error (앞 결과는 둔다)
/// - `api_search`가 `None`이면 공공 API를 건너뛴다 (키가 없을 때 — 오류가 아니라 DB 결과로 떨어진다).
pub async fn unified_search_stream_live<R, F, Fut>(
    query: &str,
    kind: Option<&str>,
    top_k: usize,
    retriever: &R,
    embedder: &crate::providers::embedding::Embedding,
    api_search: Option<F>,
) -> Vec<Value>
where
    R: crate::rag::retriever::Retriever + Sync,
    F: Fn(String, Option<String>, bool) -> Fut + Send + Sync,
    Fut: Future<Output = Vec<RealApiResult>> + Send,
{
    if kind == Some("animal") {
        return animal_stream_live(retriever, query, top_k, api_search).await;
    }
    let mut out: Vec<Value> = Vec::new();
    let saved: Vec<SearchHit> = match retriever.search_by_name(query, kind, top_k).await {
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
        if let Some(api_search) = api_search.as_ref()
            && has_dur_only(&saved)
        {
            let mut filled = false;
            for (source, outcome) in
                api_search(query.to_string(), kind.map(str::to_string), true).await
            {
                match outcome {
                    ApiOutcome::Late => out.push(api_warning(&source, true)),
                    ApiOutcome::Failed => out.push(api_warning(&source, false)),
                    ApiOutcome::Hits(found) => {
                        if !found.is_empty() {
                            filled = true;
                        }
                    }
                }
            }
            if filled {
                match retriever.search_by_name(query, kind, top_k).await {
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
        out.push(done_event());
        return out;
    }
    let mut hits: Vec<SearchHit> = Vec::new();
    let symptom = is_symptom_word(query);
    let disease: Option<String> = match efficacy_word_live(retriever, query).await {
        Ok(word) => {
            if symptom {
                None
            } else {
                word
            }
        }
        Err(error) => {
            out.push(error_event(&error));
            out.push(done_event());
            return out;
        }
    };
    // 돌려 말한 증상 문장('차만 타면 속이 울렁거려요' → 멀미).
    let phrase: Vec<String> = if !symptom && disease.is_none() {
        phrase_words(query)
    } else {
        Vec::new()
    };
    if let Some(api_search) = api_search.as_ref()
        && !symptom
        && disease.is_none()
        && phrase.is_empty()
    {
        for (source, outcome) in
            api_search(query.to_string(), kind.map(str::to_string), false).await
        {
            match outcome {
                ApiOutcome::Late => out.push(api_warning(&source, true)),
                ApiOutcome::Failed => out.push(api_warning(&source, false)),
                ApiOutcome::Hits(found) => {
                    out.push(api_hits_event(&source, &found));
                    hits.extend(found);
                }
            }
        }
    }
    if hits.is_empty() {
        if looks_like_product_name(query) && !symptom && disease.is_none() && phrase.is_empty() {
            match retriever.search_by_name(query, kind, top_k).await {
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
        } else {
            let words: Vec<String> = match (&disease, symptom) {
                (Some(d), _) => vec![d.clone()],
                (None, true) => symptom_words(query),
                (None, false) => phrase.clone(),
            };
            let written: Vec<SearchHit> = if words.is_empty() {
                Vec::new()
            } else {
                match retriever.search_by_efficacy_words(&words, top_k).await {
                    Ok(found) => found,
                    Err(error) => {
                        out.push(error_event(&error));
                        out.push(done_event());
                        return out;
                    }
                }
            };
            // 돌려 말한 문장은 남은 자리도 바꾼 낱말로 찾는다 (문장 그대로면 '속'이 든 감기약이 뒤에 붙는다).
            let embed_text = if phrase.is_empty() {
                query.to_string()
            } else {
                phrase.join(" ")
            };
            if !written.is_empty() {
                let shown: Vec<SearchHit> = written.iter().take(top_k).cloned().collect();
                out.push(hits_event("word", &shown));
                if shown.len() >= top_k {
                    out.push(done_event());
                    return out;
                }
                let vector: Vec<f32> = match embedder.embed(std::slice::from_ref(&embed_text)).await
                {
                    Ok(mut vectors) => {
                        if vectors.is_empty() {
                            Vec::new()
                        } else {
                            vectors.remove(0)
                        }
                    }
                    Err(error) => {
                        out.push(error_event(&error));
                        out.push(done_event());
                        return out;
                    }
                };
                let seen: HashSet<i64> = written.iter().map(|h| h.drug_id).collect();
                let found: Vec<SearchHit> = match retriever
                    .search(query, &vector, kind, top_k + seen.len())
                    .await
                {
                    Ok(found) => found,
                    Err(error) => {
                        out.push(error_event(&error));
                        out.push(done_event());
                        return out;
                    }
                };
                let mut merged = written;
                for h in found {
                    if h.match_ == "semantic" && !seen.contains(&h.drug_id) {
                        merged.push(h);
                        if merged.len() >= top_k {
                            break;
                        }
                    }
                }
                merged.truncate(top_k);
                log_semantic_scores(&merged, kind);
                out.push(hits_event("semantic", &merged));
            } else {
                let vector: Vec<f32> = match embedder.embed(&[embed_text]).await {
                    Ok(mut vectors) => {
                        if vectors.is_empty() {
                            Vec::new()
                        } else {
                            vectors.remove(0)
                        }
                    }
                    Err(error) => {
                        out.push(error_event(&error));
                        out.push(done_event());
                        return out;
                    }
                };
                let found: Vec<SearchHit> =
                    match retriever.search(query, &vector, kind, top_k).await {
                        Ok(found) => found,
                        Err(error) => {
                            out.push(error_event(&error));
                            out.push(done_event());
                            return out;
                        }
                    };
                log_semantic_scores(&found, kind);
                out.push(hits_event("semantic", &found));
            }
        }
    }
    out.push(done_event());
    out
}

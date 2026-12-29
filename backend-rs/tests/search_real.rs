//! backend 검색 실경로 포팅(mock 기반) 테스트. 실서버·실키·네트워크 호출 금지.
//!
//! - `unified_search_stream_live`: 저장 db → API late/실패 warning → word → semantic → done 순서가 Python과 같다
//! - `_animal_stream` 실DB 낱말: `SqlRetriever.search_animal_words` 자리는 `Retriever` trait으로 잇는다
//! - `load_by_name` 상당: 제품명이 아니면 0, 키가 없으면 0 (오류가 아니라 안내로 떨어진다)
//! - 스트림 라우터 501 제거: DB 모드에서 501이 아니라 500(풀 없음)으로 떨어진다. mock 경로는 그대로 200이다

mod common;

use std::collections::HashMap;

use chrono::Utc;
use ufill::{
    errors::AppError,
    rag::retriever::{MockRetriever, Retriever},
    schemas::search::SearchHit,
    services::{
        mock_data,
        search::{has_public_api, load_targets, looks_like_product_name},
        search_stream::{
            ApiOutcome, RealApiResult, unified_search_stream_live,
        },
    },
};

/// 시험용 약 한 건.
fn hit(drug_id: i64, match_: &str, score: f64) -> SearchHit {
    SearchHit {
        drug_id,
        kind: "human".to_string(),
        product_name: "속쓰림완화정 100mg (예시)".to_string(),
        section_type: "효능".to_string(),
        snippet: "속쓰림에 쓰는 약의 효능 설명 자리입니다.".to_string(),
        score,
        source: "식약처 e약은요".to_string(),
        match_: match_.to_string(),
        permit_status: None,
    }
}

/// 사건들의 `type`만 뽑는다 (줄 종류 순서 단언용).
fn types(events: &[serde_json::Value]) -> Vec<&str> {
    events
        .iter()
        .map(|e| e["type"].as_str().expect("type이 있어야 한다"))
        .collect()
}

/// mock 임베딩 (네트워크 없이 고정 벡터).
fn mock_embedder() -> ufill::providers::embedding::Embedding {
    let settings = ufill::config::Settings::from_map(&common::mock_vars(), false)
        .expect("mock 설정");
    ufill::providers::embedding::make_embedding(&settings)
}

/// 빈 API (키 없을 때처럼 아무 것도 안 돌려준다).
async fn empty_api(
    _name: String,
    _kind: Option<String>,
    _permit_only: bool,
) -> Vec<RealApiResult> {
    Vec::new()
}

/// 실DB처럼 제품명 일치를 점수 1.0으로 돌려주는 검색기 (MockRetriever는 0.9라 저장 단계에 못 오른다).
struct SavedMock {
    kind: String,
}

impl Retriever for SavedMock {
    async fn search(
        &self,
        _query: &str,
        _query_vector: &[f32],
        _kind: Option<&str>,
        _top_k: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        Ok(vec![SearchHit {
            drug_id: 1,
            kind: self.kind.clone(),
            product_name: "해열진통정 500mg (예시)".to_string(),
            section_type: "효능".to_string(),
            snippet: "해열진통정 500mg (예시)의 효능 설명 자리입니다.".to_string(),
            score: 1.0,
            source: "식약처 e약은요".to_string(),
            match_: "name".to_string(),
            permit_status: None,
        }])
    }

    async fn search_by_name(
        &self,
        _query: &str,
        _kind: Option<&str>,
        _top_k: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        Ok(vec![SearchHit {
            drug_id: 1,
            kind: self.kind.clone(),
            product_name: if self.kind == "animal" {
                "반려견 구충정 (예시)".to_string()
            } else {
                "해열진통정 500mg (예시)".to_string()
            },
            section_type: "효능".to_string(),
            snippet: "효능 설명 자리입니다.".to_string(),
            score: 1.0,
            source: "식약처 e약은요".to_string(),
            match_: "name".to_string(),
            permit_status: None,
        }])
    }
}

/// 저장된 제품명이 있으면 db 뒤에 바로 끝나고 API를 부르지 않는다 (실DB 자리).
#[tokio::test]
async fn 실DB_저장된_제품명이면_db뒤에_끝난다() {
    let retriever = SavedMock {
        kind: "human".to_string(),
    };
    let embedder = mock_embedder();
    let events = unified_search_stream_live(
        "해열진통정",
        Some("human"),
        5,
        &retriever,
        &embedder,
        Some(empty_api),
    )
    .await;
    assert_eq!(types(&events), vec!["hits", "done"]);
    assert_eq!(events[0]["stage"], "db");
    assert_eq!(events[1], serde_json::json!({"type": "done"}));
}

/// 늦은 API는 늦음 안내를 내고 의미 검색으로 간다: warning → hits(semantic) → done.
#[tokio::test]
async fn 실DB_늦은_API는_늦음안내_뒤에_의미검색으로_간다() {
    let retriever = MockRetriever::new(mock_data::mock_drugs());
    let embedder = mock_embedder();
    async fn late_api(
        _name: String,
        _kind: Option<String>,
        _permit_only: bool,
    ) -> Vec<RealApiResult> {
        vec![(
            "식약처 e약은요".to_string(),
            ApiOutcome::Late,
        )]
    }
    // 띄어쓰기가 있어야 의미 검색으로 간다.
    let events = unified_search_stream_live(
        "머리 아플 때 먹는 약",
        Some("human"),
        5,
        &retriever,
        &embedder,
        Some(late_api),
    )
    .await;
    assert_eq!(types(&events), vec!["warning", "hits", "done"]);
    assert_eq!(
        serde_json::to_string(&events[0]).expect("직렬화"),
        "{\"type\":\"warning\",\"source\":\"식약처 e약은요\",\
         \"message\":\"식약처 e약은요 서버의 답이 늦어지고 있어요. 조금 더 기다려 보고, 실패하면 한 번 더 시도할게요. \
         약을 찾으면 다음 검색부터 보여요.\"}",
    );
    assert_eq!(events[1]["stage"], "semantic");
}

/// 실패한 API는 실패 안내를 내고 의미 검색으로 간다.
#[tokio::test]
async fn 실DB_실패한_API는_실패안내_뒤에_의미검색으로_간다() {
    let retriever = MockRetriever::new(mock_data::mock_drugs());
    let embedder = mock_embedder();
    async fn failed_api(
        _name: String,
        _kind: Option<String>,
        _permit_only: bool,
    ) -> Vec<RealApiResult> {
        vec![(
            "식약처 e약은요".to_string(),
            ApiOutcome::Failed,
        )]
    }
    let events = unified_search_stream_live(
        "머리 아플 때 먹는 약",
        Some("human"),
        5,
        &retriever,
        &embedder,
        Some(failed_api),
    )
    .await;
    assert_eq!(types(&events), vec!["warning", "hits", "done"]);
    assert_eq!(
        serde_json::to_string(&events[0]).expect("직렬화"),
        "{\"type\":\"warning\",\"source\":\"식약처 e약은요\",\
         \"message\":\"식약처 e약은요에서 한 번 더 시도했지만 답을 받지 못했어요.\"}",
    );
    assert_eq!(events[1]["stage"], "semantic");
}

/// 증상 낱말은 API를 부르지 않고 word → semantic 순서로 간다.
#[tokio::test]
async fn 실DB_증상낱말은_API없이_word뒤에_semantic으로_간다() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    CALLS.store(0, Ordering::SeqCst);
    let retriever = MockRetriever::new(mock_data::mock_drugs());
    let embedder = mock_embedder();
    async fn counting_api(
        _name: String,
        _kind: Option<String>,
        _permit_only: bool,
    ) -> Vec<RealApiResult> {
        CALLS.fetch_add(1, Ordering::SeqCst);
        Vec::new()
    }
    // "속쓰림"은 증상 낱말이라 API를 건너뛴다. mock 약에는 효능 글 일치가 없어 semantic으로 간다.
    let events = unified_search_stream_live(
        "속쓰림",
        Some("human"),
        5,
        &retriever,
        &embedder,
        Some(counting_api),
    )
    .await;
    assert_eq!(CALLS.load(Ordering::SeqCst), 0, "증상은 API를 부르면 안 된다");
    assert_eq!(types(&events), vec!["hits", "done"]);
    assert_eq!(events[0]["stage"], "semantic");
}

/// 질병 낱말은 API를 건너뛰고 word 먼저 낸다 (실DB 효능 조회 자리).
struct DiseaseMock;

impl Retriever for DiseaseMock {
    async fn search(
        &self,
        _query: &str,
        _query_vector: &[f32],
        _kind: Option<&str>,
        _top_k: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        Ok(vec![hit(102, "semantic", 0.5)])
    }

    async fn search_by_name(
        &self,
        _query: &str,
        _kind: Option<&str>,
        _top_k: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        Ok(Vec::new())
    }

    async fn is_efficacy_word(&self, word: &str) -> Result<bool, AppError> {
        Ok(word == "고혈압")
    }

    async fn search_by_efficacy_words(
        &self,
        words: &[String],
        _limit: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        if words.iter().any(|w| w == "고혈압") {
            Ok(vec![hit(101, "word", 1.0)])
        } else {
            Ok(Vec::new())
        }
    }
}

#[tokio::test]
async fn 실DB_질병낱말은_API없이_word먼저_낸다() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    CALLS.store(0, Ordering::SeqCst);
    let retriever = DiseaseMock;
    let embedder = mock_embedder();
    async fn counting_api(
        _name: String,
        _kind: Option<String>,
        _permit_only: bool,
    ) -> Vec<RealApiResult> {
        CALLS.fetch_add(1, Ordering::SeqCst);
        Vec::new()
    }
    // "고혈압약" → 질병 낱말 "고혈압"이라 API를 건너뛰고 word → semantic 순서다.
    let events = unified_search_stream_live(
        "고혈압약",
        Some("human"),
        5,
        &retriever,
        &embedder,
        Some(counting_api),
    )
    .await;
    assert_eq!(CALLS.load(Ordering::SeqCst), 0, "질병 낱말은 API를 부르면 안 된다");
    assert_eq!(types(&events), vec!["hits", "hits", "done"]);
    assert_eq!(events[0]["stage"], "word");
    assert_eq!(events[1]["stage"], "semantic");
    let merged = events[1]["hits"].as_array().expect("목록이어야 한다");
    assert_eq!(merged[0]["match"], "word");
    assert_eq!(merged[1]["match"], "semantic");
}

/// 동물용 약: 저장된 제품명이 있으면 db 뒤에 바로 끝난다 (실DB 낱말 자리).
#[tokio::test]
async fn 실DB_동물_저장된_제품명이면_db뒤에_끝난다() {
    let retriever = SavedMock {
        kind: "animal".to_string(),
    };
    let embedder = mock_embedder();
    let events = unified_search_stream_live(
        "반려견 구충정",
        Some("animal"),
        5,
        &retriever,
        &embedder,
        Some(empty_api),
    )
    .await;
    assert_eq!(types(&events), vec!["hits", "done"]);
    assert_eq!(events[0]["stage"], "db");
}

/// 동물용 약: 없으면 의미 검색 뒤에 효능 안내가 붙는다.
#[tokio::test]
async fn 실DB_동물_없으면_의미검색_뒤에_안내가_붙는다() {
    let retriever = MockRetriever::new(mock_data::mock_drugs());
    let embedder = mock_embedder();
    let events = unified_search_stream_live(
        "없는동물약이름",
        Some("animal"),
        5,
        &retriever,
        &embedder,
        Some(empty_api),
    )
    .await;
    assert_eq!(types(&events), vec!["hits", "warning", "done"]);
    assert_eq!(events[0]["stage"], "semantic");
    assert_eq!(events[1]["source"], "농림축산검역본부 동물용의약품 허가");
}

/// 제품명처럼 보이지 않으면 공공 API를 부르지 않는다 (문장은 의미 검색만).
#[test]
fn 제품명이_아니면_로드대상을_따지지_않는다() {
    assert!(looks_like_product_name("타이레놀정"));
    assert!(!looks_like_product_name("머리 아플 때 먹는 약"));
    assert!(!looks_like_product_name("가"));
}

/// 종류별 실시간 조회 대상이 Python과 같다.
#[test]
fn 로드대상이_종류별로_갈린다() {
    assert_eq!(load_targets(Some("human")), vec!["human"]);
    assert_eq!(load_targets(Some("animal")), vec!["animal"]);
    assert_eq!(load_targets(None), vec!["human", "animal"]);
    assert_eq!(load_targets(Some("supplement")), vec!["human", "animal"]);
}

/// 키가 없으면 공공 API가 없는 것으로 본다 (오류가 아니라 안내로 떨어지게).
#[test]
fn 키없으면_공개API없음으로_본다() {
    let settings = ufill::config::Settings::from_map(&common::mock_vars(), false)
        .expect("mock 설정");
    assert!(!has_public_api(&settings, Some("human")));
    assert!(!has_public_api(&settings, Some("animal")));
    assert!(!has_public_api(&settings, None));
}

/// 키가 없으면 실시간 조회가 빈 목록으로 떨어진다 (네트워크 없이).
#[tokio::test]
async fn 키없으면_실시간조회가_빈목록으로_떨어진다() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_lazy("postgresql://localhost/ufill_test")
        .expect("lazy 풀");
    let settings = ufill::config::Settings::from_map(&common::mock_vars(), false)
        .expect("mock 설정");
    // 제품명처럼 보여도 키가 없어 부르지 않는다.
    let out = ufill::services::search_stream::real_api_search(
        &pool,
        &settings,
        "타이레놀정",
        Some("human"),
        false,
    )
    .await;
    assert!(out.is_empty());
    // 문장은 제품명이 아니라서 빈 목록이다.
    let out = ufill::services::search_stream::real_api_search(
        &pool,
        &settings,
        "머리 아플 때 먹는 약",
        Some("human"),
        false,
    )
    .await;
    assert!(out.is_empty());
}

/// DB 모드 라우터는 501이 아니라 풀 없음(500)으로 떨어진다. mock 경로는 그대로 200이다.
#[tokio::test]
async fn 라우터_DB모드는_501이_아니다() {
    use axum::{Extension, body::to_bytes, extract::Request};
    use tower::ServiceExt;

    // mock 경로는 그대로 돈다.
    let mock_app = ufill::routers::search_stream::router()
        .layer(Extension(auth_ctx()))
        .with_state(common::mock_state());
    let req = Request::builder()
        .method("GET")
        .uri("/api/v1/search/stream?q=%ED%95%B4%EC%97%B4%EC%A7%84%ED%86%B5%EC%A0%95")
        .body(axum::body::Body::empty())
        .expect("요청");
    let res = mock_app.oneshot(req).await.expect("응답");
    assert_eq!(res.status(), axum::http::StatusCode::OK);

    // DB 모드인데 풀이 없으면 501이 아니라 500이다 (501 제거 확인, DB·네트워크 없음).
    let mut vars = common::mock_vars();
    vars.insert("MOCK_DRUG_DB".to_string(), "false".to_string());
    let settings =
        ufill::config::Settings::from_map(&vars, false).expect("DB 모드 설정");
    let state = ufill::state::AppState::new_mock(settings);
    assert!(state.pool.is_none());
    let db_app = ufill::routers::search_stream::router()
        .layer(Extension(auth_ctx()))
        .with_state(state);
    let req = Request::builder()
        .method("GET")
        .uri("/api/v1/search/stream?q=%ED%95%B4%EC%97%B4%EC%A7%84%ED%86%B5%EC%A0%95")
        .body(axum::body::Body::empty())
        .expect("요청");
    let res = db_app.oneshot(req).await.expect("응답");
    assert_ne!(
        res.status(),
        axum::http::StatusCode::NOT_IMPLEMENTED,
        "501이면 안 된다"
    );
    assert_eq!(res.status(), axum::http::StatusCode::INTERNAL_SERVER_ERROR);
    let bytes = to_bytes(res.into_body(), 1024 * 64).await.expect("본문");
    let body: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
    assert_eq!(body["code"], "INTERNAL_ERROR");
}

fn auth_ctx() -> ufill::auth::AuthContext {
    ufill::auth::AuthContext {
        user: ufill::schemas::auth::UserPublic {
            id: 1,
            login_id: "hong".to_string(),
            nickname: None,
            created_at: Utc::now(),
        },
        sid: "test-sid".to_string(),
        login_at: Utc::now(),
        is_admin: false,
    }
}

/// 미사용 경고 방지용 (HashMap import 유지).
#[allow(dead_code)]
fn _use_hashmap(_m: HashMap<String, String>) {}

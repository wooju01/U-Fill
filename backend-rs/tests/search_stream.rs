//! 6단계 검색 스트림 포팅 테스트. 픽스처 대조는 통합 때 붙이므로 여기서는 인라인 기대값만 쓴다.
//!
//! - 상태 기계: 줄 종류 순서·각 줄 JSON 형식 (start는 라우터에서 붙는다)
//! - 라우터: 첫 줄 start, NDJSON 한 줄씩, 같은 헤더·미디어타입

mod common;

use axum::{Extension, body::to_bytes, extract::Request};
use chrono::Utc;
use tower::ServiceExt;
use ufill::{
    auth::AuthContext,
    errors::AppError,
    schemas::{auth::UserPublic, search::SearchHit},
    services::search_stream::{StreamDeps, unified_search_stream},
};

/// 시험용 약 한 건. 직렬화 순서는 `SearchHit` 필드 순서 그대로다.
fn test_hit() -> SearchHit {
    SearchHit {
        drug_id: 1,
        kind: "human".to_string(),
        product_name: "해열진통정 500mg (예시)".to_string(),
        section_type: "효능".to_string(),
        snippet: "해열진통정 500mg (예시)의 효능 설명 자리입니다.".to_string(),
        score: 1.0,
        source: "식약처 e약은요".to_string(),
        match_: "name".to_string(),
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

/// 저장된 정보에 제품명이 그대로 맞는 약이 있을 때: hits(db) → answer → done.
#[test]
fn 저장된_제품명이_있으면_db_뒤에_답과_끝() {
    let deps = StreamDeps {
        search_by_name: |_, _, _| Ok(vec![test_hit()]),
        search_semantic: |_, _, _| Ok(vec![]),
        generate_answer: |_, hits| Ok(format!("설명: {}건", hits.len())),
        api_search: None,
    };
    let events = unified_search_stream("해열진통정", Some("human"), 5, &deps);
    assert_eq!(types(&events), vec!["hits", "answer", "done"]);
    assert_eq!(
        serde_json::to_string(&events[0]).expect("직렬화"),
        "{\"type\":\"hits\",\"stage\":\"db\",\"hits\":[{\"drug_id\":1,\"kind\":\"human\",\
         \"product_name\":\"해열진통정 500mg (예시)\",\"section_type\":\"효능\",\
         \"snippet\":\"해열진통정 500mg (예시)의 효능 설명 자리입니다.\",\"score\":1.0,\
         \"source\":\"식약처 e약은요\",\"match\":\"name\",\"permit_status\":null}]}",
    );
    assert_eq!(
        serde_json::to_string(&events[1]).expect("직렬화"),
        "{\"type\":\"answer\",\"answer\":\"설명: 1건\"}",
    );
    assert_eq!(
        serde_json::to_string(&events[2]).expect("직렬화"),
        "{\"type\":\"done\"}",
    );
}

/// DUR만 있는 약은 허가정보를 찾아 채운 뒤 db를 한 번 더 보낸다 (앞 결과를 바꿈).
#[test]
fn dur만_있는_약은_허가정보로_채운_뒤_db를_다시_보낸다() {
    let mut dur_hit = test_hit();
    dur_hit.source = "식약처 DUR".to_string();
    let deps = StreamDeps {
        search_by_name: move |_, _, _| {
            let mut hit = test_hit();
            hit.source = "식약처 DUR".to_string();
            Ok(vec![hit])
        },
        search_semantic: |_, _, _| Ok(vec![]),
        generate_answer: |_, hits| Ok(format!("설명: {}건", hits.len())),
        api_search: Some(|_, _, permit_only| {
            assert!(permit_only, "DUR 채우기는 permit_only로 다시 찾는다");
            vec![("식약처 허가정보".to_string(), Some(vec![test_hit()]))]
        }),
    };
    let events = unified_search_stream("해열진통정", Some("human"), 5, &deps);
    assert_eq!(types(&events), vec!["hits", "hits", "answer", "done"]);
    assert_eq!(events[0]["stage"], "db");
    assert_eq!(events[1]["stage"], "db");
    let _ = dur_hit;
}

/// 늦은 API는 빼고 warning을 남긴 뒤 의미 검색으로 간다: warning → hits(semantic) → answer → done.
#[test]
fn 늦은_api는_warning_뒤에_의미검색으로_간다() {
    let deps = StreamDeps {
        search_by_name: |_, _, _| Ok(vec![]),
        search_semantic: |_, _, _| {
            let mut hit = test_hit();
            hit.score = 0.5;
            hit.match_ = "semantic".to_string();
            Ok(vec![hit])
        },
        generate_answer: |_, hits| Ok(format!("설명: {}건", hits.len())),
        api_search: Some(|_, _, _| vec![("식약처 e약은요".to_string(), None)]),
    };
    // 띄어쓰기가 있어야 의미 검색으로 간다 (붙은 검색어는 이름 재조회로 간다).
    let events = unified_search_stream("머리 아플 때 먹는 약", Some("human"), 5, &deps);
    assert_eq!(types(&events), vec!["warning", "hits", "answer", "done"]);
    assert_eq!(
        serde_json::to_string(&events[0]).expect("직렬화"),
        "{\"type\":\"warning\",\"source\":\"식약처 e약은요\",\
         \"message\":\"식약처 e약은요 응답이 늦어 화면에는 빼고, 뒤에서 계속 받아 저장합니다. 잠시 뒤 다시 검색하면 나옵니다.\"}",
    );
    assert_eq!(events[1]["stage"], "semantic");
    assert_eq!(
        serde_json::to_string(&events[2]).expect("직렬화"),
        "{\"type\":\"answer\",\"answer\":\"설명: 1건\"}",
    );
    assert_eq!(
        serde_json::to_string(&events[3]).expect("직렬화"),
        "{\"type\":\"done\"}",
    );
}

/// 실패한 단계에서는 error를 내고 앞서 보낸 결과는 그대로 둔다: error → done.
#[test]
fn 실패하면_error_뒤에_끝() {
    let deps = StreamDeps {
        search_by_name: |_, _, _| Ok(vec![]),
        search_semantic: |_, _, _| {
            Err(AppError::new(
                "EMBEDDING_FAILED",
                "검색어 이해에 실패했습니다.",
                500,
            ))
        },
        generate_answer: |_, _| Ok("나오면 안 됨".to_string()),
        api_search: None,
    };
    // 띄어쓰기가 있어 문장 검색으로 간다 (제품명 API 자리를 건너뛰고 의미 검색에서 실패).
    let events = unified_search_stream("머리 아플 때 먹는 약", None, 5, &deps);
    assert_eq!(types(&events), vec!["error", "done"]);
    assert_eq!(
        serde_json::to_string(&events[0]).expect("직렬화"),
        "{\"type\":\"error\",\"code\":\"EMBEDDING_FAILED\",\"message\":\"검색어 이해에 실패했습니다.\"}",
    );
}

/// 라우터에 붙일 가짜 로그인. 통합 때 `protect`가 실제 토큰 검사를 맡는다.
fn authed_router() -> axum::Router {
    let ctx = AuthContext {
        user: UserPublic {
            id: 1,
            login_id: "hong".to_string(),
            nickname: None,
            created_at: Utc::now(),
        },
        sid: "test-sid".to_string(),
        login_at: Utc::now(),
        is_admin: false,
    };
    ufill::routers::search_stream::router()
        .layer(Extension(ctx))
        .with_state(common::mock_state())
}

/// `GET /api/v1/search/stream`: 첫 줄 start, hits(db) → answer → done, 같은 헤더·미디어타입.
#[tokio::test]
async fn 스트림_첫줄은_start_뒤에_db_답_끝() {
    let app = authed_router();
    // "해열진통정" percent-encoding (axum `Query`가 풀어준다).
    let uri = "/api/v1/search/stream?q=%ED%95%B4%EC%97%B4%EC%A7%84%ED%86%B5%EC%A0%95";
    let req = Request::builder()
        .method("GET")
        .uri(uri)
        .body(axum::body::Body::empty())
        .expect("요청");
    let res = app.oneshot(req).await.expect("응답");
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    assert_eq!(
        res.headers()
            .get("content-type")
            .expect("미디어타입")
            .to_str()
            .expect("문자열"),
        "application/x-ndjson",
    );
    assert_eq!(
        res.headers()
            .get("cache-control")
            .expect("캐시 헤더")
            .to_str()
            .expect("문자열"),
        "no-cache",
    );
    assert_eq!(
        res.headers()
            .get("x-accel-buffering")
            .expect("프록시 헤더")
            .to_str()
            .expect("문자열"),
        "no",
    );
    let bytes = to_bytes(res.into_body(), 1024 * 256).await.expect("본문");
    let text = String::from_utf8(bytes.to_vec()).expect("한글 본문");
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines.len() >= 4,
        "start·hits·answer·done이 있어야 한다: {text}"
    );
    for line in &lines {
        serde_json::from_str::<serde_json::Value>(line).expect("한 줄에 사건 하나");
    }
    let first: serde_json::Value = serde_json::from_str(lines[0]).expect("첫 줄");
    assert_eq!(first["type"], "start");
    let keys: Vec<&str> = first
        .as_object()
        .expect("객체")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, vec!["type", "query", "disclaimer"]);
    assert_eq!(first["query"], "해열진통정");
    let rest: Vec<serde_json::Value> = lines[1..]
        .iter()
        .map(|line| serde_json::from_str(line).expect("사건"))
        .collect();
    assert_eq!(types(&rest), vec!["hits", "answer", "done"]);
    assert_eq!(rest[0]["stage"], "db");
}

//! C 방식 증상 프롬프트 + 리랭커 + 생각 JSON 단위 테스트 (mock만, 결정적).
//!
//! 파이썬 `backend/app/prompts/symptom_search.py`, `prompts/base.py`·`common.py`의
//! C 관련 덧셈, `providers/rerank/`, `providers/llm`의 `chat_json_think`을 옮긴
//! Rust 코드(`prompts/symptom_search.rs`, `providers/rerank.rs`)를 본다.

use std::collections::{BTreeMap, HashMap};

use serde_json::json;
use ufill::{
    config::Settings,
    prompts::{
        base::build_prompts,
        symptom_search::{REWRITE, REWRITE_FORMS, REWRITE_KINDS, rewrite_schema},
    },
    providers::{llm, rerank},
};

/// 전부 mock 켠 최소 설정 (`providers_llm.rs`의 mock 설정과 같다).
fn mock_settings() -> Settings {
    let vars: HashMap<String, String> = [
        (
            "DATABASE_URL",
            "postgresql+psycopg://test:test@localhost:5432/test",
        ),
        ("LLM_BASE_URL", "http://localhost:8080/v1"),
        ("JWT_SECRET_KEY", "test-only-secret"),
        ("EMBEDDING_DIM", "8"),
        ("REQUEST_TIMEOUT_SECONDS", "1"),
        ("MOCK_LLM", "true"),
        ("MOCK_EMBEDDING", "true"),
        ("MOCK_OCR", "true"),
        ("MOCK_VISION", "true"),
        ("USE_MOCK_DB", "true"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    Settings::from_map(&vars, false).expect("mock 설정")
}

#[test]
fn rewrite_lists_all_nine_kinds() {
    // 질문 종류 9개가 순서대로 있다 (파이썬 `REWRITE_SCHEMA`의 kind enum과 같다).
    assert_eq!(
        REWRITE_KINDS,
        [
            "symptom",
            "side_effect",
            "caution",
            "interaction",
            "food",
            "emergency",
            "previous",
            "drug",
            "none",
        ]
    );
    for kind in REWRITE_KINDS {
        assert!(REWRITE.contains(kind), "REWRITE에 {kind} 없음");
    }
    // 제형은 빈칸·바르는·어린이만 있다.
    assert_eq!(REWRITE_FORMS, ["", "바르는", "어린이"]);
    assert!(REWRITE.contains("form: 바르는"), "제형 설명 없음");
    // 약 종류 자리와 보기(콧물약 → 졸음)가 있다.
    assert!(REWRITE.contains("drug_type"));
    assert!(REWRITE.contains("콧물약 먹으면 졸려?"));
}

#[test]
fn rewrite_schema_has_required_fields() {
    let schema = rewrite_schema();
    assert_eq!(schema["type"], json!("object"));
    assert_eq!(
        schema["required"],
        json!(["kind", "keywords", "form", "drug_type"])
    );
    let kinds: Vec<&str> = schema["properties"]["kind"]["enum"]
        .as_array()
        .expect("kind enum")
        .iter()
        .map(|v| v.as_str().expect("문자열"))
        .collect();
    assert_eq!(kinds, REWRITE_KINDS);
    let forms: Vec<&str> = schema["properties"]["form"]["enum"]
        .as_array()
        .expect("form enum")
        .iter()
        .map(|v| v.as_str().expect("문자열"))
        .collect();
    assert_eq!(forms, REWRITE_FORMS);
}

#[test]
fn answer_routes_symptom_section() {
    let prompts = build_prompts("m", "모델", 800, BTreeMap::new()).expect("묶음");
    let empty: Vec<String> = Vec::new();

    // 효능(빈 항목): 증상 지시 + 끝 짧은 다시 말하기.
    let efficacy = prompts.answer_with_section(
        "자료", "3-5문", false, true, &empty, false, false, false, "",
    );
    assert!(
        efficacy.contains("cards of drugs whose label matches"),
        "효능 지시 없음: {efficacy}"
    );
    assert!(
        efficacy.contains("[Keep it short]"),
        "끝 짧은 지시 없음: {efficacy}"
    );

    // 부작용 항목: 그 항목 전용 지시에 항목 이름이 들어가고, 효능 지시·끝 지시는 안 들어간다.
    let section = prompts.answer_with_section(
        "자료",
        "3-5문",
        false,
        true,
        &empty,
        false,
        false,
        false,
        "부작용",
    );
    assert!(
        section.contains("drugs whose 부작용 (label section)"),
        "항목 지시 없음: {section}"
    );
    assert!(
        !section.contains("{section}"),
        "항목 자리 미채움: {section}"
    );
    assert!(
        !section.contains("cards of drugs whose label matches"),
        "효능 지시 섞임: {section}"
    );
    assert!(
        !section.contains("[Keep it short]"),
        "끝 짧은 지시 섞임: {section}"
    );

    // 예전 `answer`는 효능 쪽 그대로 (빈 항목과 같다).
    let legacy = prompts.answer("자료", "3-5문", false, true, &empty, false, false, false);
    assert_eq!(legacy, efficacy);
}

#[test]
fn answer_without_symptom_has_no_symptom_rule() {
    let prompts = build_prompts("m", "모델", 800, BTreeMap::new()).expect("묶음");
    let empty: Vec<String> = Vec::new();
    let text = prompts.answer_with_section(
        "자료", "3-5문", false, false, &empty, false, false, false, "",
    );
    assert!(!text.contains("증상으로 약 찾기"), "{text}");
    assert!(!text.contains("[Keep it short]"), "{text}");
}

#[tokio::test]
async fn mock_reranker_orders_relevant_doc_first() {
    let reranker = rerank::make_reranker(&mock_settings());
    assert!(reranker.is_mock());
    let docs = vec!["두통에 먹는 약이에요".to_string(), "안녕하세요".to_string()];
    let scores = reranker
        .rerank("두통 발열", &docs)
        .await
        .expect("mock 점수");
    assert_eq!(scores.len(), 2);
    assert!(scores[0] > scores[1], "낱말 겹치는 문서가 먼저: {scores:?}");
    // 낱말 없는 질문·빈 문서는 0점.
    let zeros = rerank::mock_rerank("", &docs);
    assert_eq!(zeros, vec![0.0, 0.0]);
    let empty: Vec<String> = Vec::new();
    assert!(rerank::mock_rerank("두통", &empty).is_empty());
}

#[test]
fn rerank_model_name_is_bge_reranker() {
    assert_eq!(rerank::RERANK_MODEL, "bge-reranker");
}

#[test]
fn rerank_payload_shape_matches_python() {
    // `{model, query, documents, top_n}` (파이썬 `rerank`의 post_json 인자와 같다).
    let reranker = rerank::LlamaCppReranker::new("http://x:8080/v1/", 1.0, rerank::RERANK_MODEL);
    let docs = vec!["가".to_string(), "나".to_string()];
    assert_eq!(
        reranker.payload("두통", &docs),
        json!({
            "model": "bge-reranker",
            "query": "두통",
            "documents": ["가", "나"],
            "top_n": 2,
        })
    );
}

#[test]
fn rerank_scores_apply_sigmoid_by_index() {
    // 가짜 `/rerank` 응답: 1번 문서가 맞음(양수), 0번은 아님(음수).
    let data = json!({"results": [
        {"index": 1, "relevance_score": 2.0},
        {"index": 0, "relevance_score": -2.0},
    ]});
    let scores = rerank::LlamaCppReranker::scores(&data, 2);
    assert_eq!(scores.len(), 2);
    // sigmoid(-2) ≈ 0.119, sigmoid(2) ≈ 0.881.
    assert!((scores[0] - 0.1192).abs() < 0.001, "{scores:?}");
    assert!((scores[1] - 0.8808).abs() < 0.001, "{scores:?}");
    // 없는 자리는 0점.
    let partial = json!({"results": [{"index": 1, "relevance_score": 0.0}]});
    assert_eq!(
        rerank::LlamaCppReranker::scores(&partial, 2),
        vec![0.0, 0.5]
    );
}

#[test]
fn sigmoid_spans_zero_to_one() {
    assert_eq!(rerank::sigmoid(0.0), 0.5);
    assert!(rerank::sigmoid(10.0) > 0.999, "{}", rerank::sigmoid(10.0));
    assert!(rerank::sigmoid(-10.0) < 0.001, "{}", rerank::sigmoid(-10.0));
}

#[tokio::test]
async fn mock_chat_json_think_returns_none() {
    // mock은 JSON 강제 답이 없어 규칙 기반 호출 쪽이 대신 정한다 (파이썬 base와 같다).
    let provider = llm::make_llm(&mock_settings(), None);
    let schema = json!({"type": "object"});
    let got = provider
        .chat_json_think("체계", &[llm::ChatTurn::user("두통")], &schema, 64, None)
        .await
        .expect("mock 생각 JSON");
    assert_eq!(got, None);
}

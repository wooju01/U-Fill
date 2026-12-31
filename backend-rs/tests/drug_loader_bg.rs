//! 채팅 뒤 백그라운드 채우기 대조 (3번).
//!
//! `backend/tests/test_chat_label_store.py`의 `save_labels`·`embed_labels`
//! 규칙을 mock 저장소(`InMemoryDrugsRepository`)로 옮겼다.
//! 실DB 확인은 `#[ignore]` 라이브 테스트로 `TEST_DATABASE_URL`(검증 DB)에만
//! 쓰기→읽기→삭제를 한다. 운영 DB는 건드리지 않는다.

use std::sync::Arc;

use ufill::ingest::{NameApiSearch, complete_and_embed, embed_labels, save_labels};
use ufill::providers::drug_label::{DrugLabel, E_DRUG_SOURCE, LabelSection, PERMIT_SOURCE};
use ufill::providers::embedding::Embedding;
use ufill::repositories::drugs::{FetchedDrug, FetchedSection, InMemoryDrugsRepository};

fn label(code: &str, source: &str, sections: Vec<LabelSection>) -> DrugLabel {
    DrugLabel {
        product_name: "가나정(예시)".to_string(),
        company_name: "가나제약(예시)".to_string(),
        source: source.to_string(),
        url: String::new(),
        sections,
        prescription: false,
        item_code: code.to_string(),
        image_url: None,
        etc_otc: String::new(),
        narcotic: None,
        ingredients: vec![],
        updated_at: None,
        cancelled: String::new(),
        cancelled_date: None,
    }
}

fn 효능섹션() -> Vec<LabelSection> {
    vec![LabelSection {
        section_type: "효능".to_string(),
        body: "두통에 써요.".to_string(),
    }]
}

fn mock_embedder() -> Embedding {
    Embedding::Mock { dim: 1024 }
}

/// 긴 글도 자르지 않고 그대로 저장하고, 같은 항목은 줄을 바꿔 하나로 합친다.
#[tokio::test]
async fn 전체글저장과같은항목합치기() {
    let long_body = "가".repeat(2000); // AI에게 넘길 때 자르는 길이보다 길어도 그대로
    let repo = InMemoryDrugsRepository::new();
    let saved = save_labels(
        &[label(
            "1",
            E_DRUG_SOURCE,
            vec![
                LabelSection {
                    section_type: "주의사항".to_string(),
                    body: "경고 문장.".to_string(),
                },
                LabelSection {
                    section_type: "주의사항".to_string(),
                    body: long_body.clone(),
                },
                LabelSection {
                    section_type: "부작용".to_string(),
                    body: "발진.".to_string(),
                },
            ],
        )],
        &repo,
    )
    .await
    .unwrap();
    assert_eq!(saved.len(), 1);
    let (fetched, source) = &saved[0];
    assert_eq!(source, E_DRUG_SOURCE);
    let bodies: std::collections::HashMap<&str, &str> = fetched
        .sections
        .iter()
        .map(|s| (s.section_type.as_str(), s.body.as_str()))
        .collect();
    assert_eq!(bodies["주의사항"], format!("경고 문장.\n{long_body}"));
    assert_eq!(bodies["부작용"], "발진.");
    assert!(fetched.sections.iter().all(|s| s.source == E_DRUG_SOURCE));
}

/// 품목기준코드·항목이 없으면 건너뛴다.
#[tokio::test]
async fn 코드나항목없으면건너뜀() {
    let repo = InMemoryDrugsRepository::new();
    assert!(
        save_labels(
            &[
                label("", E_DRUG_SOURCE, 효능섹션()),
                label("2", E_DRUG_SOURCE, vec![])
            ],
            &repo
        )
        .await
        .unwrap()
        .is_empty()
    );
}

/// 백과사전·모르는 출처는 저장하지 않는다.
#[tokio::test]
async fn 백과사전출처는건너뜀() {
    let repo = InMemoryDrugsRepository::new();
    assert!(
        save_labels(&[label("3", "네이버 지식백과", 효능섹션())], &repo)
            .await
            .unwrap()
            .is_empty()
    );
}

/// 같은 출처가 이미 있으면 다시 넣지 않는다. 한 번의 채팅에서 같은 약을
/// 두 번 찾아도 한 번만 넣는다.
#[tokio::test]
async fn 같은출처두번넣지않음() {
    let repo = InMemoryDrugsRepository::new();
    save_labels(&[label("4", E_DRUG_SOURCE, 효능섹션())], &repo)
        .await
        .unwrap();
    assert!(
        save_labels(&[label("4", E_DRUG_SOURCE, 효능섹션())], &repo)
            .await
            .unwrap()
            .is_empty()
    );
    let repo = InMemoryDrugsRepository::new();
    let saved = save_labels(
        &[
            label("5", E_DRUG_SOURCE, 효능섹션()),
            label("5", E_DRUG_SOURCE, 효능섹션()),
        ],
        &repo,
    )
    .await
    .unwrap();
    assert_eq!(saved.len(), 1);
}

/// e약은요가 있는 약에는 허가정보를 넣지 않는다. DUR만 있던 약에는 넣는다.
#[tokio::test]
async fn 허가정보는e약은요있으면안넣음() {
    let repo = InMemoryDrugsRepository::new();
    save_labels(&[label("6", E_DRUG_SOURCE, 효능섹션())], &repo)
        .await
        .unwrap();
    assert!(
        save_labels(&[label("6", PERMIT_SOURCE, 효능섹션())], &repo)
            .await
            .unwrap()
            .is_empty()
    );
    let repo = InMemoryDrugsRepository::new();
    // DUR 출처를 먼저 깔아 둔다.
    ufill::repositories::drugs::DrugsRepository::save_drug(
        &repo,
        "human",
        FetchedDrug {
            item_code: "7".to_string(),
            product_name: "두르약".to_string(),
            company_name: None,
            image_url: None,
            updated_at: None,
            sections: vec![FetchedSection {
                section_type: "주의사항".to_string(),
                body: "병용 금지.".to_string(),
                source: "식약처 DUR".to_string(),
            }],
            ingredients: vec![],
            efficacy_group: None,
            etc_otc: None,
            narcotic_kind: None,
            permit_status: None,
        },
        "식약처 DUR",
        vec![],
    );
    let saved = save_labels(&[label("7", PERMIT_SOURCE, 효능섹션())], &repo)
        .await
        .unwrap();
    assert_eq!(
        saved.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(),
        [PERMIT_SOURCE]
    );
}

/// 저장한 약의 청크를 임베딩해 넣는다.
#[tokio::test]
async fn 임베딩청크저장() {
    let repo = InMemoryDrugsRepository::new();
    let saved = save_labels(&[label("8", E_DRUG_SOURCE, 효능섹션())], &repo)
        .await
        .unwrap();
    embed_labels(&saved, &mock_embedder(), &repo, None)
        .await
        .unwrap();
    let drug = ufill::repositories::drugs::DrugsRepository::search_drugs(&repo, "human", "가나정");
    assert!(!drug.is_empty());
}

/// 빠른 조회 결과를 전체 조회로 바꿀 때 허가 상태는 화면 쪽을 둔다.
#[tokio::test]
async fn 빠른조회뒤전체로채움() {
    let repo = InMemoryDrugsRepository::new();
    let quick_drug = FetchedDrug {
        item_code: "9".to_string(),
        product_name: "빠른약".to_string(),
        company_name: None,
        image_url: None,
        updated_at: None,
        sections: vec![FetchedSection {
            section_type: "효능".to_string(),
            body: "빠른 설명.".to_string(),
            source: "quick".to_string(),
        }],
        ingredients: vec![],
        efficacy_group: None,
        etc_otc: None,
        narcotic_kind: None,
        permit_status: Some("유효".to_string()),
    };
    let full_drug = FetchedDrug {
        sections: vec![FetchedSection {
            section_type: "효능".to_string(),
            body: "전체 설명.".to_string(),
            source: "full".to_string(),
        }],
        permit_status: None,
        ..quick_drug.clone()
    };
    let api = NameApiSearch {
        kind: "human".to_string(),
        source: "full".to_string(),
        quick: true,
        search_by_name: Arc::new(move |_, _| vec![full_drug.clone()]),
    };
    complete_and_embed(
        &[(quick_drug, api)],
        "빠른약",
        &mock_embedder(),
        &repo,
        30,
        None,
    )
    .await
    .unwrap();
    let found = ufill::repositories::drugs::DrugsRepository::get_drug(&repo, 1);
    let detail = found.expect("저장돼야 한다");
    assert!(detail.sections.iter().any(|s| s.body == "전체 설명."));
}

fn live_url() -> Option<String> {
    std::env::var("TEST_DATABASE_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

/// 실DB: 설명서 저장→읽기→임베딩 청크→삭제. 검증 DB에서만 돈다.
#[tokio::test]
#[ignore]
async fn live_설명서저장임베딩삭제() {
    let Some(url) = live_url() else {
        eprintln!("TEST_DATABASE_URL이 없어 건너뜁니다.");
        return;
    };
    let pool = sqlx::PgPool::connect(&url).await.expect("DB 연결 실패");
    let repo = ufill::repositories::drugs::SqlDrugsRepository::new(pool.clone());
    let code = "TEST-DL-RS";
    sqlx::query("DELETE FROM drugs WHERE item_code = $1")
        .bind(code)
        .execute(&pool)
        .await
        .unwrap();

    let saved = save_labels(&[label(code, E_DRUG_SOURCE, 효능섹션())], &repo)
        .await
        .unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].1, E_DRUG_SOURCE);

    embed_labels(&saved, &mock_embedder(), &repo, None)
        .await
        .unwrap();
    let chunks: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM drug_chunks JOIN drug_sections ON drug_sections.id = drug_chunks.section_id JOIN drugs ON drugs.id = drug_sections.drug_id WHERE drugs.item_code = $1")
            .bind(code)
            .fetch_one(&pool)
            .await
            .unwrap();
    println!("live chunks: {chunks}");
    assert!(chunks >= 1);

    sqlx::query("DELETE FROM drugs WHERE item_code = $1")
        .bind(code)
        .execute(&pool)
        .await
        .unwrap();
}

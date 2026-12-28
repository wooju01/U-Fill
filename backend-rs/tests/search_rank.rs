//! 6단계 검색순위 포팅 테스트: mock 경로 단위 + 실DB 랭킹 1회.
//!
//! mock 테스트는 DB 없이 돈다. 실DB 랭킹은 `#[ignore]`라서
//! `TEST_DATABASE_URL` + `LIVE_EMBEDDING=1`일 때만 돈다.
//! 검증 DB(`ufill_rust_check`)에 샘플 약 3건을 직접 넣고 실제 bge-m3
//! (`http://127.0.0.1:8080/v1`, 1024차원)으로 임베딩해 순서를 확인한 뒤 지운다 (잔재 0).

mod common;

use ufill::{
    providers::embedding::LlamaCppEmbedding,
    rag::{
        chunker::{self, MAX_CHARS, OVERLAP},
        indexer::embedding_input,
        retriever::{
            EFFICACY_BOOST, MockRetriever, NAME_SIMILARITY, Retriever, SNIPPET_CHARS, SqlRetriever,
            dedupe_by_drug,
        },
    },
    repositories::drugs::{
        ChunkVector, FetchedDrug, FetchedSection, PRIMARY_SOURCE, SqlDrugsRepository,
    },
    schemas::search::SearchHit,
    services::{
        mock_data,
        search::{looks_like_product_name, only_exact_if_any, unified_search},
    },
};

/// 검사 결과 한 건 만들기.
fn hit(drug_id: i64, score: f64, match_: &str) -> SearchHit {
    SearchHit {
        drug_id,
        kind: "human".to_string(),
        product_name: format!("약{drug_id}"),
        section_type: "효능".to_string(),
        snippet: "본문".to_string(),
        score,
        source: "mock".to_string(),
        match_: match_.to_string(),
        permit_status: None,
    }
}

/// 정확일치가 먼저 나온다.
#[tokio::test]
async fn 정확일치_우선() {
    let retriever = MockRetriever::new(mock_data::mock_drugs());
    let hits = retriever
        .search("해열진통정 500mg (예시)", &[], None, 5)
        .await
        .expect("mock 검색");
    assert!(!hits.is_empty());
    assert_eq!(hits[0].match_, "name");
    assert_eq!(hits[0].score, 0.9);
    assert!(hits.iter().take(3).all(|h| h.match_ == "name"));
}

/// 부분 검색어도 이름으로 잡는다 (SQL은 `word_similarity ≥ 0.5`로 오타를 허용한다).
#[tokio::test]
async fn 부분일치도_이름으로_잡는다() {
    assert_eq!(NAME_SIMILARITY, 0.5);
    assert_eq!(SNIPPET_CHARS, 300);
    assert_eq!(EFFICACY_BOOST, 0.05);
    let retriever = MockRetriever::new(mock_data::mock_drugs());
    let hits = retriever
        .search("해열진통", &[], Some("human"), 5)
        .await
        .expect("mock 검색");
    assert!(!hits.is_empty());
    assert!(hits.iter().all(|h| h.match_ == "name"));
}

/// 제품명 검색이면 의미 검색 결과는 뺀다.
#[test]
fn 정확일치만_있으면_의미검색은_뺀다() {
    let out = only_exact_if_any(vec![hit(1, 1.0, "name"), hit(2, 0.8, "semantic")]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].drug_id, 1);
}

/// 정확일치가 없으면 그대로 둔다.
#[test]
fn 정확일치가_없으면_그대로_둔다() {
    let out = only_exact_if_any(vec![hit(1, 0.9, "name"), hit(2, 0.8, "semantic")]);
    assert_eq!(out.len(), 2);
}

/// 약 하나당 결과는 하나다.
#[test]
fn 약당_한건만_남는다() {
    let out = dedupe_by_drug(
        vec![
            hit(1, 1.0, "name"),
            hit(1, 0.8, "semantic"),
            hit(2, 0.7, "semantic"),
        ],
        5,
    );
    assert_eq!(
        out.iter().map(|h| h.drug_id).collect::<Vec<_>>(),
        vec![1, 2]
    );
    let out = dedupe_by_drug(
        vec![
            hit(1, 1.0, "name"),
            hit(1, 0.8, "semantic"),
            hit(2, 0.7, "semantic"),
        ],
        1,
    );
    assert_eq!(out.len(), 1);
}

/// 빈 본문은 빈 청크다.
#[test]
fn 빈본문은_빈청크() {
    assert!(
        chunker::chunk_text("  ", MAX_CHARS, OVERLAP)
            .expect("빈 입력")
            .is_empty()
    );
}

/// 짧은 본문은 한 청크다.
#[test]
fn 짧은본문은_한청크() {
    let out = chunker::chunk_text("먹고 마신다. 잔다.", MAX_CHARS, OVERLAP).expect("짧은 입력");
    assert_eq!(out.len(), 1);
}

/// 겹침이 최대 길이보다 크면 오류 메시지 그대로다.
#[test]
fn 겹침이_크면_오류() {
    let err = chunker::chunk_text("가", 50, 50).expect_err("겹침 오류");
    assert_eq!(err.message, "max_chars는 overlap보다 커야 합니다.");
}

/// 임베딩 입력 형식은 "제품명 · 항목: 본문"이다.
#[test]
fn 임베딩입력_형식() {
    assert_eq!(
        embedding_input("타이레놀정", "부작용", "속이 쓰리다"),
        "타이레놀정 · 부작용: 속이 쓰리다"
    );
}

/// 띄어쓰기 없는 짧은 검색어만 제품명으로 본다.
#[test]
fn 제품명판별() {
    assert!(looks_like_product_name("타이레놀"));
    assert!(!looks_like_product_name("속이 쓰릴 때 먹는 약"));
    assert!(!looks_like_product_name("가"));
    assert!(!looks_like_product_name(&"가".repeat(31)));
}

/// mock 통합검색: 못 찾으면 빈 결과와 고정 메시지다 (픽스처 `search_human`과 같다).
#[tokio::test]
async fn mock_통합검색_빈결과() {
    let state = common::mock_state();
    let res = unified_search(&state, "타이레놀", Some("human"), 5)
        .await
        .expect("mock 통합검색");
    assert!(res.hits.is_empty());
    assert_eq!(res.answer, "관련 정보를 찾지 못했습니다.");
}

/// mock 통합검색: 이름이 맞으면 이름 결과만 나온다.
#[tokio::test]
async fn mock_통합검색_이름일치() {
    let state = common::mock_state();
    let res = unified_search(&state, "해열진통정", Some("human"), 5)
        .await
        .expect("mock 통합검색");
    assert!(!res.hits.is_empty());
    assert!(res.hits.iter().all(|h| h.match_ == "name"));
}

/// 실DB 랭킹 1회. `TEST_DATABASE_URL` + `LIVE_EMBEDDING=1`일 때만 돈다.
#[tokio::test]
#[ignore]
async fn 실_db_랭킹_한번() {
    if std::env::var("LIVE_EMBEDDING").as_deref() != Ok("1") {
        return;
    }
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL이 필요하다");
    let pool = sqlx::PgPool::connect(&url).await.expect("DB 연결 실패");

    const CODES: [&str; 3] = ["RSRANK001", "RSRANK002", "RSRANK003"];
    const PRODUCT_A: &str = "순위테스트타이레놀에이정";
    const QUERY: &str = "순위테스트타이레놀에이정";

    async fn cleanup(pool: &sqlx::PgPool, codes: &[&str]) {
        for c in codes {
            sqlx::query("DELETE FROM drugs WHERE item_code = $1")
                .bind(*c)
                .execute(pool)
                .await
                .expect("뒷정리 실패");
        }
    }

    // 앞 잔재가 있으면 먼저 지운다.
    cleanup(&pool, &CODES).await;

    let embedder = LlamaCppEmbedding::new("http://127.0.0.1:8080/v1", "bge-m3", 1024, 60.0, 0.0);
    let repo = SqlDrugsRepository::new(pool.clone());
    let samples = [
        (
            "RSRANK001",
            PRODUCT_A,
            "순위테스트타이레놀에이정은 두통과 발열을 낮추는 해열진통제이다.",
        ),
        (
            "RSRANK002",
            "순위테스트타이레놀비정",
            "순위테스트타이레놀비정은 감기 몸살과 오한을 가라앉히는 약이다.",
        ),
        (
            "RSRANK003",
            "순위테스트게보린정",
            "순위테스트게보린정은 치통과 생리통을 가라앉히는 진통제이다.",
        ),
    ];
    for (code, product, body) in samples {
        let input = embedding_input(product, "효능", body);
        let vectors = embedder
            .embed(std::slice::from_ref(&input))
            .await
            .expect("실임베딩 실패");
        let fetched = FetchedDrug {
            item_code: code.to_string(),
            product_name: product.to_string(),
            company_name: None,
            image_url: None,
            updated_at: None,
            sections: vec![FetchedSection {
                section_type: "효능".to_string(),
                body: body.to_string(),
                source: PRIMARY_SOURCE.to_string(),
            }],
            ingredients: vec![],
            efficacy_group: None,
            etc_otc: None,
            narcotic_kind: None,
            permit_status: None,
        };
        let chunks = vec![ChunkVector {
            section_index: 0,
            section_type: "효능".to_string(),
            body: body.to_string(),
            embedding: vectors.into_iter().next().expect("벡터 1개"),
        }];
        repo.save_drug("human", fetched, PRIMARY_SOURCE, chunks)
            .await
            .expect("샘플 저장 실패");
    }

    // 검색 결과를 모아 두고, 뒷정리 뒤에 판정한다 (실패해도 잔재는 지운다).
    let query_vector = embedder
        .embed(&[QUERY.to_string()])
        .await
        .expect("질문 임베딩 실패")
        .into_iter()
        .next()
        .expect("질문 벡터 1개");
    let retriever = SqlRetriever::new(pool.clone());
    let by_name = retriever
        .search_by_name(QUERY, Some("human"), 5)
        .await
        .expect("이름 검색 실패");
    let ranked = retriever
        .search(QUERY, &query_vector, Some("human"), 5)
        .await
        .expect("통합 검색 실패");
    let first_by_name = by_name.first().map(|h| h.product_name.clone());
    let first_ranked = ranked.first().map(|h| h.product_name.clone());

    cleanup(&pool, &CODES).await;
    let codes: Vec<String> = CODES.iter().map(|s| s.to_string()).collect();
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM drugs WHERE item_code = ANY($1)")
        .bind(&codes)
        .fetch_one(&pool)
        .await
        .expect("잔재 확인 실패");
    assert_eq!(left, 0, "잔재가 남았다");
    assert_eq!(first_by_name.as_deref(), Some(PRODUCT_A));
    assert_eq!(first_ranked.as_deref(), Some(PRODUCT_A));
}

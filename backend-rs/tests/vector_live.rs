//! 의미 검색 실DB 테스트: HNSW 2단계 SQL이 검증 DB에서 돌아간다.
//!
//! `#[ignore]`라서 `TEST_DATABASE_URL`을 주고 `cargo test -- --ignored`로만 돈다.
//! 읽기만 하므로 잔재가 남지 않는다. 빈 DB에서는 두 단계(후보 뽑기·전부 견주기)가
//! 둘 다 돌아간다 (1단계가 모자라 2단계로 넘어가므로).

use ufill::rag::retriever::{Retriever, SqlRetriever};
use ufill::rules::animal_query::AnimalQuery;

fn live_url() -> Option<String> {
    std::env::var("TEST_DATABASE_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

#[tokio::test]
#[ignore]
async fn live_vector_search_runs_both_phases() {
    let Some(url) = live_url() else {
        eprintln!("TEST_DATABASE_URL이 없어 라이브 테스트를 건너뜁니다.");
        return;
    };
    let pool = sqlx::PgPool::connect(&url).await.expect("DB 연결 실패");
    let retriever = SqlRetriever::new(pool);
    // 검증 DB의 vector(1024) 차원과 맞춘다.
    let vector = vec![0.0f32; 1024];
    let hits = retriever
        .search("타이레놀", &vector, None, 5)
        .await
        .expect("의미 검색 SQL이 돌아가야 한다");
    assert!(hits.len() <= 5);
    let hits = retriever
        .search("타이레놀", &vector, Some("human"), 5)
        .await
        .expect("종류 좁힘 SQL이 돌아가야 한다");
    assert!(hits.len() <= 5);
    // 효능 낱말·동물 낱말 SQL도 자리가 박힌 동적 글자라 같이 돌려 본다
    // (`QueryBuilder` 오용으로 실DB 구문 오류가 났던 자리).
    retriever
        .is_efficacy_word("두통")
        .await
        .expect("효능 낱말 확인 SQL이 돌아가야 한다");
    retriever
        .search_by_efficacy_words(&["두통".to_string()], 5)
        .await
        .expect("효능 낱말 검색 SQL이 돌아가야 한다");
    let query = AnimalQuery {
        species: None,
        words: vec!["구내염".to_string()],
        classes: Vec::new(),
    };
    retriever
        .search_animal_words(&query, 5)
        .await
        .expect("동물 낱말 검색 SQL이 돌아가야 한다");
}

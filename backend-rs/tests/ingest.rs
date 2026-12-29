//! 적재 스크립트 대조: 인자 파서·CSV 읽기·저장 경로.
//!
//! 공공 API 실호출(키 필요)은 미검증으로 분리한다. 여기는 mock·샘플 입력으로
//! 파싱과 저장 경로가 Python과 같은지만 본다.
//! 실DB 저장은 `#[ignore]` 라이브 테스트로 `TEST_DATABASE_URL`을 주고 돈다.

use ufill::ingest;

// ---- 인자 파서 ----

#[test]
fn parses_flags_and_values() {
    let args = vec![
        "--pages".to_string(),
        "2".to_string(),
        "--force".to_string(),
        "--name".to_string(),
        "타이레놀".to_string(),
    ];
    assert!(ingest::flag(&args, "--force"));
    assert!(!ingest::flag(&args, "--no-embed"));
    assert_eq!(ingest::opt(&args, "--name").as_deref(), Some("타이레놀"));
    assert_eq!(ingest::opt(&args, "--rows"), None);
    assert_eq!(ingest::int_opt(&args, "--pages", 0), 2);
    assert_eq!(ingest::int_opt(&args, "--rows", 100), 100);
    // 값 없는 플래그 뒤에 다른 플래그가 오면 값으로 보지 않는다.
    let args = vec!["--name".to_string(), "--force".to_string()];
    assert_eq!(ingest::opt(&args, "--name"), None);
}

// ---- CSV 읽기 ----

#[test]
fn decodes_utf8_bom_and_cp949_like_python() {
    // UTF-8 그대로.
    assert_eq!(ingest::decode_csv("품목명".as_bytes()).unwrap(), "품목명");
    // BOM은 뗀다 (Python utf-8-sig와 같게).
    assert_eq!(
        ingest::decode_csv("\u{feff}품목명".as_bytes()).unwrap(),
        "품목명"
    );
    // cp949 바이트도 풀린다 (샘플 파일 첫머리).
    let raw = std::fs::read("tests/data/animal_sample.csv").unwrap();
    assert!(std::str::from_utf8(&raw).is_err(), "샘플은 cp949여야 한다");
    let text = ingest::decode_csv(&raw).unwrap();
    assert!(text.starts_with('용'), "첫 글자: {}", &text[..10]);
}

#[test]
fn animal_sample_matches_python_parse() {
    // Python `parse_csv` 출력(4행 중 의료기기 1행 제외·중복 코드 앞 것만)과 같은지.
    let raw = std::fs::read("tests/data/animal_sample.csv").unwrap();
    let text = ingest::decode_csv(&raw).unwrap();
    let drugs =
        ufill::providers::public_data::animal::parse_csv_text(&text, Some("2023 허가 목록에 있음"));
    assert_eq!(drugs.len(), 2);
    let first = &drugs[0];
    assert_eq!(first.item_code, "AN-P-M-002");
    assert_eq!(first.product_name, "멍멍연고");
    assert_eq!(first.company_name.as_deref(), Some("한국동물약품"));
    assert_eq!(
        first.updated_at.map(|d| d.to_string()).as_deref(),
        Some("2023-05-01")
    );
    assert_eq!(
        first.sections[0].body,
        "구분: 동물용의약품. 성분: 아목시실린(Amoxicillin), 클라불란산(Clavulanic acid). 업종: 제조. 허가번호: 002. 허가일: 2023-05-01. 업체: 한국동물약품."
    );
    assert_eq!(
        first.ingredients,
        vec!["아목시실린(Amoxicillin)", "클라불란산(Clavulanic acid)"]
    );
    assert_eq!(
        first.permit_status.as_deref(),
        Some("2023 허가 목록에 있음")
    );
    let second = &drugs[1];
    assert_eq!(second.item_code, "AN-P-I-004");
    assert_eq!(second.product_name, "야옹정");
    // 성분이 비면 항목에 성분 문장이 없다 (Python과 같게).
    assert_eq!(
        second.sections[0].body,
        "구분: 동물용의약품. 업종: 수입. 허가번호: 004. 허가일: 2022-12-31. 업체: 수입상사."
    );
}

// ---- 임베딩 제외 규칙 ----

#[test]
fn skip_embed_matches_python_table() {
    // Python `SKIP_EMBED_BY_SOURCE`와 같다.
    let dur = ingest::skip_embed_types("식약처 DUR");
    assert_eq!(dur, std::collections::HashSet::from(["보관법".to_string()]));
    let permit = ingest::skip_embed_types("식약처 의약품 제품 허가정보");
    assert_eq!(permit.len(), 5);
    // 효능은 임베딩한다 (제외 목록에 없음). Python과 같다.
    assert!(permit.contains("사용법"));
    assert!(!permit.contains("효능"));
    assert!(ingest::skip_embed_types("식약처 e약은요").is_empty());
}

// ---- 실DB 라이브: 샘플 저장 → 읽기 → 삭제 ----

fn live_url() -> Option<String> {
    std::env::var("TEST_DATABASE_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

#[tokio::test]
#[ignore]
async fn live_save_and_delete_sample() {
    let Some(url) = live_url() else {
        eprintln!("TEST_DATABASE_URL이 없어 라이브 테스트를 건너뜁니다.");
        return;
    };
    let pool = sqlx::PgPool::connect(&url).await.expect("DB 연결 실패");
    let repo = ufill::repositories::drugs::SqlDrugsRepository::new(pool.clone());

    let raw = std::fs::read("tests/data/animal_sample.csv").unwrap();
    let text = ingest::decode_csv(&raw).unwrap();
    let drugs =
        ufill::providers::public_data::animal::parse_csv_text(&text, Some("2023 허가 목록에 있음"));
    assert!(!drugs.is_empty());

    // 저장 → 읽기.
    for d in &drugs {
        let code = format!("live-{}", d.item_code);
        let mut d = d.clone();
        d.item_code = code;
        repo.save_drug(
            "animal",
            ingest::to_repo_drug(d),
            "농림축산검역본부 동물용의약품 허가",
            vec![],
        )
        .await
        .expect("저장 실패");
    }
    assert!(repo.has_drug("live-AN-P-M-002").await.expect("조회 실패"));

    // mock 임베딩으로 청크까지 저장 (build_chunk_vectors 경로).
    let embedder = ufill::providers::embedding::Embedding::Mock { dim: 8 };
    let chunks = ufill::rag::indexer::build_chunk_vectors(
        &drugs[0].product_name,
        &drugs[0].sections,
        &embedder,
        &std::collections::HashSet::new(),
    )
    .await
    .expect("청크 실패");
    assert!(!chunks.is_empty());
    assert_eq!(chunks[0].embedding.len(), 8);

    // 삭제 (직접 DELETE, FK CASCADE로 항목·청크 함께).
    for code in ["live-AN-P-M-002", "live-AN-P-I-004"] {
        sqlx::query("DELETE FROM drugs WHERE item_code = $1")
            .bind(code)
            .execute(&pool)
            .await
            .expect("삭제 실패");
    }
    assert!(!repo.has_drug("live-AN-P-M-002").await.expect("조회 실패"));
}

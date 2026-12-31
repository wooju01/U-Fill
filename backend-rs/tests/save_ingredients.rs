//! `save_ingredients` 연결 테스트 (2번).
//!
//! - mock DB면 `None` 유지 (Python `make_ingredient_saver`의 `is_mock` 분기).
//! - 실DB면 저장 경로: `SqlDrugsRepository::set_ingredients_by_code` 분기 4종을
//!   검증 DB(`TEST_DATABASE_URL`)에서 쓰기→읽기→삭제로 확인한다.
//!   평소에는 `#[ignore]`로 건너뛴다.

use ufill::services::chat_tools::base::make_ingredient_saver;

fn live_url() -> Option<String> {
    std::env::var("TEST_DATABASE_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

/// mock이면 저장 함수가 없다.
#[tokio::test]
async fn mock이면_none() {
    let save = make_ingredient_saver(None, &tokio::runtime::Handle::current());
    assert!(save.is_none());
}

/// 실DB 분기 4종: 없는 약→false, 빈 성분→채움, 이미 있음→그대로, 200자 자름.
/// `saver` 호출(동기 Fn) 뒤 DB에서 읽어 저장됐는지 본다.
/// 멀티스레드로 돈다: saver가 호출 스레드를 막고 다른 스레드에서 `block_on`하는데,
/// 싱글스레드 런타임이면 I/O를 돌릴 스레드가 없어 굳는다 (운영은 멀티스레드 서버라 괜찮음).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn live_쓰기읽기삭제() {
    let Some(url) = live_url() else {
        eprintln!("TEST_DATABASE_URL이 없어 건너뜁니다.");
        return;
    };
    let pool = sqlx::PgPool::connect(&url).await.expect("DB 연결 실패");
    let repo = ufill::repositories::drugs::SqlDrugsRepository::new(pool.clone());
    let code = "TEST-ING-001";
    // 혹시 남은 찌꺼기 정리.
    sqlx::query("DELETE FROM drugs WHERE item_code = $1")
        .bind(code)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO drugs (kind, product_name, item_code, source) VALUES ('human', '성분테스트약', $1, 'test')",
    )
    .bind(code)
    .execute(&pool)
    .await
    .unwrap();

    // 1) 없는 약은 false.
    assert!(
        !repo
            .set_ingredients_by_code("TEST-ING-없음", &["a".to_string()])
            .await
            .unwrap()
    );

    // 2) saver(동기 Fn) 호출로 빈 성분을 채운다.
    let save = make_ingredient_saver(Some(pool.clone()), &tokio::runtime::Handle::current())
        .expect("실DB면 saver가 있어야 한다");
    save(code.to_string(), vec!["아세트아미노펜".to_string()]);
    let names: Vec<String> =
        sqlx::query_scalar("SELECT ingredients FROM drugs WHERE item_code = $1")
            .bind(code)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(names, vec!["아세트아미노펜".to_string()]);

    // 3) 이미 있으면 그대로 둔다.
    assert!(
        repo.set_ingredients_by_code(code, &["바뀌면안됨".to_string()])
            .await
            .unwrap()
    );
    let names: Vec<String> =
        sqlx::query_scalar("SELECT ingredients FROM drugs WHERE item_code = $1")
            .bind(code)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(names, vec!["아세트아미노펜".to_string()]);

    // 4) 200자 자름: 지우고 긴 이름으로.
    sqlx::query("UPDATE drugs SET ingredients = '{}' WHERE item_code = $1")
        .bind(code)
        .execute(&pool)
        .await
        .unwrap();
    let long = "가".repeat(250);
    assert!(
        repo.set_ingredients_by_code(code, &[long.clone()])
            .await
            .unwrap()
    );
    let names: Vec<String> =
        sqlx::query_scalar("SELECT ingredients FROM drugs WHERE item_code = $1")
            .bind(code)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(names, vec!["가".repeat(200)]);

    sqlx::query("DELETE FROM drugs WHERE item_code = $1")
        .bind(code)
        .execute(&pool)
        .await
        .unwrap();
}

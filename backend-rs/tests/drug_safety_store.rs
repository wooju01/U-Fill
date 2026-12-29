//! `StoredDrugSafety` 라이브 테스트: 검증용 DB에서 저장 적중·받기 주문·실패 기억을 돈다.
//!
//! `#[ignore]`라서 `TEST_DATABASE_URL`을 주고 `cargo test -- --ignored`로만 돈다.
//! 실API(식약처)를 부르지 않게 `MfdsDrugSafety`의 타임아웃을 0.1초로 둔다 —
//! 받기 주문 후 백그라운드 호출은 즉시 실패해 실패 이력으로 남는다.

use std::sync::Arc;
use std::time::Duration;

use ufill::{
    providers::drug_safety::{DrugFact, MfdsDrugSafety},
    repositories::drug_safety::SqlDrugSafetyLookups,
    services::drug_safety_store::{FACT_KIND, ReadMiss, StoredDrugSafety},
};

fn live_url() -> Option<String> {
    std::env::var("TEST_DATABASE_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

fn dummy_dur() -> ufill::providers::public_data::dur::DurApiClient {
    ufill::providers::public_data::dur::DurApiClient::new("http://127.0.0.1:9", "k", 0.1, 1)
        .expect("dur 클라이언트 생성 실패")
}

fn sample_fact() -> DrugFact {
    DrugFact {
        item_code: "live-test-001".to_string(),
        product_name: "(예시) 테스트정".to_string(),
        strengths: vec![],
        narcotic: String::new(),
        strength_unknown: false,
    }
}

#[tokio::test]
#[ignore]
async fn live_stored_returns_saved_and_orders_refresh() {
    let Some(url) = live_url() else {
        eprintln!("TEST_DATABASE_URL이 없어 라이브 테스트를 건너뜁니다.");
        return;
    };
    let pool = sqlx::PgPool::connect(&url).await.expect("DB 연결 실패");
    let store = SqlDrugSafetyLookups::new(pool.clone());
    let inner = MfdsDrugSafety::new(
        "http://127.0.0.1:9",
        "k",
        "http://127.0.0.1:9",
        "k",
        dummy_dur(),
        0.1,
    );
    let stored = Arc::new(StoredDrugSafety::new(
        inner,
        SqlDrugSafetyLookups::new(pool.clone()),
    ));

    let key = "live-test-001|live-test-001|(예시) 테스트정";
    let value = serde_json::to_value(sample_fact()).unwrap();
    store
        .save(FACT_KIND, key, value.clone())
        .await
        .expect("저장 실패");

    // 저장 적중: 바로 돌려주고 백그라운드 주문은 없다.
    let found = stored
        .find("live-test-001", "live-test-001", "(예시) 테스트정")
        .await;
    let Some(fact) = found.ok().flatten() else {
        panic!("저장 적중 실패");
    };
    assert_eq!(fact.product_name, "(예시) 테스트정");

    // 오래된 저장: 그대로 돌려주면서 뒤에서 새로 받는다.
    sqlx::query("UPDATE drug_safety_lookups SET fetched_at = now() - interval '31 days' WHERE kind = $1 AND lookup_key = $2")
        .bind(FACT_KIND)
        .bind(key)
        .execute(&pool)
        .await
        .expect("과거화 실패");
    let found = stored
        .find("live-test-001", "live-test-001", "(예시) 테스트정")
        .await;
    assert!(
        found.ok().flatten().is_some(),
        "오래된 저장도 돌려줘야 한다"
    );
    // 백그라운드 받기가 끝나면 실패 이력(연결 거부)이 남는다.
    tokio::time::sleep(Duration::from_secs(2)).await;
    stored.forget_failures();

    sqlx::query("DELETE FROM drug_safety_lookups WHERE kind = $1 AND lookup_key = $2")
        .bind(FACT_KIND)
        .bind(key)
        .execute(&pool)
        .await
        .expect("삭제 실패");
}

#[tokio::test]
#[ignore]
async fn live_missing_orders_once_then_pending() {
    let Some(url) = live_url() else {
        eprintln!("TEST_DATABASE_URL이 없어 라이브 테스트를 건너뜁니다.");
        return;
    };
    let pool = sqlx::PgPool::connect(&url).await.expect("DB 연결 실패");
    let inner = MfdsDrugSafety::new(
        "http://127.0.0.1:9",
        "k",
        "http://127.0.0.1:9",
        "k",
        dummy_dur(),
        0.1,
    );
    let stored = Arc::new(StoredDrugSafety::new(
        inner,
        SqlDrugSafetyLookups::new(pool.clone()),
    ));

    // 없으면 받기를 맡기고 Pending.
    let key = "live-missing-001";
    let first = stored.combo_taboos(key).await;
    assert!(matches!(first, Err(ReadMiss::Pending)), "첫 조회는 Pending");
    // 백그라운드가 실패(연결 거부)하면 실패 이력 → 502.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let second = stored.combo_taboos(key).await;
    assert!(
        matches!(second, Err(ReadMiss::Failed(_))),
        "실패 이력이면 502"
    );
    // 실패 이력을 지우면 다시 받기를 맡긴다.
    stored.forget_failures();
    let third = stored.combo_taboos(key).await;
    assert!(
        matches!(third, Err(ReadMiss::Pending)),
        "실패를 잊으면 다시 Pending"
    );

    // 받는 중 두 번 부르지 않음은 `order`의 동기 가드(`working` 집합)가 보장한다.
    // 백그라운드 즉시 실패와 경쟁해서 타이밍 테스트로 고정하지 않는다 (원장에 명시).
    sqlx::query("DELETE FROM drug_safety_lookups WHERE kind = 'taboos_v1' AND lookup_key = $1")
        .bind(key)
        .execute(&pool)
        .await
        .expect("삭제 실패");
}

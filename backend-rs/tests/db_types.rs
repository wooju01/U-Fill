//! DB 타입 고정 테스트. 라이브 DB 전용이라 전부 `#[ignore]`다.
//!
//! 호출자가 URL을 주고 돌린다:
//! `TEST_DATABASE_URL=postgresql://... cargo test --test db_types -- --ignored`
//!
//! Python 원본 비트 배치 (`core/uuid7.py`):
//! `value = (ts << 80) | (0x7 << 76) | (rand_a << 64) | (0x2 << 62) | rand_b`
//! (48비트 밀리초 · 버전7 · 12비트 · 변형10 · 62비트, 32자리 hex).
//!
//! DB를 쓰는 테스트는 트랜잭션 안에서 하고 마지막에 ROLLBACK한다
//! (검증 DB에 잔재를 남기지 않는다). DDL은 추가하지 않고 기존
//! `medications`·`users`·`chat_conversations`·`chat_messages` 테이블만 쓴다.

use chrono::Utc;
use ufill::uuid7::uuid7hex;

/// `TEST_DATABASE_URL`로 접속한다. 없거나 안 되면 `None`을 돌려
/// 호출한 테스트가 `eprintln!` 후 건너뛰게 한다 (panic 금지).
async fn connect() -> Option<sqlx::PgPool> {
    let url = match std::env::var("TEST_DATABASE_URL") {
        Ok(url) => url,
        Err(_) => {
            eprintln!("건너뜀: TEST_DATABASE_URL 환경 변수가 없다");
            return None;
        }
    };
    match ufill::db::connect(&url, 15).await {
        Ok(pool) => Some(pool),
        Err(err) => {
            eprintln!("건너뜀: DB에 닿지 않는다 ({err})");
            None
        }
    }
}

/// 32자리 hex인지, 버전·변형 니블이 맞는지를 본다.
fn assert_uuid7_format(id: &str) {
    assert_eq!(id.len(), 32, "32자리 hex여야 한다: {id}");
    assert!(
        id.chars().all(|c| c.is_ascii_hexdigit()),
        "hex 문자만 있어야 한다: {id}"
    );
    assert_eq!(
        id.chars().nth(12),
        Some('7'),
        "12번째 문자는 버전 7이어야 한다: {id}"
    );
    assert!(
        matches!(id.chars().nth(16), Some('8' | '9' | 'a' | 'b')),
        "16번째 문자는 변형 10이어야 한다: {id}"
    );
}

/// ① timestamptz 왕복: 지금 시각 insert → select, UTC로 같은 순간인지 본다.
/// Python은 `server_default=now()`·tz-aware 읽기를 쓴다.
#[tokio::test]
#[ignore]
async fn timestamptz_roundtrip() {
    let Some(pool) = connect().await else { return };
    let mut tx = pool.begin().await.expect("트랜잭션을 시작한다");
    let before = Utc::now();
    // `medications.user_id`에 FK가 없어 아무 양의 정수나 쓸 수 있다.
    // `row_hash`는 NULL(직접 등록)이라 UNIQUE에 안 걸린다.
    let row = sqlx::query!(
        "INSERT INTO medications (user_id, drug_name, time_slots) VALUES ($1, $2, '{}')
         RETURNING id, created_at",
        1i32,
        "타입고정확인용",
    )
    .fetch_one(&mut *tx)
    .await
    .expect("insert가 된다");
    let after = Utc::now();
    assert!(
        row.created_at >= before - chrono::Duration::seconds(5),
        "서버 시각이 지금보다 너무 이르다"
    );
    assert!(
        row.created_at <= after + chrono::Duration::seconds(5),
        "서버 시각이 지금보다 너무 늦다"
    );
    // UTC 기준 같은 순간인지 다시 읽어 확인한다 (트랜잭션 안에서 읽는다).
    let back = ufill::db::medication_created_at(&mut *tx, row.id)
        .await
        .expect("조회가 된다")
        .expect("방금 넣은 행이 있다");
    assert_eq!(back, row.created_at, "UTC로 같은 순간이어야 한다");
    tx.rollback().await.expect("ROLLBACK한다");
}

/// ② JSONB 왕복: 한글+중첩 dict를 `chat_messages.extra` 자리에 넣고 돌려본다.
#[tokio::test]
#[ignore]
async fn jsonb_roundtrip() {
    let Some(pool) = connect().await else { return };
    let mut tx = pool.begin().await.expect("트랜잭션을 시작한다");
    let login = format!("rust_check_{}", &uuid7hex()[..12]);
    let user = sqlx::query!(
        "INSERT INTO users (login_id, password_hash) VALUES ($1, $2) RETURNING id",
        login,
        "x"
    )
    .fetch_one(&mut *tx)
    .await
    .expect("사용자를 넣는다");
    let conv = sqlx::query!(
        "INSERT INTO chat_conversations (user_id, title) VALUES ($1, $2) RETURNING id",
        user.id,
        "타입고정확인용",
    )
    .fetch_one(&mut *tx)
    .await
    .expect("대화방을 넣는다");
    let extra = serde_json::json!({
        "근거": [{"이름": "타이레놀", "점수": 0.9}],
        "중첩": {"단계": ["안전", "어조"], "응급": false},
    });
    let msg = sqlx::query!(
        r#"INSERT INTO chat_messages (conversation_id, role, content, extra)
           VALUES ($1, 'assistant', $2, $3) RETURNING id"#,
        conv.id,
        "확인용 답",
        extra.clone(),
    )
    .fetch_one(&mut *tx)
    .await
    .expect("메시지를 넣는다");
    let back = ufill::db::chat_message_by_id(&mut *tx, msg.id)
        .await
        .expect("조회가 된다")
        .expect("방금 넣은 말이 있다");
    let got = back.extra.expect("extra가 있다").0;
    assert_eq!(got, extra, "한글+중첩 dict가 그대로 돌아온다");
    tx.rollback().await.expect("ROLLBACK한다");
}

/// ③ uuid7hex 형식: 32자리 hex·버전·변형·시간 접두사 비내림차·100개 유일.
#[test]
#[ignore]
fn uuid7hex_format() {
    let ids: Vec<String> = (0..100).map(|_| uuid7hex()).collect();
    for id in &ids {
        assert_uuid7_format(id);
    }
    let prefixes: Vec<&str> = ids.iter().map(|id| &id[..12]).collect();
    let sorted = {
        let mut s = prefixes.clone();
        s.sort_unstable();
        s
    };
    assert_eq!(
        prefixes, sorted,
        "호출 순서대로 시간 접두사가 비내림차여야 한다"
    );
    let uniq: std::collections::HashSet<&String> = ids.iter().collect();
    assert_eq!(uniq.len(), 100, "100개가 모두 달라야 한다");
}

/// ④ Python `uuid7hex`와 형식 동등: 같은 비트 배치를 디코딩으로 확인한다.
#[test]
#[ignore]
fn uuid7hex_matches_python_layout() {
    let before_ms = chrono::Utc::now().timestamp_millis() as u128;
    let id = uuid7hex();
    let after_ms = chrono::Utc::now().timestamp_millis() as u128;
    assert_uuid7_format(&id);
    let value = u128::from_str_radix(&id, 16).expect("32자리 hex다");
    let ts = (value >> 80) & 0xFFFF_FFFF_FFFF;
    assert!(
        before_ms <= ts && ts <= after_ms,
        "앞 12자리가 현재 밀리초여야 한다"
    );
    assert_eq!((value >> 76) & 0xF, 0x7, "버전 니블이 7이어야 한다");
    assert_eq!((value >> 62) & 0x3, 0x2, "변형 비트가 10이어야 한다");
}

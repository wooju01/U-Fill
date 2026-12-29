//! 3단계 저장소 테스트: drugs · drug_safety · chat_history · pill_identities · ocr_jobs.
//!
//! InMemory 단위 테스트는 항상 돌고, 라이브 DB 테스트 2개는 `#[ignore]`다.
//! 라이브 테스트는 `TEST_DATABASE_URL`이 없으면 건너뛰고,
//! 있으면 트랜잭션 안에서 확인한 뒤 ROLLBACK한다 (잔재 금지).
//! 호출자가 URL을 주고 `cargo test -- --ignored`로 돌린다.

use std::collections::HashMap;

use sqlx::Row;

use ufill::repositories::chat_history::{
    ChatHistoryRepository, INTERRUPTED_REPLY, InMemoryChatHistoryRepository, make_title,
};
use ufill::repositories::drug_safety::{DrugSafetyLookups, InMemoryDrugSafetyLookups};
use ufill::repositories::drugs::{
    ChunkVector, DrugsRepository, FetchedDrug, FetchedSection, InMemoryDrugsRepository,
    PRIMARY_SOURCE, closest_by_letters, compact_name, has_inserted_letters, letter_similarity,
    match_name, pick_ids,
};
use ufill::repositories::ocr_jobs::{InMemoryOcrJobsRepository, OcrJobRecord, OcrJobsRepository};
use ufill::repositories::pill_identities::{
    InMemoryPillIdentitiesRepository, PillIdentitiesRepository,
};
use ufill::schemas::pill::PillIdentity;

// ── drugs: 이름 비교 함수 ──

#[test]
fn compact_name_괄호와_띄어쓰기를_뺀다() {
    assert_eq!(compact_name("타이레놀 정(수출명) 500"), "타이레놀정500");
    assert_eq!(compact_name("게보린정"), "게보린정");
}

#[test]
fn match_name_표기_차이를_합친다() {
    // Python 실측값과 같다.
    assert_eq!(match_name("유테란캡셀200밀리그람"), "유테란캡슐200mg");
    assert_eq!(match_name("레보론정25mg"), "레보론정25mg");
    assert_eq!(match_name("레보론정25밀리그램"), "레보론정25mg");
}

#[test]
fn letter_similarity_제형이나_함량이_다르면_0이다() {
    assert_eq!(letter_similarity("타이레놀정500", "타이레놀정500"), 1.0);
    assert_eq!(letter_similarity("타이레놀정", "타이레놀캡슐"), 0.0);
    assert_eq!(letter_similarity("타이레놀정500", "타이레놀정600"), 0.0);
    assert_eq!(letter_similarity("가나", "가나"), 0.0);
    // Python 실측값과 같다 (자음·모음으로는 닮음).
    assert!((letter_similarity("역사던캡슐150", "액사딘캡슐150") - 0.75).abs() < 1e-9);
}

#[test]
fn closest_by_letters_가장_닮은_것부터다() {
    let products = vec![
        "액사딘캡슐150".to_string(),
        "타이레놀정500".to_string(),
        "게보린정".to_string(),
    ];
    assert_eq!(
        closest_by_letters("역사던캡슐150", &products, 3),
        vec!["액사딘캡슐150".to_string()]
    );
}

#[test]
fn pick_ids_똑같은_이름_먼저_없으면_괄호_뺀_이름이다() {
    let rows = vec![
        (2_i64, "게보린정".to_string()),
        (1_i64, "타이레놀정(수출용) 500".to_string()),
    ];
    let names = vec![
        "타이레놀정500".to_string(),
        "게보린정".to_string(),
        "없는약".to_string(),
    ];
    let found = pick_ids(&names, &rows);
    assert_eq!(found.get("타이레놀정500"), Some(&1));
    assert_eq!(found.get("게보린정"), Some(&2));
    assert!(!found.contains_key("없는약"));
}

#[test]
fn has_inserted_letters_끼어든_글자를_가려낸다() {
    assert!(has_inserted_letters("알비스정", "알비스톨정"));
    assert!(!has_inserted_letters("디아제팜정", "삼진디아제팜정"));
    assert!(!has_inserted_letters("역사던", "액사딘"));
}

#[test]
fn make_title_길면_자른다() {
    assert_eq!(make_title("두통\n  약  뭐죠?"), "두통 약 뭐죠?");
    let long = "가".repeat(200);
    let title = make_title(&long);
    assert!(title.chars().count() <= 100);
}

// ── drugs: InMemory 저장·조회 ──

fn fetched_drug() -> FetchedDrug {
    FetchedDrug {
        item_code: "T1".to_string(),
        product_name: "타이레놀정500밀리그램".to_string(),
        company_name: Some("한국얀센".to_string()),
        image_url: None,
        updated_at: None,
        sections: vec![FetchedSection {
            section_type: "효능".to_string(),
            body: "두통에 듣는다.".to_string(),
            source: PRIMARY_SOURCE.to_string(),
        }],
        ingredients: vec!["아세트아미노펜".to_string()],
        efficacy_group: Some("해열진통제".to_string()),
        etc_otc: Some("일반의약품".to_string()),
        narcotic_kind: None,
        permit_status: None,
    }
}

#[test]
fn drugs_저장하고_찾는다() {
    let repo = InMemoryDrugsRepository::new();
    let id = repo.save_drug("human", fetched_drug(), PRIMARY_SOURCE, vec![]);
    assert!(id > 0);
    assert!(repo.has_drug("T1"));
    assert!(!repo.has_drug("없음"));
    assert_eq!(repo.drug_id("T1"), Some(id));
    assert_eq!(repo.drug_id("없음"), None);
    assert!(repo.has_source("T1", PRIMARY_SOURCE));
    assert!(!repo.has_source("T1", "식약처 DUR"));

    let found = repo
        .search_drugs("human", "타이레놀")
        .pop()
        .expect("검색 결과");
    assert_eq!(found.product_name, "타이레놀정500밀리그램");
    assert!(repo.search_drugs("animal", "타이레놀").is_empty());

    let detail = repo.get_drug(id).expect("상세");
    assert_eq!(detail.sections.len(), 1);
    assert_eq!(detail.sections[0].section_type, "효능");
    assert!(repo.get_drug(id + 100).is_none());
    assert!(repo.get_food_cautions(id).is_empty());
}

#[test]
fn drugs_이름으로_찾는다() {
    let repo = InMemoryDrugsRepository::new();
    repo.save_drug("human", fetched_drug(), PRIMARY_SOURCE, vec![]);
    let names = repo.names_containing("human", "타이레놀", 10);
    assert_eq!(names, vec!["타이레놀정500밀리그램".to_string()]);
    assert!(repo.names_containing("human", "   ", 10).is_empty());
    let names = repo.names_starting("human", "타이레놀", 10);
    assert_eq!(names, vec!["타이레놀정500밀리그램".to_string()]);
    let ids = repo.ids_by_names("human", &["타이레놀정500밀리그램".to_string()]);
    assert_eq!(ids.len(), 1);
    let by_letters = repo.names_by_letters("human", "타이레놀정500밀리그램", 10);
    assert_eq!(by_letters, vec!["타이레놀정500밀리그램".to_string()]);
    // 메모리에는 pg_trgm이 없어 자음·모음 비교로 대신한다.
    let similar = repo.similar_names("human", "타이레놀정500밀리그램", 10);
    assert_eq!(similar, vec!["타이레놀정500밀리그램".to_string()]);
}

#[test]
fn drugs_적재_흐름이다() {
    let repo = InMemoryDrugsRepository::new();
    // 아직 약이 없으면 DUR 항목도 그대로 둔다.
    let fetched = repo.sections_to_store(fetched_drug(), "식약처 DUR");
    assert_eq!(fetched.sections.len(), 1);
    repo.save_drug("human", fetched_drug(), PRIMARY_SOURCE, vec![]);
    // 설명서가 있는 약의 DUR 항목은 '주의사항'만 남긴다.
    let mut dur = fetched_drug();
    dur.item_code = "T1".to_string();
    dur.sections = vec![
        FetchedSection {
            section_type: "효능".to_string(),
            body: "DUR 효능".to_string(),
            source: "식약처 DUR".to_string(),
        },
        FetchedSection {
            section_type: "주의사항".to_string(),
            body: "DUR 주의".to_string(),
            source: "식약처 DUR".to_string(),
        },
    ];
    let filtered = repo.sections_to_store(dur, "식약처 DUR");
    assert_eq!(filtered.sections.len(), 1);
    assert_eq!(filtered.sections[0].section_type, "주의사항");
    // 청크가 있어야 최신이다.
    assert!(!repo.is_up_to_date("T1", None, PRIMARY_SOURCE));
    let id = repo.drug_id("T1").expect("약 번호");
    let chunks = vec![ChunkVector {
        section_index: 0,
        section_type: "효능".to_string(),
        body: "두통에 듣는다.".to_string(),
        embedding: vec![0.1, 0.2],
    }];
    repo.save_drug("human", fetched_drug(), PRIMARY_SOURCE, chunks);
    assert!(repo.is_up_to_date("T1", None, PRIMARY_SOURCE));
    assert_eq!(repo.drug_id("T1"), Some(id));

    // 병용금기: 없으면 None, 저장하면 조회된다.
    assert!(repo.get_combo_taboos(id).is_none());
    repo.save_combo_taboos(id, vec![], 0, false);
    let (items, total, truncated) = repo.get_combo_taboos(id).expect("조회 기록");
    assert!(items.is_empty());
    assert_eq!((total, truncated), (0, false));
}

// ── drug_safety ──

#[test]
fn drug_safety_저장하고_다시_읽는다() {
    let repo = InMemoryDrugSafetyLookups::new();
    assert!(repo.get("dur", "아세트아미노펜").is_none());
    let value = serde_json::json!({"금기": []});
    repo.save("dur", "아세트아미노펜", value.clone());
    let (got, _at) = repo.get("dur", "아세트아미노펜").expect("저장값");
    assert_eq!(got, value);
    // 덮어쓴다.
    repo.save("dur", "아세트아미노펜", serde_json::json!(1));
    let (got, _) = repo.get("dur", "아세트아미노펜").expect("덮은 값");
    assert_eq!(got, serde_json::json!(1));
}

// ── chat_history ──

#[test]
fn chat_대화방_목록과_이름바꾸기다() {
    let repo = InMemoryChatHistoryRepository::new();
    let first = repo.create_conversation(1, "두통\n 약  뭐죠?");
    assert_eq!(first.title, "두통 약 뭐죠?");
    let second = repo.create_conversation(1, "두 번째 질문");
    assert!(repo.create_conversation(2, "남의 방").id > 0);
    // 최근 순으로, 남의 방은 안 보인다.
    let listed = repo.list_conversations(1, 100);
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, second.id);
    assert_eq!(
        repo.get_conversation(1, first.id).expect("내 방").id,
        first.id
    );
    assert!(repo.get_conversation(2, first.id).is_none());
    // 이름만 바꾸면 목록 순서는 그대로다.
    let renamed = repo
        .rename_conversation(1, first.id, "바꾼 제목")
        .expect("이름 변경");
    assert_eq!(renamed.title, "바꾼 제목");
    let listed = repo.list_conversations(1, 100);
    assert_eq!(listed[0].id, second.id);
    assert!(repo.rename_conversation(2, first.id, "남이 바꿈").is_none());
    // 지우면 말·사진까지 함께 간다.
    assert!(repo.delete_conversation(1, first.id));
    assert!(!repo.delete_conversation(1, first.id));
    assert!(!repo.delete_conversation(2, second.id));
    assert_eq!(repo.delete_all_user(1), 1);
    assert_eq!(repo.list_conversations(1, 100).len(), 0);
}

#[test]
fn chat_말을_넣고_마무리한다() {
    let repo = InMemoryChatHistoryRepository::new();
    let conv = repo.create_conversation(1, "질문");
    let asked = repo.add_message(conv.id, "user", "두통약 뭐죠?", "done", None);
    let pending = repo.add_message(conv.id, "assistant", "", "pending", None);
    let listed = repo.list_messages(conv.id);
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, asked.id);
    assert_eq!(
        repo.get_message(pending.id).expect("답 말").status,
        "pending"
    );
    // 답을 채운다.
    let mut extra = HashMap::new();
    extra.insert("단계".to_string(), serde_json::json!(["개요"]));
    repo.finish_message(
        pending.id,
        "타이레놀을 드세요.",
        "done",
        Some(extra.clone()),
    );
    let done = repo.get_message(pending.id).expect("채운 답");
    assert_eq!(
        (done.content.as_str(), done.status.as_str()),
        ("타이레놀을 드세요.", "done")
    );
    assert_eq!(done.extra, Some(extra));
    // 지운 방의 말은 마무리가 아무 일도 안 한다.
    repo.delete_conversation(1, conv.id);
    repo.finish_message(asked.id, "늦은 답", "done", None);
    assert!(repo.get_message(asked.id).is_none());
}

#[test]
fn chat_끊긴_답을_실패로_바꾼다() {
    let repo = InMemoryChatHistoryRepository::new();
    let conv = repo.create_conversation(1, "질문");
    repo.add_message(conv.id, "assistant", "", "pending", None);
    repo.add_message(conv.id, "assistant", "끝난 답", "done", None);
    assert_eq!(repo.fail_pending(), 1);
    assert_eq!(repo.fail_pending(), 0);
    let listed = repo.list_messages(conv.id);
    assert_eq!(listed[0].status, "error");
    assert_eq!(listed[0].content, INTERRUPTED_REPLY);
}

#[test]
fn chat_사진은_주인만_본다() {
    let repo = InMemoryChatHistoryRepository::new();
    let conv = repo.create_conversation(1, "질문");
    let asked = repo.add_message(conv.id, "user", "이 약 뭐죠?", "done", None);
    repo.save_photo(asked.id, vec![1, 2, 3], "image/jpeg");
    let (data, mime) = repo.get_photo(1, asked.id).expect("내 사진");
    assert_eq!((data, mime.as_str()), (vec![1, 2, 3], "image/jpeg"));
    assert!(repo.get_photo(2, asked.id).is_none());
    // 없는 말에는 사진이 안 붙는다.
    repo.save_photo(asked.id + 100, vec![9], "image/jpeg");
    assert!(repo.get_photo(1, asked.id + 100).is_none());
    // 동의 철회: 대화는 남기고 사진만 지운다.
    assert_eq!(repo.delete_user_photos(1), 1);
    assert!(repo.get_photo(1, asked.id).is_none());
    assert_eq!(repo.list_messages(conv.id).len(), 1);
}

// ── pill_identities ──

fn pill(seq: &str, front: &str, shape: &str, color: &str) -> PillIdentity {
    PillIdentity {
        item_seq: seq.to_string(),
        item_name: format!("약{seq}"),
        entp_name: "제약".to_string(),
        print_front: front.to_string(),
        print_back: String::new(),
        drug_shape: shape.to_string(),
        color_front: color.to_string(),
        color_back: String::new(),
        line_front: String::new(),
        line_back: String::new(),
        form_name: String::new(),
        chart: String::new(),
        image_url: String::new(),
        etc_otc: String::new(),
        class_name: String::new(),
        change_date: String::new(),
    }
}

#[test]
fn pill_넣고_각인과_생김새로_찾는다() {
    let repo = InMemoryPillIdentitiesRepository::new();
    assert_eq!(repo.count(), 0);
    assert!(repo.last_refresh().is_none());
    assert_eq!(repo.upsert_many(vec![]), 0);
    assert_eq!(
        repo.upsert_many(vec![
            pill("A1", "TYL", "원형", "하양"),
            pill("B2", "ABC", "타원형", "노랑"),
        ]),
        2
    );
    assert_eq!(repo.count(), 2);
    // 같은 번호는 덮어쓴다.
    assert_eq!(
        repo.upsert_many(vec![pill("A1", "TYL2", "원형", "하양")]),
        1
    );
    assert_eq!(repo.count(), 2);
    // 각인 포함이면 1점이라 먼저 나온다.
    let found = repo.find_by_imprint(&["TYL".to_string()], 10);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].item_seq, "A1");
    assert!(repo.find_by_imprint(&[], 10).is_empty());
    assert!(repo.find_by_imprint(&["ZZZ".to_string()], 10).is_empty());
    // 모양·색으로 건른다.
    let found = repo.find_by_look(&["원형".to_string()], &[], 10);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].item_seq, "A1");
    let found = repo.find_by_look(&[], &["노랑".to_string()], 10);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].item_seq, "B2");
    assert!(
        repo.find_by_look(&["사각형".to_string()], &[], 10)
            .is_empty()
    );
    repo.record_refresh(2);
    assert!(repo.last_refresh().is_some());
}

// ── ocr_jobs ──

#[test]
fn ocr_기록을_쌓는다() {
    let repo = InMemoryOcrJobsRepository::new();
    repo.save(OcrJobRecord {
        job_id: "aabbcc".to_string(),
        status: "done".to_string(),
        extracted_names: vec!["타이레놀정".to_string()],
        error: None,
    });
    repo.save(OcrJobRecord {
        job_id: "ddeeff".to_string(),
        status: "failed".to_string(),
        extracted_names: vec![],
        error: Some("흐릿함".to_string()),
    });
    let jobs = repo.jobs();
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].extracted_names, vec!["타이레놀정".to_string()]);
    assert_eq!(jobs[1].error.as_deref(), Some("흐릿함"));
    assert!(jobs[0].validate().is_ok());
    assert!(jobs[1].validate().is_ok());
}

// ── 라이브 DB 테스트 (#[ignore]) ──

/// `TEST_DATABASE_URL`이 없으면 건너뛴다.
fn live_url() -> Option<String> {
    std::env::var("TEST_DATABASE_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

/// 1024차원 임베딩 2개를 `drug_chunks`에 넣고 `<=>` 순서를 확인한다.
/// 1024차원 실측은 무거우니 3차원으로 같은 쿼리 모양을 먼저 확인하고 1024차원은 1회만 돈다.
#[tokio::test]
#[ignore]
async fn live_pgvector_cosine_order() {
    let Some(url) = live_url() else {
        eprintln!("TEST_DATABASE_URL이 없어 라이브 pgvector 테스트를 건너뜁니다.");
        return;
    };
    let pool = sqlx::PgPool::connect(&url).await.expect("DB 연결 실패");

    // 3차원: 같은 쿼리 모양 (거리 계산 + 순서 + LIMIT).
    let row = sqlx::query!(r#"SELECT ('[1,0,0]'::vector <=> '[0,0,1]'::vector) AS "d!: f64""#)
        .fetch_one(&pool)
        .await
        .expect("3차원 거리 계산 실패");
    assert!((row.d - 1.0).abs() < 1e-9, "직교 벡터 거리는 1이다");
    let rows = sqlx::query!(
        r#"SELECT v AS "v!: String", ('[1,0,0]'::vector <=> v::vector) AS "d!: f64"
            FROM (VALUES ('[1,0,0]'), ('[1,1,0]'), ('[0,1,0]')) AS t(v)
            ORDER BY ('[1,0,0]'::vector <=> v::vector) LIMIT 2"#
    )
    .fetch_all(&pool)
    .await
    .expect("3차원 순서 확인 실패");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].v, "[1,0,0]");
    assert!(rows[0].d.abs() < 1e-9);
    assert_eq!(rows[1].v, "[1,1,0]");

    // 1024차원: 실제 `drug_chunks` 테이블에 1회.
    let mut tx = pool.begin().await.expect("트랜잭션 시작 실패");
    let drug: (i32,) = sqlx::query_as(
        "INSERT INTO drugs (kind, product_name, source) VALUES ('human', '라이브 벡터 약', '테스트') RETURNING id",
    )
    .fetch_one(&mut *tx)
    .await
    .expect("약 삽입 실패");
    let section: (i32,) = sqlx::query_as(
        "INSERT INTO drug_sections (drug_id, section_type, body, source) VALUES ($1, '효능', '두통', '테스트') RETURNING id",
    )
    .bind(drug.0)
    .fetch_one(&mut *tx)
    .await
    .expect("항목 삽입 실패");
    // 코사인 거리: 같은 방향 0, 직교 1.
    let mut a = vec![0.0_f32; 1024];
    a[0] = 1.0;
    let mut b = vec![0.0_f32; 1024];
    b[1] = 1.0;
    let literal = |v: &[f32]| {
        format!(
            "[{}]",
            v.iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    for (body, emb) in [("청크A", &a), ("청크B", &b)] {
        sqlx::query(
            "INSERT INTO drug_chunks (section_id, body, embedding) VALUES ($1, $2, $3::vector)",
        )
        .bind(section.0)
        .bind(body)
        .bind(literal(emb))
        .execute(&mut *tx)
        .await
        .expect("청크 삽입 실패");
    }
    // `vector` 파라미터는 query! 매핑표에 없어서 미검사 쿼리로 묶는다 (삽입과 같은 모양).
    let rows = sqlx::query(
        r#"SELECT body, (embedding <=> $1::vector) AS d
            FROM drug_chunks WHERE section_id = $2
            ORDER BY (embedding <=> $1::vector) LIMIT 2"#,
    )
    .bind(literal(&a))
    .bind(section.0)
    .fetch_all(&mut *tx)
    .await
    .expect("1024차원 순서 확인 실패");
    assert_eq!(rows.len(), 2);
    let body = |i: usize| {
        rows[i]
            .try_get::<String, _>("body")
            .expect("본문 읽기 실패")
    };
    let dist = |i: usize| rows[i].try_get::<f64, _>("d").expect("거리 읽기 실패");
    assert_eq!(body(0), "청크A");
    assert!(dist(0).abs() < 1e-6);
    assert_eq!(body(1), "청크B");
    assert!((dist(1) - 1.0).abs() < 1e-6);
    tx.rollback().await.expect("롤백 실패");
}

/// `drugs`에 임시 약 2개를 넣고 `word_similarity`·`ILIKE`로 오타 검색을 확인한다.
#[tokio::test]
#[ignore]
async fn live_pg_trgm_typo_search() {
    let Some(url) = live_url() else {
        eprintln!("TEST_DATABASE_URL이 없어 라이브 pg_trgm 테스트를 건너뜁니다.");
        return;
    };
    let pool = sqlx::PgPool::connect(&url).await.expect("DB 연결 실패");
    let mut tx = pool.begin().await.expect("트랜잭션 시작 실패");
    sqlx::query(
        "INSERT INTO drugs (kind, product_name, item_code, source) VALUES
            ('human', '아스피린프로텍트정100밀리그램', 'LIVE1', '테스트'),
            ('human', '게보린정', 'LIVE2', '테스트')",
    )
    .execute(&mut *tx)
    .await
    .expect("약 삽입 실패");

    // 오타('밀리그람')를 `word_similarity`로 찾으면 의도한 약이 먼저 나온다.
    let rows = sqlx::query!(
        r#"SELECT product_name AS "product_name: String",
                word_similarity($1, product_name)::float8 AS "word_sim!: f64"
            FROM drugs
            WHERE kind = 'human'
                AND (similarity($1, product_name) >= 0.3 OR word_similarity($1, product_name) >= 0.6)
            ORDER BY word_similarity($1, product_name) DESC LIMIT 3"#,
        "아스피린프로텍트정100밀리그람"
    )
    .fetch_all(&mut *tx)
    .await
    .expect("오타 검색 실패");
    assert!(!rows.is_empty(), "오타에도 후보가 나와야 한다");
    assert_eq!(rows[0].product_name, "아스피린프로텍트정100밀리그램");
    assert!(rows[0].word_sim >= 0.6);

    // `ILIKE` 부분 검색은 두 약을 가른다.
    let rows = sqlx::query!(
        r#"SELECT product_name AS "product_name: String" FROM drugs
            WHERE kind = 'human' AND product_name ILIKE '%' || $1 || '%'
            ORDER BY product_name"#,
        "아스피린"
    )
    .fetch_all(&mut *tx)
    .await
    .expect("ILIKE 검색 실패");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].product_name, "아스피린프로텍트정100밀리그램");

    tx.rollback().await.expect("롤백 실패");
}

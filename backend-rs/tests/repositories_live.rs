//! Sql 저장소 11종 라이브 테스트: 검증용 DB에서 쓰기→읽기→삭제를 한 번씩 돈다.
//!
//! `#[ignore]`라서 `TEST_DATABASE_URL`을 주고 `cargo test -- --ignored`로만 돈다.
//! 저장소 API가 `PgPool`을 받아 외부 트랜잭션을 주입할 수 없으니,
//! ROLLBACK 대신 각 테스트가 쓴 행을 삭제 API(없으면 직접 DELETE)로 지우고
//! 0건임을 확인한다. 삭제 API 자체를 도는 것이 ROLLBACK보다 적용 범위가 넓다.
//! 삭제 API가 없는 테이블(drugs·pill_identities·drug_safety·ocr_jobs·
//! revoked_sessions)은 직접 DELETE로 치우고, drugs 계열은 FK CASCADE로 함께 지워진다.
//! 테스트끼리 겹치지 않게 키마다 고유 접두(`live-`)를 붙인다 (병렬 실행 대비).

use chrono::Utc;

use sqlx::Row;

use ufill::repositories::care_visits::SqlCareVisitsRepository;
use ufill::repositories::chat_history::SqlChatHistoryRepository;
use ufill::repositories::consents::{SqlConsentFormsRepository, SqlConsentsRepository};
use ufill::repositories::date_memos::SqlDateMemosRepository;
use ufill::repositories::drug_safety::SqlDrugSafetyLookups;
use ufill::repositories::drugs::{ChunkVector, FetchedDrug, FetchedSection, SqlDrugsRepository};
use ufill::repositories::medications::SqlMedicationsRepository;
use ufill::repositories::ocr_jobs::{OcrJobRecord, SqlOcrJobsRepository};
use ufill::repositories::pill_identities::SqlPillIdentitiesRepository;
use ufill::repositories::sessions::SqlSessionsRepository;
use ufill::repositories::users::SqlUsersRepository;
use ufill::schemas::auth::User;
use ufill::schemas::care_visits::CareVisit;
use ufill::schemas::consents::PrivacyConsent;
use ufill::schemas::date_memos::DateMemo;
use ufill::schemas::medications::Medication;
use ufill::schemas::pill::PillIdentity;

fn live_url() -> Option<String> {
    std::env::var("TEST_DATABASE_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

async fn pool() -> Option<sqlx::PgPool> {
    let Some(url) = live_url() else {
        eprintln!("TEST_DATABASE_URL이 없어 라이브 테스트를 건너뜁니다.");
        return None;
    };
    Some(sqlx::PgPool::connect(&url).await.expect("DB 연결 실패"))
}

fn test_user(login_id: &str) -> User {
    User {
        id: 0,
        login_id: login_id.to_string(),
        password_hash: "해시".to_string(),
        nickname: Some("별명".to_string()),
        created_at: Utc::now(),
        status: "approved".to_string(),
        is_admin: false,
    }
}

fn test_med(user_id: &str) -> Medication {
    Medication {
        id: 0,
        user_id: user_id.to_string(),
        drug_id: None,
        origin: String::new(),
        drug_name: "(예시) 감기약".to_string(),
        time_slots: vec!["아침".to_string()],
        memo: None,
        dispense_date: "20261222".to_string(),
        prescriber: String::new(),
        dispenser: String::new(),
        product_name: "(예시) 감기약".to_string(),
        efficacy_class: String::new(),
        ingredient_text: String::new(),
        item_code: String::new(),
        unit: String::new(),
        dose_once: String::new(),
        doses_daily: String::new(),
        days_total: String::new(),
        row_hash: None,
        created_at: Utc::now(),
    }
}

fn test_visit(user_id: &str) -> CareVisit {
    CareVisit {
        id: 0,
        user_id: user_id.to_string(),
        visit_date: "20261222".to_string(),
        institution: "(예시) 의원".to_string(),
        department: String::new(),
        visit_type: "외래".to_string(),
        disease_code: String::new(),
        disease_name: "감기".to_string(),
        visit_days: "1".to_string(),
        total_cost: String::new(),
        benefit_amount: String::new(),
        self_cost: String::new(),
        row_hash: None,
        created_at: Utc::now(),
    }
}

fn test_memo(user_id: &str) -> DateMemo {
    DateMemo {
        id: 0,
        user_id: user_id.to_string(),
        memo_date: "20261222".to_string(),
        text: "라이브 메모".to_string(),
        created_at: Some(Utc::now()),
    }
}

fn test_consent(user_id: &str) -> PrivacyConsent {
    PrivacyConsent {
        id: 0,
        user_id: user_id.to_string(),
        consent_key: "health_info".to_string(),
        version: "2026-12-16".to_string(),
        agreed_at: Utc::now(),
        created_at: Utc::now(),
    }
}

fn live_pill(seq: &str) -> PillIdentity {
    PillIdentity {
        item_seq: seq.to_string(),
        // `find_by_look`이 item_name 순 상위 3000개만 보므로 맨 앞에 오게 한다.
        item_name: format!("가가라이브약{seq}"),
        entp_name: "제약".to_string(),
        print_front: if seq == "LIVE-P-1" {
            "ABC123".to_string()
        } else {
            "XYZ789".to_string()
        },
        print_back: String::new(),
        drug_shape: "원형".to_string(),
        // 운영 데이터와 겹치지 않는 고유 색으로 조건을 좁힌다.
        color_front: "라이브하양".to_string(),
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

/// 사용자를 넣고→찾고→지운다.
#[tokio::test]
#[ignore]
async fn live_users_쓰기읽기삭제() {
    let Some(pool) = pool().await else { return };
    let repo = SqlUsersRepository::new(pool);
    let saved = repo
        .add(test_user("live_u1"))
        .await
        .expect("사용자 추가 실패");
    assert!(saved.id > 0, "DB 자동 번호가 있어야 한다");
    let found = repo.get_by_id(saved.id).await.expect("조회 실패");
    assert_eq!(
        found.expect("추가한 사용자가 있어야 한다").login_id,
        "live_u1"
    );
    assert_eq!(
        repo.get_by_login_id("live_u1")
            .await
            .expect("조회 실패")
            .expect("있어야 한다")
            .id,
        saved.id
    );
    assert!(
        repo.delete(saved.id).await.expect("삭제 실패"),
        "지워져야 한다"
    );
    assert!(repo.get_by_id(saved.id).await.expect("조회 실패").is_none());
    assert!(
        !repo.delete(saved.id).await.expect("삭제 실패"),
        "두 번 지우면 false다"
    );
}

/// 세션을 폐기하고 폐기 여부를 본다. 폐기 기록은 직접 지워 치운다.
#[tokio::test]
#[ignore]
async fn live_sessions_폐기조회() {
    let Some(pool) = pool().await else { return };
    let repo = SqlSessionsRepository::new(pool.clone());
    assert!(!repo.is_revoked("live-sid-1").await.expect("조회 실패"));
    repo.revoke("live-sid-1").await.expect("폐기 실패");
    assert!(repo.is_revoked("live-sid-1").await.expect("조회 실패"));
    repo.revoke("live-sid-1")
        .await
        .expect("중복 폐기는 멱등해야 한다");
    assert!(repo.is_revoked("live-sid-1").await.expect("조회 실패"));
    sqlx::query("DELETE FROM revoked_sessions WHERE sid = 'live-sid-1'")
        .execute(&pool)
        .await
        .expect("뒷정리 실패");
    assert!(!repo.is_revoked("live-sid-1").await.expect("조회 실패"));
}

/// 복약 기록을 넣고→찾고→고치고→지운다. 일괄 삭제도 확인한다.
#[tokio::test]
#[ignore]
async fn live_medications_쓰기읽기삭제() {
    let Some(pool) = pool().await else { return };
    let repo = SqlMedicationsRepository::new(pool);
    // 숫자 문자열이어야 한다 (`parse_user_id`가 정수로 바꾼다).
    let uid = "910011";
    let saved = repo.add(test_med(uid)).await.expect("복약 추가 실패");
    assert!(saved.id > 0);
    let found = repo
        .get(uid, saved.id)
        .await
        .expect("조회 실패")
        .expect("있어야 한다");
    assert_eq!(found.drug_name, "(예시) 감기약");
    assert_eq!(repo.list(uid).await.expect("목록 실패").len(), 1);
    let mut changed = found;
    changed.memo = Some("저녁도 챙기기".to_string());
    let updated = repo.update(changed).await.expect("수정 실패");
    assert_eq!(updated.memo.as_deref(), Some("저녁도 챙기기"));
    assert!(repo.delete(uid, saved.id).await.expect("삭제 실패"));
    assert!(repo.get(uid, saved.id).await.expect("조회 실패").is_none());

    let a = repo.add(test_med(uid)).await.expect("추가 실패");
    let b = repo.add(test_med(uid)).await.expect("추가 실패");
    assert_ne!(a.id, b.id, "자동 번호가 달라야 한다");
    assert_eq!(repo.delete_all(uid).await.expect("일괄 삭제 실패"), 2);
    assert!(repo.list(uid).await.expect("목록 실패").is_empty());
}

/// 진료 기록을 넣고→찾고→고치고→지운다. 일괄 삭제도 확인한다.
#[tokio::test]
#[ignore]
async fn live_care_visits_쓰기읽기삭제() {
    let Some(pool) = pool().await else { return };
    let repo = SqlCareVisitsRepository::new(pool);
    let uid = "910012";
    let saved = repo.add(test_visit(uid)).await.expect("진료 추가 실패");
    assert!(saved.id > 0);
    let found = repo
        .get(uid, saved.id)
        .await
        .expect("조회 실패")
        .expect("있어야 한다");
    assert_eq!(found.disease_name, "감기");
    assert_eq!(repo.list(uid).await.expect("목록 실패").len(), 1);
    let mut changed = found;
    changed.disease_name = "몸살".to_string();
    assert_eq!(
        repo.update(changed).await.expect("수정 실패").disease_name,
        "몸살"
    );
    assert!(repo.delete(uid, saved.id).await.expect("삭제 실패"));
    assert!(repo.get(uid, saved.id).await.expect("조회 실패").is_none());

    repo.add(test_visit(uid)).await.expect("추가 실패");
    repo.add(test_visit(uid)).await.expect("추가 실패");
    assert_eq!(repo.delete_all(uid).await.expect("일괄 삭제 실패"), 2);
    assert!(repo.list(uid).await.expect("목록 실패").is_empty());
}

/// 날짜 메모를 넣고→덮어쓰고→지운다. 일괄 삭제도 확인한다.
#[tokio::test]
#[ignore]
async fn live_date_memos_쓰기읽기삭제() {
    let Some(pool) = pool().await else { return };
    let repo = SqlDateMemosRepository::new(pool);
    let uid = "910013";
    let saved = repo.upsert(test_memo(uid)).await.expect("메모 추가 실패");
    assert_eq!(saved.text, "라이브 메모");
    let mut changed = test_memo(uid);
    changed.text = "고친 메모".to_string();
    assert_eq!(
        repo.upsert(changed).await.expect("덮어쓰기 실패").text,
        "고친 메모"
    );
    let found = repo
        .get(uid, "20261222")
        .await
        .expect("조회 실패")
        .expect("있어야 한다");
    assert_eq!(found.text, "고친 메모");
    assert!(repo.delete(uid, "20261222").await.expect("삭제 실패"));
    assert!(
        repo.get(uid, "20261222")
            .await
            .expect("조회 실패")
            .is_none()
    );

    repo.upsert(test_memo(uid)).await.expect("추가 실패");
    let mut other = test_memo(uid);
    other.memo_date = "20261223".to_string();
    repo.upsert(other).await.expect("추가 실패");
    assert_eq!(repo.delete_all(uid).await.expect("일괄 삭제 실패"), 2);
    assert!(repo.list(uid).await.expect("목록 실패").is_empty());
}

/// 동의 기록을 넣고→찾고→지운다. 사용자 단위 일괄 삭제와 동의서 원문 조회를 본다.
#[tokio::test]
#[ignore]
async fn live_consents_쓰기읽기삭제() {
    let Some(pool) = pool().await else { return };
    let repo = SqlConsentsRepository::new(pool.clone());
    let uid = "910014";
    repo.add(test_consent(uid)).await.expect("동의 추가 실패");
    let found = repo
        .get(uid, "health_info", "2026-12-16")
        .await
        .expect("조회 실패")
        .expect("있어야 한다");
    assert_eq!(found.consent_key, "health_info");
    assert_eq!(repo.delete(uid, "health_info").await.expect("삭제 실패"), 1);
    assert!(
        repo.get(uid, "health_info", "2026-12-16")
            .await
            .expect("조회 실패")
            .is_none()
    );

    repo.add(test_consent(uid)).await.expect("추가 실패");
    let mut other = test_consent(uid);
    other.consent_key = "live_key".to_string();
    repo.add(other).await.expect("추가 실패");
    assert_eq!(repo.delete_user(uid).await.expect("사용자 삭제 실패"), 2);
    assert!(
        repo.get(uid, "health_info", "2026-12-16")
            .await
            .expect("조회 실패")
            .is_none()
    );

    // 동의서 원문은 시드 데이터라 읽기만 본다 (쓰기 없음).
    let forms = SqlConsentFormsRepository::new(pool);
    let form = forms
        .get("health_info")
        .await
        .expect("원문 조회 실패")
        .expect("있어야 한다");
    assert_eq!(form.version, "2026-12-16", "가장 새 버전을 돌려준다");
    assert!(forms.get("없는동의서").await.expect("조회 실패").is_none());
}

/// 대화방을 열고→말을 달고→사진을 붙였다가→방을 지운다 (말·사진 CASCADE).
/// 대화방은 `users` 행이 있어야 열 수 있다 (FK).
#[tokio::test]
#[ignore]
async fn live_chat_history_쓰기읽기삭제() {
    let Some(pool) = pool().await else { return };
    let users = SqlUsersRepository::new(pool.clone());
    let repo = SqlChatHistoryRepository::new(pool.clone());
    let user = users
        .add(test_user("live_chat1"))
        .await
        .expect("사용자 추가 실패");

    let conv = repo
        .create_conversation(user.id, "라이브 대화")
        .await
        .expect("대화방 실패");
    assert_eq!(
        repo.list_conversations(user.id, 10)
            .await
            .expect("목록 실패")
            .len(),
        1
    );
    let msg = repo
        .add_message(conv.id, "user", "안녕", "done", None)
        .await
        .expect("말 추가 실패");
    let msgs = repo.list_messages(conv.id).await.expect("말 목록 실패");
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].content, "안녕");
    repo.finish_message(msg.id, "안녕하세요", "done", None)
        .await
        .expect("마무리 실패");
    let done = repo
        .get_message(msg.id)
        .await
        .expect("조회 실패")
        .expect("있어야 한다");
    assert_eq!(done.content, "안녕하세요");

    repo.save_photo(msg.id, vec![1, 2, 3], "image/png")
        .await
        .expect("사진 저장 실패");
    let photo = repo
        .get_photo(user.id, msg.id)
        .await
        .expect("사진 조회 실패")
        .expect("있어야 한다");
    assert_eq!(photo, (vec![1, 2, 3], "image/png".to_string()));
    // 남의 사진은 안 보인다.
    assert!(
        repo.get_photo(user.id + 1, msg.id)
            .await
            .expect("조회 실패")
            .is_none()
    );

    assert!(
        repo.delete_conversation(user.id, conv.id)
            .await
            .expect("삭제 실패")
    );
    assert!(
        repo.get_conversation(user.id, conv.id)
            .await
            .expect("조회 실패")
            .is_none()
    );
    assert!(
        repo.list_messages(conv.id)
            .await
            .expect("목록 실패")
            .is_empty(),
        "말도 함께 지워진다"
    );
    assert!(
        repo.get_photo(user.id, msg.id)
            .await
            .expect("조회 실패")
            .is_none(),
        "사진도 함께 지워진다"
    );

    assert!(users.delete(user.id).await.expect("사용자 삭제 실패"));
}

/// 약을 적재하고→조회하고→직접 지운다 (적재물은 삭제 API가 없어 CASCADE로 치운다).
#[tokio::test]
#[ignore]
async fn live_drugs_적재조회삭제() {
    let Some(pool) = pool().await else { return };
    let repo = SqlDrugsRepository::new(pool.clone());
    let mut embedding = vec![0.0_f32; 1024];
    embedding[0] = 1.0;
    let fetched = FetchedDrug {
        item_code: "LIVE-DRUG-1".to_string(),
        product_name: "라이브시험정".to_string(),
        company_name: None,
        image_url: None,
        updated_at: None,
        sections: vec![FetchedSection {
            section_type: "효능".to_string(),
            body: "두통에 듣는다.".to_string(),
            source: "테스트출처".to_string(),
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
        body: "두통에 듣는다.".to_string(),
        embedding,
    }];
    let id = repo
        .save_drug("human", fetched, "테스트출처", chunks)
        .await
        .expect("적재 실패");
    assert!(id > 0);
    assert!(repo.has_drug("LIVE-DRUG-1").await.expect("조회 실패"));
    assert_eq!(
        repo.drug_id("LIVE-DRUG-1").await.expect("조회 실패"),
        Some(id)
    );
    assert!(
        repo.is_up_to_date("LIVE-DRUG-1", None, "테스트출처")
            .await
            .expect("조회 실패")
    );
    let detail = repo
        .get_drug(id)
        .await
        .expect("상세 실패")
        .expect("있어야 한다");
    assert_eq!(detail.product_name, "라이브시험정");
    let found = repo
        .search_drugs("human", "라이브시험")
        .await
        .expect("검색 실패");
    assert!(
        found.iter().any(|d| d.id == id),
        "방금 넣은 약이 검색돼야 한다"
    );
    let names = repo
        .names_containing("human", "라이브시험", 10)
        .await
        .expect("검색 실패");
    assert!(names.contains(&"라이브시험정".to_string()));
    assert!(
        repo.get_food_cautions(id)
            .await
            .expect("조회 실패")
            .is_empty()
    );

    // 적재 SQL 경로(조회·최신·병용금기)도 같은 약으로 본다.
    repo.save_combo_taboos(id, vec![], 0, false)
        .await
        .expect("병용 저장 실패");
    let combo = repo
        .get_combo_taboos(id)
        .await
        .expect("병용 조회 실패")
        .expect("있어야 한다");
    assert_eq!(combo.1, 0);

    sqlx::query("DELETE FROM drugs WHERE item_code = 'LIVE-DRUG-1'")
        .execute(&pool)
        .await
        .expect("뒷정리 실패");
    assert!(!repo.has_drug("LIVE-DRUG-1").await.expect("조회 실패"));
    assert!(
        repo.get_drug(id).await.expect("조회 실패").is_none(),
        "항목·청크도 함께 지워진다"
    );
}

/// 안전 조회 캐시를 넣고→덮어쓰고→직접 지운다 (삭제 API가 없다).
#[tokio::test]
#[ignore]
async fn live_drug_safety_쓰기읽기삭제() {
    let Some(pool) = pool().await else { return };
    let repo = SqlDrugSafetyLookups::new(pool.clone());
    let value = serde_json::json!({"주의": "라이브"});
    repo.save("live_kind", "live_key", value.clone())
        .await
        .expect("저장 실패");
    let (got, _) = repo
        .get("live_kind", "live_key")
        .await
        .expect("조회 실패")
        .expect("있어야 한다");
    assert_eq!(got, value);
    let newer = serde_json::json!({"주의": "고침"});
    repo.save("live_kind", "live_key", newer.clone())
        .await
        .expect("덮어쓰기 실패");
    let (got2, _) = repo
        .get("live_kind", "live_key")
        .await
        .expect("조회 실패")
        .expect("있어야 한다");
    assert_eq!(got2, newer, "같은 키는 덮어쓴다");
    assert!(
        repo.get("live_kind", "없는키")
            .await
            .expect("조회 실패")
            .is_none()
    );
    sqlx::query("DELETE FROM drug_safety_lookups WHERE kind = 'live_kind'")
        .execute(&pool)
        .await
        .expect("뒷정리 실패");
    assert!(
        repo.get("live_kind", "live_key")
            .await
            .expect("조회 실패")
            .is_none()
    );
}

/// 낱알 2개를 넣고→각인·생김새로 찾고→직접 지운다 (삭제 API가 없다).
#[tokio::test]
#[ignore]
async fn live_pill_identities_넣고찾고지우기() {
    let Some(pool) = pool().await else { return };
    let repo = SqlPillIdentitiesRepository::new(pool.clone());
    let n = repo
        .upsert_many(vec![live_pill("LIVE-P-1"), live_pill("LIVE-P-2")])
        .await
        .expect("적재 실패");
    assert_eq!(n, 2);
    // 실서비스 기본값(후보 100개)으로 찾는다: limit을 작게 잡으면 운영 데이터의
    // 동점 후보에 밀려 테스트 행이 탈락할 수 있다 (정렬 기준이 Python과 다름).
    // 실서비스는 상한 없이(i64::MAX) 후보를 전부 받아 다시 점수를 매긴다.
    // limit을 작게 잡으면 운영 데이터의 한 글자 각인 1.0 동점에 밀려 탈락한다.
    let by_imprint = repo
        .find_by_imprint(&["ABC123".to_string()], 1000)
        .await
        .expect("각인 검색 실패");
    assert!(
        by_imprint.iter().any(|p| p.item_seq == "LIVE-P-1"),
        "각인으로 찾아야 한다"
    );
    let by_look = repo
        .find_by_look(&["원형".to_string()], &["라이브하양".to_string()], 3000)
        .await
        .expect("생김새 검색 실패");
    assert!(
        by_look.iter().any(|p| p.item_seq == "LIVE-P-1"),
        "생김새로 찾아야 한다"
    );
    sqlx::query("DELETE FROM pill_identities WHERE item_seq LIKE 'LIVE-%'")
        .execute(&pool)
        .await
        .expect("뒷정리 실패");
    let gone = repo
        .find_by_imprint(&["ABC123".to_string()], 10)
        .await
        .expect("조회 실패");
    assert!(
        gone.iter().all(|p| !p.item_seq.starts_with("LIVE-")),
        "지운 테스트 행은 안 나와야 한다 (운영 데이터는 나올 수 있음)"
    );
}

/// 봉투 기록을 저장하고 멱등·형식 오류를 본 뒤 직접 지운다 (조회 API가 없다).
#[tokio::test]
#[ignore]
async fn live_ocr_jobs_저장멱등삭제() {
    let Some(pool) = pool().await else { return };
    let repo = SqlOcrJobsRepository::new(pool.clone());
    let job_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let job = OcrJobRecord {
        job_id: job_id.to_string(),
        status: "done".to_string(),
        extracted_names: vec!["타이레놀".to_string()],
        error: None,
    };
    repo.save(job.clone()).await.expect("저장 실패");
    repo.save(job)
        .await
        .expect("같은 작업 저장은 멱등해야 한다");
    let row = sqlx::query(
        "SELECT COUNT(*) AS c FROM ocr_jobs WHERE id = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'",
    )
    .fetch_one(&pool)
    .await
    .expect("개수 조회 실패");
    let count: i64 = row.try_get("c").expect("개수 읽기 실패");
    assert_eq!(count, 1, "중복 저장이 한 건으로 합쳐져야 한다");
    let bad = OcrJobRecord {
        job_id: "xyz".to_string(),
        ..job_fields_done()
    };
    assert!(repo.save(bad).await.is_err(), "hex가 아니면 실패해야 한다");
    sqlx::query("DELETE FROM ocr_jobs WHERE id = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'")
        .execute(&pool)
        .await
        .expect("뒷정리 실패");
    let row = sqlx::query(
        "SELECT COUNT(*) AS c FROM ocr_jobs WHERE id = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'",
    )
    .fetch_one(&pool)
    .await
    .expect("조회 실패");
    let gone: i64 = row.try_get("c").expect("개수 읽기 실패");
    assert_eq!(gone, 0);
}

fn job_fields_done() -> OcrJobRecord {
    OcrJobRecord {
        job_id: String::new(),
        status: "done".to_string(),
        extracted_names: vec![],
        error: None,
    }
}

/// 동의 철회 순서(서비스와 같은 호출 순서): 투약·진료·사진·동의 기록을 지운다.
/// 대화 글은 남고 사진만 지워진다.
#[tokio::test]
#[ignore]
async fn live_withdraw_consent_연쇄삭제() {
    let Some(pool) = pool().await else { return };
    let users = SqlUsersRepository::new(pool.clone());
    let consents = SqlConsentsRepository::new(pool.clone());
    let meds = SqlMedicationsRepository::new(pool.clone());
    let visits = SqlCareVisitsRepository::new(pool.clone());
    let chat = SqlChatHistoryRepository::new(pool.clone());

    let user = users
        .add(test_user("live_wc"))
        .await
        .expect("사용자 추가 실패");
    let uid = user.id.to_string();
    consents
        .add(test_consent(&uid))
        .await
        .expect("동의 추가 실패");
    meds.add(test_med(&uid)).await.expect("복약 추가 실패");
    visits.add(test_visit(&uid)).await.expect("진료 추가 실패");
    let conv = chat
        .create_conversation(user.id, "철회 전 대화")
        .await
        .expect("대화방 실패");
    let msg = chat
        .add_message(conv.id, "user", "사진 봐줘", "done", None)
        .await
        .expect("말 실패");
    chat.save_photo(msg.id, vec![9], "image/png")
        .await
        .expect("사진 실패");

    // 서비스 `withdraw_consent`와 같은 순서.
    let deleted_meds = meds.delete_all(&uid).await.expect("복약 삭제 실패");
    let deleted_visits = visits.delete_all(&uid).await.expect("진료 삭제 실패");
    let deleted_photos = chat
        .delete_user_photos(user.id)
        .await
        .expect("사진 삭제 실패");
    let deleted_consents = consents
        .delete(&uid, "health_info")
        .await
        .expect("동의 삭제 실패");
    assert_eq!(
        (
            deleted_meds,
            deleted_visits,
            deleted_photos,
            deleted_consents
        ),
        (1, 1, 1, 1)
    );

    assert!(meds.list(&uid).await.expect("조회 실패").is_empty());
    assert!(visits.list(&uid).await.expect("조회 실패").is_empty());
    assert!(
        chat.get_photo(user.id, msg.id)
            .await
            .expect("조회 실패")
            .is_none(),
        "사진만 지워진다"
    );
    assert!(
        chat.get_conversation(user.id, conv.id)
            .await
            .expect("조회 실패")
            .is_some(),
        "대화 글은 남는다"
    );
    assert!(
        consents
            .get(&uid, "health_info", "2026-12-16")
            .await
            .expect("조회 실패")
            .is_none()
    );

    assert!(
        chat.delete_conversation(user.id, conv.id)
            .await
            .expect("뒷정리 실패")
    );
    assert!(users.delete(user.id).await.expect("뒷정리 실패"));
}

/// 회원 탈퇴 순서(서비스와 같은 호출 순서): 전부 지우고 세션을 폐기한다.
#[tokio::test]
#[ignore]
async fn live_withdraw_account_연쇄삭제() {
    let Some(pool) = pool().await else { return };
    let users = SqlUsersRepository::new(pool.clone());
    let consents = SqlConsentsRepository::new(pool.clone());
    let meds = SqlMedicationsRepository::new(pool.clone());
    let visits = SqlCareVisitsRepository::new(pool.clone());
    let memos = SqlDateMemosRepository::new(pool.clone());
    let chat = SqlChatHistoryRepository::new(pool.clone());
    let sessions = SqlSessionsRepository::new(pool.clone());

    let user = users
        .add(test_user("live_wd"))
        .await
        .expect("사용자 추가 실패");
    let uid = user.id.to_string();
    assert!(
        users.get_by_id(user.id).await.expect("조회 실패").is_some(),
        "없는 계정은 탈퇴 불가"
    );
    meds.add(test_med(&uid)).await.expect("복약 추가 실패");
    visits.add(test_visit(&uid)).await.expect("진료 추가 실패");
    memos.upsert(test_memo(&uid)).await.expect("메모 추가 실패");
    consents
        .add(test_consent(&uid))
        .await
        .expect("동의 추가 실패");
    chat.create_conversation(user.id, "탈퇴 전 대화")
        .await
        .expect("대화방 실패");
    let sid = "live-sid-wd";

    // 서비스 `withdraw_account`와 같은 순서.
    assert_eq!(meds.delete_all(&uid).await.expect("복약 삭제 실패"), 1);
    assert_eq!(visits.delete_all(&uid).await.expect("진료 삭제 실패"), 1);
    assert_eq!(memos.delete_all(&uid).await.expect("메모 삭제 실패"), 1);
    assert_eq!(consents.delete_user(&uid).await.expect("동의 삭제 실패"), 1);
    assert_eq!(
        chat.delete_all_user(user.id).await.expect("대화 삭제 실패"),
        1
    );
    sessions.revoke(sid).await.expect("세션 폐기 실패");
    assert!(users.delete(user.id).await.expect("계정 삭제 실패"));

    assert!(meds.list(&uid).await.expect("조회 실패").is_empty());
    assert!(visits.list(&uid).await.expect("조회 실패").is_empty());
    assert!(memos.list(&uid).await.expect("조회 실패").is_empty());
    assert!(
        consents
            .get(&uid, "health_info", "2026-12-16")
            .await
            .expect("조회 실패")
            .is_none()
    );
    assert!(
        chat.list_conversations(user.id, 10)
            .await
            .expect("조회 실패")
            .is_empty()
    );
    assert!(
        sessions.is_revoked(sid).await.expect("조회 실패"),
        "세션은 폐기 표시로 남는다"
    );
    assert!(users.get_by_id(user.id).await.expect("조회 실패").is_none());

    sqlx::query("DELETE FROM revoked_sessions WHERE sid = 'live-sid-wd'")
        .execute(&pool)
        .await
        .expect("뒷정리 실패");
}

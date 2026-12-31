//! 저장소 6종 InMemory 단위 테스트. Python `repositories/` 동작과 대조한다.
//!
//! 추가·조회·삭제·중복 방지·연쇄 삭제(사용자 단위 일괄 삭제)를 본다.
//! `cargo` 실행은 이 작업에서 금지되어 있어, 이 파일은 실행하지 않고 눈으로만 맞췄다.

use chrono::Utc;

use ufill::repositories::care_visits::{CareVisitsRepository, InMemoryCareVisitsRepository};
use ufill::repositories::consents::{
    ConsentFormsRepository, ConsentsRepository, InMemoryConsentFormsRepository,
    InMemoryConsentsRepository,
};
use ufill::repositories::date_memos::{DateMemosRepository, InMemoryDateMemosRepository};
use ufill::repositories::medications::{InMemoryMedicationsRepository, MedicationsRepository};
use ufill::repositories::sessions::{InMemorySessionsRepository, SessionsRepository};
use ufill::repositories::users::{InMemoryUsersRepository, UsersRepository};
use ufill::schemas::auth::User;
use ufill::schemas::care_visits::CareVisit;
use ufill::schemas::consents::PrivacyConsent;
use ufill::schemas::date_memos::DateMemo;
use ufill::schemas::medications::Medication;

fn test_user(id: i64, login_id: &str) -> User {
    User {
        id,
        login_id: login_id.to_string(),
        password_hash: "해시".to_string(),
        nickname: Some("별명".to_string()),
        created_at: Utc::now(),
        status: "approved".to_string(),
        is_admin: false,
    }
}

fn test_consent(id: i64, user_id: &str, key: &str, version: &str) -> PrivacyConsent {
    PrivacyConsent {
        id,
        user_id: user_id.to_string(),
        consent_key: key.to_string(),
        version: version.to_string(),
        agreed_at: Utc::now(),
        created_at: Utc::now(),
    }
}

fn test_memo(user_id: &str, date: &str, text: &str) -> DateMemo {
    DateMemo {
        id: 0,
        user_id: user_id.to_string(),
        memo_date: date.to_string(),
        text: text.to_string(),
        created_at: Some(Utc::now()),
    }
}

fn test_med(id: i64, user_id: &str, date: &str) -> Medication {
    Medication {
        id,
        user_id: user_id.to_string(),
        drug_id: None,
        origin: String::new(),
        drug_name: "(예시) 감기약".to_string(),
        time_slots: vec!["아침".to_string()],
        memo: None,
        dispense_date: date.to_string(),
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

fn test_visit(id: i64, user_id: &str, date: &str) -> CareVisit {
    CareVisit {
        id,
        user_id: user_id.to_string(),
        visit_date: date.to_string(),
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

#[test]
fn users_추가조회삭제와_다음번호() {
    let mut repo = InMemoryUsersRepository::new();
    assert_eq!(repo.next_id(), 1);

    let id = repo.next_id();
    repo.add(test_user(id, "hong"));
    assert_eq!(repo.next_id(), 2);

    let found = repo.get_by_id(id).unwrap();
    assert_eq!(found.login_id, "hong");
    assert_eq!(repo.get_by_login_id("hong").unwrap().id, id);
    assert!(repo.get_by_id(999).is_none());
    assert!(repo.get_by_login_id("없음").is_none());

    assert!(repo.delete(id));
    assert!(!repo.delete(id));
    assert_eq!(repo.next_id(), 1);
}

#[test]
fn users_씨앗으로_시작() {
    let repo = InMemoryUsersRepository::with_seed(vec![test_user(7, "kim")]);
    assert_eq!(repo.get_by_login_id("kim").unwrap().id, 7);
    assert_eq!(repo.next_id(), 8);
}

#[test]
fn sessions_폐기와_조회() {
    let mut repo = InMemorySessionsRepository::new();
    assert!(!repo.is_revoked("sid-1"));

    repo.revoke("sid-1");
    assert!(repo.is_revoked("sid-1"));
    // 중복 폐기는 멱등이다.
    repo.revoke("sid-1");
    assert!(repo.is_revoked("sid-1"));
    assert!(!repo.is_revoked("sid-2"));
}

#[test]
fn sessions_씨앗으로_시작() {
    let mut repo = InMemorySessionsRepository::with_seed(vec!["sid-9".to_string()]);
    assert!(repo.is_revoked("sid-9"));
}

#[test]
fn consents_추가조회와_버전구분() {
    let mut repo = InMemoryConsentsRepository::new();
    assert_eq!(repo.next_id(), 1);

    repo.add(test_consent(1, "1", "health_info", "2026-12-14"));
    repo.add(test_consent(2, "1", "health_info", "2026-12-16"));
    assert_eq!(repo.next_id(), 3);

    assert!(repo.get("1", "health_info", "2026-12-16").is_some());
    assert!(repo.get("1", "health_info", "2026-12-10").is_none());
    assert!(repo.get("2", "health_info", "2026-12-16").is_none());
}

#[test]
fn consents_삭제는_키단위_탈퇴는_사용자단위() {
    let mut repo = InMemoryConsentsRepository::new();
    repo.add(test_consent(1, "1", "health_info", "2026-12-16"));
    repo.add(test_consent(2, "1", "health_info", "2026-12-14"));
    repo.add(test_consent(3, "1", "other_key", "2026-12-16"));
    repo.add(test_consent(4, "2", "health_info", "2026-12-16"));

    // 같은 키의 두 버전이 함께 지워진다.
    assert_eq!(repo.delete("1", "health_info"), 2);
    // 다른 키는 남는다 (원본과 동일).
    assert!(repo.get("1", "other_key", "2026-12-16").is_some());
    assert_eq!(repo.delete("1", "health_info"), 0);

    // 탈퇴는 그 사용자의 기록만 지운다.
    assert_eq!(repo.delete_user("1"), 1);
    assert_eq!(repo.delete_user("1"), 0);
    assert!(repo.get("2", "health_info", "2026-12-16").is_some());
}

#[test]
fn consent_forms_키는_최신버전() {
    let repo = InMemoryConsentFormsRepository::new();
    let form = repo.get("health_info").unwrap();
    assert_eq!(form.version, "2026-12-29");
    assert!(repo.get("없는키").is_none());
}

#[test]
fn analysis_photos_넣고세고지우기() {
    use ufill::repositories::analysis_photos::{
        AnalysisPhotosRepository, InMemoryAnalysisPhotosRepository,
    };
    let repo = InMemoryAnalysisPhotosRepository::new();
    repo.add(1, "envelope", vec![1, 2, 3], "image/jpeg");
    repo.add(1, "pill_front", vec![4, 5], "image/jpeg");
    repo.add(2, "envelope", vec![6], "image/jpeg");
    assert_eq!(repo.count_user(1), 2);
    assert_eq!(repo.count_user(2), 1);
    assert_eq!(repo.count_user(9), 0);
    assert_eq!(repo.delete_user(1), 2);
    assert_eq!(repo.count_user(1), 0);
    assert_eq!(repo.count_user(2), 1);
}

#[test]
fn date_memos_올리고덮고지우기() {
    let mut repo = InMemoryDateMemosRepository::new();

    repo.upsert(test_memo("1", "20261222", "첫 메모"));
    assert_eq!(repo.get("1", "20261222").unwrap().text, "첫 메모");

    // 같은 날짜는 덮어쓴다 (upsert).
    repo.upsert(test_memo("1", "20261222", "고친 메모"));
    assert_eq!(repo.get("1", "20261222").unwrap().text, "고친 메모");
    assert_eq!(repo.list("1").len(), 1);

    // 다른 사용자는 따로 논다.
    repo.upsert(test_memo("2", "20261222", "남 메모"));
    assert_eq!(repo.list("1").len(), 1);
    assert_eq!(repo.list("2").len(), 1);

    assert!(repo.delete("1", "20261222"));
    assert!(!repo.delete("1", "20261222"));
    assert_eq!(repo.delete_all("2"), 1);
    assert_eq!(repo.delete_all("2"), 0);
}

#[test]
fn medications_추가조회고치기지우기() {
    let mut repo = InMemoryMedicationsRepository::new();
    assert_eq!(repo.next_id(), 1);

    let id = repo.next_id();
    repo.add(test_med(id, "1", "20261201"));
    assert_eq!(repo.next_id(), id + 1);
    assert_eq!(repo.list("1").len(), 1);
    assert!(repo.list("2").is_empty());
    assert_eq!(repo.get("1", id).unwrap().drug_name, "(예시) 감기약");
    assert!(repo.get("2", id).is_none());

    // 전체 교체 저장이다.
    let mut changed = test_med(id, "1", "20261201");
    changed.memo = Some("저녁만".to_string());
    repo.update(changed);
    assert_eq!(repo.get("1", id).unwrap().memo.as_deref(), Some("저녁만"));

    assert!(repo.delete("1", id));
    assert!(!repo.delete("1", id));
}

#[test]
fn medications_날짜삭제와_전체삭제() {
    let mut repo = InMemoryMedicationsRepository::new();
    repo.add(test_med(1, "1", "20261201"));
    repo.add(test_med(2, "1", "20261201"));
    repo.add(test_med(3, "1", "20261202"));
    repo.add(test_med(4, "2", "20261201"));

    assert_eq!(repo.delete_by_date("1", "20261201"), 2);
    assert_eq!(repo.list("1").len(), 1);
    assert_eq!(repo.delete_all("1"), 1);
    assert_eq!(repo.delete_all("1"), 0);
    // 다른 사용자는 남는다.
    assert_eq!(repo.list("2").len(), 1);
}

#[test]
fn care_visits_추가조회고치기지우기() {
    let mut repo = InMemoryCareVisitsRepository::new();
    assert_eq!(repo.next_id(), 1);

    let id = repo.next_id();
    repo.add(test_visit(id, "1", "20261201"));
    assert_eq!(repo.get("1", id).unwrap().disease_name, "감기");
    assert!(repo.get("2", id).is_none());

    let mut changed = test_visit(id, "1", "20261201");
    changed.disease_name = "독감".to_string();
    repo.update(changed);
    assert_eq!(repo.get("1", id).unwrap().disease_name, "독감");

    assert!(repo.delete("1", id));
    assert!(!repo.delete("1", id));
}

#[test]
fn care_visits_날짜삭제와_전체삭제() {
    let mut repo = InMemoryCareVisitsRepository::new();
    repo.add(test_visit(1, "1", "20261201"));
    repo.add(test_visit(2, "1", "20261201"));
    repo.add(test_visit(3, "1", "20261202"));
    repo.add(test_visit(4, "2", "20261201"));

    assert_eq!(repo.delete_by_date("1", "20261201"), 2);
    assert_eq!(repo.delete_all("1"), 1);
    assert_eq!(repo.delete_all("1"), 0);
    assert_eq!(repo.list("2").len(), 1);
}

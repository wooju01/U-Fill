//! F12 복용 요약·F08/F09 조합 경고 실경로: 규칙 줄 계산 + mock LLM 한 줄, mock DUR 판정.
//! 실서버·실키·네트워크 없이 mock 상태로만 본다.

mod common;

use axum::http::StatusCode;
use serde_json::json;
use ufill::repositories::medications::{InMemoryMedicationsRepository, MedicationsRepository};
use ufill::schemas::medications::Medication;
use ufill::services::{interactions, summary};

fn med(
    id: i64,
    user: &str,
    drug_id: Option<i64>,
    name: &str,
    slots: &[&str],
    dispense: &str,
    days: &str,
) -> Medication {
    Medication {
        id,
        user_id: user.to_string(),
        drug_id,
        origin: String::new(),
        drug_name: name.to_string(),
        time_slots: slots.iter().map(|s| s.to_string()).collect(),
        memo: None,
        dispense_date: dispense.to_string(),
        prescriber: String::new(),
        dispenser: String::new(),
        product_name: name.to_string(),
        efficacy_class: String::new(),
        ingredient_text: String::new(),
        item_code: String::new(),
        unit: String::new(),
        dose_once: String::new(),
        doses_daily: String::new(),
        days_total: days.to_string(),
        row_hash: None,
        created_at: chrono::Utc::now(),
    }
}

/// 오늘 날짜를 조제일자(YYYYMMDD)로 돌려준다.
fn today_code() -> String {
    chrono::Local::now()
        .date_naive()
        .format("%Y%m%d")
        .to_string()
}

#[test]
fn 복용중_판정_조제일자없으면_먹는중() {
    let m = med(1, "u", None, "약", &[], "", "");
    assert!(summary::is_current(
        &m,
        chrono::NaiveDate::from_ymd_opt(2026, 12, 29).unwrap()
    ));
}

#[test]
fn 복용중_판정_오래된처방은_제외() {
    let m = med(1, "u", None, "약", &[], "20200101", "30일");
    assert!(!summary::is_current(
        &m,
        chrono::NaiveDate::from_ymd_opt(2026, 12, 29).unwrap()
    ));
}

#[test]
fn 복용중_판정_깨진날짜는_거짓() {
    let m = med(1, "u", None, "약", &[], "날짜모름", "30일");
    assert!(!summary::is_current(
        &m,
        chrono::NaiveDate::from_ymd_opt(2026, 12, 29).unwrap()
    ));
}

#[tokio::test]
async fn 요약_빈목록이면_안내한줄() {
    let state = common::mock_state();
    let res = summary::summarize(&state, "u1").await.unwrap();
    assert_eq!(res.med_count, 0);
    assert_eq!(res.lines, vec!["등록된 약이 없습니다.".to_string()]);
}

#[tokio::test]
async fn 요약_두개면_규칙줄과_mock한줄() {
    let state = common::mock_state();
    let today = today_code();
    {
        let mut meds = state.mem.medications.lock().expect("잠금 오류");
        meds.add(med(
            1,
            "u1",
            Some(1),
            "해열진통정 500mg (예시)",
            &["아침"],
            &today,
            "30일",
        ));
        meds.add(med(
            2,
            "u1",
            Some(2),
            "종합감기시럽 (예시)",
            &["저녁"],
            &today,
            "30일",
        ));
    }
    let res = summary::summarize(&state, "u1").await.unwrap();
    assert_eq!(res.med_count, 2);
    assert_eq!(res.lines.len(), 3);
    assert_eq!(
        res.lines[0],
        "등록된 약 2개를 아침, 저녁에 복용하고 있습니다."
    );
    // mock 예시 규칙: 효능군 중복 1 + 같은 성분 중복 1 = 경고 2건.
    assert!(
        res.lines[1].contains("경고 2건"),
        "둘째 줄: {}",
        res.lines[1]
    );
    assert_eq!(res.lines[2], format!("[mock 설명] {}", res.lines[0]));
}

#[tokio::test]
async fn 요약_한개면_조합경고건너뜀() {
    let state = common::mock_state();
    let today = today_code();
    {
        let mut meds = state.mem.medications.lock().expect("잠금 오류");
        meds.add(med(
            1,
            "u1",
            Some(1),
            "해열진통정 500mg (예시)",
            &["아침"],
            &today,
            "30일",
        ));
    }
    let res = summary::summarize(&state, "u1").await.unwrap();
    assert_eq!(res.lines.len(), 3);
    assert_eq!(
        res.lines[1],
        "지금 먹는 약이 2개보다 적어 조합 경고는 확인하지 않았습니다."
    );
    assert!(res.lines[2].starts_with("[mock 설명] "));
}

#[tokio::test]
async fn 판정_모름번호는_확인못함으로() {
    let state = common::mock_state();
    let j = interactions::judge_interactions(&state, &[1, 999999], true)
        .await
        .unwrap();
    assert!(j.contraindications.is_empty());
    assert!(j.duplicates.is_empty());
    assert!(j.same_ingredients.is_empty());
    assert_eq!(j.unchecked, vec!["약 번호 999999".to_string()]);
}

#[tokio::test]
async fn 조합경고_병용금기면_mock설명() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "parity").await;
    let (status, body) = common::call(
        &app,
        "POST",
        "/api/v1/interactions",
        Some(&auth),
        Some(json!({"drug_ids": [3, 4]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["contraindications"].as_array().unwrap().len(), 1);
    assert_eq!(body["contraindications"][0]["drug_a"], "항응고정 (예시)");
    assert!(
        body["explanation"]
            .as_str()
            .unwrap()
            .starts_with("[mock 설명] 병용금기: ")
    );
}

#[tokio::test]
async fn 조합경고_설명없이_판정만() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "parity").await;
    let (status, body) = common::call(
        &app,
        "POST",
        "/api/v1/interactions",
        Some(&auth),
        Some(json!({"drug_ids": [1, 2, 3, 4], "explain": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["contraindications"].as_array().unwrap().len(), 1);
    assert!(!body["duplicates"].as_array().unwrap().is_empty());
    assert!(!body["same_ingredients"].as_array().unwrap().is_empty());
    // AI 없이 판정만: 경고 안내 문장에 상담 권유가 있다.
    assert!(body["explanation"].as_str().unwrap().contains("상의"));
}

#[tokio::test]
async fn 조합경고_없으면_안내문() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "parity").await;
    let (status, body) = common::call(
        &app,
        "POST",
        "/api/v1/interactions",
        Some(&auth),
        Some(json!({"drug_ids": [11, 21]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["contraindications"].as_array().unwrap().is_empty());
    assert!(body["duplicates"].as_array().unwrap().is_empty());
    assert!(body["same_ingredients"].as_array().unwrap().is_empty());
    assert!(body["unchecked"].as_array().unwrap().is_empty());
    assert!(
        body["explanation"]
            .as_str()
            .unwrap()
            .contains("안전하다는 뜻은 아니니")
    );
}

#[tokio::test]
async fn 조합경고_없는약은_404() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "parity").await;
    let (status, body) = common::call(
        &app,
        "POST",
        "/api/v1/interactions",
        Some(&auth),
        Some(json!({"drug_ids": [1, 999999]})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "NOT_FOUND");
}

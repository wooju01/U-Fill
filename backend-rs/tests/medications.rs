//! 복약 그룹(복약·진찰·메모·복용주의) 픽스처 테스트.
//!
//! `parity/fixtures.json`에서 이름이 `meds_*`, `memos_*`, `visits_*`인 항목을
//! 실제 HTTP로 호출해 상태·본문을 비교한다. 각 픽스처마다 로그인→(준비)→호출→비교다.
//! signup·login 본문은 `{"login_id": "parity2", "password": "비밀번호1234"}`다.
//!
//! 주의 픽스처 날짜는 `scrub_dates(body, "2026-12-22", "2026-11-23")`로 고정한다
//! (Python·Rust 모두 오늘 기준이라 값 자체는 비교하지 않는다).
//! 시각(`created_at` 등)은 매번 바뀌므로 픽스처의 `<VOLATILE>` 자리에 실제 값을 채워 비교한다.

mod common;

use axum::http::StatusCode;

/// 픽스처 응답의 `<VOLATILE>` 자리에 실제 값을 채운다 (시각처럼 매번 바뀌는 값).
fn fill_volatile(expected: &mut serde_json::Value, actual: &serde_json::Value) {
    if expected == &serde_json::Value::String("<VOLATILE>".to_string()) {
        *expected = actual.clone();
        return;
    }
    match (expected, actual) {
        (serde_json::Value::Object(map), serde_json::Value::Object(actual_map)) => {
            for (key, value) in map.iter_mut() {
                if let Some(actual_value) = actual_map.get(key) {
                    fill_volatile(value, actual_value);
                }
            }
        }
        (serde_json::Value::Array(items), serde_json::Value::Array(actual_items)) => {
            for (value, actual_value) in items.iter_mut().zip(actual_items.iter()) {
                fill_volatile(value, actual_value);
            }
        }
        _ => {}
    }
}

/// 픽스처 하나를 실행한다: 로그인→(준비 호출)→본 호출→상태+본문 비교.
async fn run_fixture(
    name: &str,
    setups: Vec<(String, String, Option<serde_json::Value>)>,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) {
    run_fixture_inner(name, setups, method, uri, body, None).await;
}

/// `today`가 있으면 준비 본문·기대 응답의 고정 조제일자(`20261222`)를
/// 그 날짜로 바꿔 실행일 기준 상대 날짜로 검증한다 (오늘약처럼 오늘을 가리는 경우).
async fn run_fixture_inner(
    name: &str,
    setups: Vec<(String, String, Option<serde_json::Value>)>,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
    today: Option<String>,
) {
    let shift = |value: serde_json::Value| match &today {
        None => value,
        Some(day) => {
            let raw = serde_json::to_string(&value).expect("본문 직렬화");
            serde_json::from_str(&raw.replace("20261222", day)).expect("본문 역직렬화")
        }
    };
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "parity2").await;
    for (setup_method, setup_uri, setup_body) in setups {
        let setup_body = setup_body.map(&shift);
        let (status, _) =
            common::call(&app, &setup_method, &setup_uri, Some(&auth), setup_body).await;
        assert!(status.is_success(), "{name} 준비 호출 실패: {status}");
    }
    let wanted = common::fixture(name);
    let (status, actual) = common::call(&app, method, uri, Some(&auth), body).await;
    assert_eq!(
        status,
        StatusCode::from_u16(wanted["status"].as_u64().expect("상태") as u16).expect("상태 코드")
    );
    let mut actual = common::scrub_request_id(actual);
    actual = common::scrub_dates(actual, "2026-12-22", "2026-11-23");
    let mut expected = shift(wanted["response"].clone());
    expected = common::scrub_request_id(expected);
    expected = common::scrub_dates(expected, "2026-12-22", "2026-11-23");
    fill_volatile(&mut expected, &actual);
    assert_eq!(actual, expected, "{name} 본문 불일치");
}

/// 픽스처 요청 본문을 꺼낸다 (`null`이면 본문 없음).
fn request_of(name: &str) -> Option<serde_json::Value> {
    let wanted = common::fixture(name);
    match &wanted["request"] {
        serde_json::Value::Null => None,
        body => Some(body.clone()),
    }
}

/// 본 호출 전에 같은 본문으로 미리 등록한다 (수정·삭제·조회 픽스처용).
fn setup_add(name: &str, path: &str) -> Vec<(String, String, Option<serde_json::Value>)> {
    vec![("POST".to_string(), path.to_string(), request_of(name))]
}

/// 복약 등록 본문으로 미리 등록한다 (주의·현재·일자삭제 픽스처용).
fn setup_med() -> Vec<(String, String, Option<serde_json::Value>)> {
    vec![(
        "POST".to_string(),
        "/api/v1/medications".to_string(),
        request_of("meds_add"),
    )]
}

/// 진찰 등록 본문으로 미리 등록한다 (진찰 목록·수정·삭제 픽스처용).
fn setup_visit() -> Vec<(String, String, Option<serde_json::Value>)> {
    vec![(
        "POST".to_string(),
        "/api/v1/medications/visits".to_string(),
        request_of("visits_add"),
    )]
}

/// 일자별 메모를 미리 쓴다 (메모 목록 픽스처용).
fn setup_memo() -> Vec<(String, String, Option<serde_json::Value>)> {
    vec![(
        "PUT".to_string(),
        "/api/v1/medications/date-memos/20261222".to_string(),
        request_of("memos_upsert"),
    )]
}

#[tokio::test]
async fn 복약_목록_비어있음() {
    run_fixture(
        "medications_empty",
        vec![],
        "GET",
        "/api/v1/medications",
        None,
    )
    .await;
}

#[tokio::test]
async fn 복약_등록() {
    run_fixture(
        "meds_add",
        vec![],
        "POST",
        "/api/v1/medications",
        request_of("meds_add"),
    )
    .await;
}

#[tokio::test]
async fn 복약_수정() {
    run_fixture(
        "meds_update",
        setup_add("meds_update", "/api/v1/medications"),
        "PUT",
        "/api/v1/medications/1",
        request_of("meds_update"),
    )
    .await;
}

#[tokio::test]
async fn 복약_삭제() {
    run_fixture(
        "meds_delete",
        setup_med(),
        "DELETE",
        "/api/v1/medications/1",
        None,
    )
    .await;
}

#[tokio::test]
async fn 복약_일자삭제() {
    run_fixture(
        "meds_delete_by_date",
        setup_med(),
        "DELETE",
        "/api/v1/medications/by-date/20261222",
        None,
    )
    .await;
}

#[tokio::test]
async fn 복약_오늘약() {
    // 조제일=오늘이면 복용일수 안에 들어 언제 돌려도 오늘약에 나온다.
    let today = chrono::Local::now().format("%Y%m%d").to_string();
    run_fixture_inner(
        "meds_current",
        setup_med(),
        "GET",
        "/api/v1/medications/current",
        None,
        Some(today),
    )
    .await;
}

#[tokio::test]
async fn 복약_주의_용량기간마약성분() {
    run_fixture(
        "meds_cautions",
        setup_med(),
        "GET",
        "/api/v1/medications/cautions",
        None,
    )
    .await;
}

#[tokio::test]
async fn 복약_주의_병용효능군() {
    run_fixture(
        "meds_caution_combos",
        setup_med(),
        "GET",
        "/api/v1/medications/cautions/combinations",
        None,
    )
    .await;
}

#[tokio::test]
async fn 복약_엑셀가져오기() {
    run_fixture(
        "meds_import",
        vec![],
        "POST",
        "/api/v1/medications/import",
        request_of("meds_import"),
    )
    .await;
}

#[tokio::test]
async fn 복약_피디에프가져오기() {
    run_fixture(
        "meds_import_pdf",
        vec![],
        "POST",
        "/api/v1/medications/import-pdf",
        request_of("meds_import_pdf"),
    )
    .await;
}

#[tokio::test]
async fn 복약_등록_검증오류() {
    run_fixture(
        "meds_add_422",
        vec![],
        "POST",
        "/api/v1/medications",
        request_of("meds_add_422"),
    )
    .await;
}

#[tokio::test]
async fn 복약_피디에프_낡은동의() {
    run_fixture(
        "meds_import_pdf_stale",
        vec![],
        "POST",
        "/api/v1/medications/import-pdf",
        request_of("meds_import_pdf_stale"),
    )
    .await;
}

#[tokio::test]
async fn 메모_올리기() {
    run_fixture(
        "memos_upsert",
        vec![],
        "PUT",
        "/api/v1/medications/date-memos/20261222",
        request_of("memos_upsert"),
    )
    .await;
}

#[tokio::test]
async fn 메모_목록() {
    run_fixture(
        "memos_list",
        setup_memo(),
        "GET",
        "/api/v1/medications/date-memos",
        None,
    )
    .await;
}

#[tokio::test]
async fn 진찰_등록() {
    run_fixture(
        "visits_add",
        vec![],
        "POST",
        "/api/v1/medications/visits",
        request_of("visits_add"),
    )
    .await;
}

#[tokio::test]
async fn 진찰_목록() {
    run_fixture(
        "visits_list",
        setup_visit(),
        "GET",
        "/api/v1/medications/visits",
        None,
    )
    .await;
}

#[tokio::test]
async fn 진찰_수정() {
    run_fixture(
        "visits_update",
        setup_visit(),
        "PUT",
        "/api/v1/medications/visits/1",
        request_of("visits_update"),
    )
    .await;
}

#[tokio::test]
async fn 진찰_삭제() {
    run_fixture(
        "visits_delete",
        setup_visit(),
        "DELETE",
        "/api/v1/medications/visits/1",
        None,
    )
    .await;
}

//! 실조회 배선 테스트 (mock 기반, 실서버·실키·네트워크 호출 금지).
//!
//! `MOCK_PHARMACY=false` + 키 없음 → Python과 같이 죽지 않고
//! 예시 폴백(`is_sample=true`)으로 떨어진다.
//! 응답·에러 형식(`parse_items`, `hhmm`, 변환 함수)도 Python과 같이 맞춘다.

mod common;

use std::collections::HashMap;

use ufill::{
    config::Settings, providers::pharmacy as provider, services::pharmacy_places, state::AppState,
};

/// 실조회 설정 + 키 없음. 키 검사에서 걸려 네트워크에 닿지 않는다.
fn live_state() -> AppState {
    let mut vars = common::mock_vars();
    vars.insert("MOCK_PHARMACY".to_string(), "false".to_string());
    AppState::new_mock(Settings::from_map(&vars, false).unwrap())
}

fn row(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[tokio::test]
async fn 실조회_키없음_약국예시로_대신한다() {
    let state = live_state();
    let found = pharmacy_places::find_nearby(&state, "pharmacy", 37.5, 127.0)
        .await
        .expect("예시 폴백이어야 한다");
    assert!(found.is_sample, "키 없으면 예시여야 한다");
    assert!(
        !found.open_only,
        "예시는 문 닫은 곳도 있으므로 open_only가 아니다"
    );
    assert!(!found.truncated, "예시 7곳은 찾는 수(300)보다 적다");
    assert_eq!(found.items.len(), 7);
    assert!(
        found.items.iter().all(|i| i.id.starts_with("MOCK")),
        "약국 예시 번호여야 한다"
    );
    let mut distances: Vec<i64> = found.items.iter().map(|i| i.distance_m).collect();
    let mut sorted = distances.clone();
    sorted.sort();
    assert_eq!(distances, sorted, "거리 순서여야 한다");
}

#[tokio::test]
async fn 실조회_키없음_병원이면_병원예시다() {
    let state = live_state();
    let found = pharmacy_places::find_nearby(&state, "hospital", 37.5, 127.0)
        .await
        .expect("예시 폴백이어야 한다");
    assert!(found.is_sample);
    assert_eq!(found.items.len(), 5);
    assert!(
        found.items.iter().all(|i| i.id.starts_with("MOCKH")),
        "병원 예시 번호여야 한다"
    );
    assert!(
        found.items.iter().any(|i| !i.kind_name.is_empty()),
        "병원 종류가 있어야 한다"
    );
}

#[tokio::test]
async fn 실조회_상세_키없음_예시에서_찾는다() {
    let state = live_state();
    let detail = pharmacy_places::get_detail(&state, "pharmacy", "MOCK0001")
        .await
        .expect("예시 상세여야 한다");
    assert!(detail.is_sample);
    assert_eq!(detail.id, "MOCK0001");
    assert!(!detail.hours.is_empty(), "요일별 시간이 있어야 한다");

    let hospital = pharmacy_places::get_detail(&state, "hospital", "MOCKH0001")
        .await
        .expect("병원 예시 상세여야 한다");
    assert!(hospital.is_sample);
    assert!(
        !hospital.departments.is_empty(),
        "병원 진료과목이 있어야 한다"
    );
}

#[tokio::test]
async fn 실조회_상세_없는곳은_404다() {
    let state = live_state();
    let err = pharmacy_places::get_detail(&state, "pharmacy", "A1234")
        .await
        .expect_err("없는 곳은 오류여야 한다");
    assert_eq!(err.code, "NOT_FOUND");
    assert_eq!(err.status, 404);
    assert_eq!(err.message, "약국·병원 정보를 찾을 수 없습니다.");
}

#[test]
fn 응답XML_활용신청없음은_키없음으로_다룬다() {
    for code in ["20", "30", "31"] {
        let xml = format!(
            "<response><header><returnReasonCode>{code}</returnReasonCode></header></response>"
        );
        let err = provider::parse_items(&xml, "약국").expect_err("키 없음이어야 한다");
        assert_eq!(err.code, "PHARMACY_KEY_NOT_READY", "코드 {code}");
        assert_eq!(err.status, 502, "코드 {code}");
    }
}

#[test]
fn 응답XML_횟수초과는_503이다() {
    let xml = "<response><header><returnReasonCode>22</returnReasonCode></header></response>";
    let err = provider::parse_items(xml, "약국").expect_err("횟수 초과여야 한다");
    assert_eq!(err.code, "PHARMACY_QUOTA");
    assert_eq!(err.status, 503);
}

#[test]
fn 응답XML_실패코드는_그대로_알린다() {
    let xml = "<response><header><resultCode>99</resultCode></header></response>";
    let err = provider::parse_items(xml, "병원").expect_err("실패여야 한다");
    assert_eq!(err.code, "PHARMACY_API_ERROR");
    assert_eq!(err.status, 502);
    assert!(err.message.contains("99"), "코드 99가 보여야 한다");
}

#[test]
fn 응답XML_알수없으면_별도문구다() {
    let err = provider::parse_items("oops", "약국").expect_err("알 수 없는 응답이어야 한다");
    assert_eq!(err.code, "PHARMACY_API_ERROR");
    assert_eq!(err.status, 502);
    assert!(
        err.message.contains("알 수 없는 응답"),
        "Python 문구와 같아야 한다"
    );
}

#[test]
fn 응답XML_정상빈결과는_그대로_빈목록이다() {
    let xml = "<response><header><resultCode>00</resultCode></header>\
        <body><items></items></body></response>";
    let items = provider::parse_items(xml, "약국").expect("정상이어야 한다");
    assert!(items.is_empty());
}

#[test]
fn 시각변환은_세자리도_네자리로_맞춘다() {
    assert_eq!(provider::hhmm("900"), "0900");
    assert_eq!(provider::hhmm("2500"), "2500");
    assert_eq!(provider::hhmm(""), "");
    assert_eq!(provider::hhmm("1260"), "");
}

#[test]
fn 위치정보_좌표없으면_버린다() {
    let missing = row(&[("hpid", "A1"), ("dutyName", "이름")]);
    assert!(provider::to_pharmacy(&missing).is_none());
    let good = row(&[
        ("hpid", "A1"),
        ("dutyName", "이름"),
        ("latitude", "37.5"),
        ("longitude", "127.0"),
        ("dutyDivName", "약국"),
        ("startTime", "900"),
    ]);
    let place = provider::to_pharmacy(&good).expect("살아야 한다");
    assert_eq!(place.open_time, "0900");
    assert!(place.kind_name.is_empty(), "약국은 종류가 비어야 한다");
}

#[test]
fn 목록정보_요일시간을_남긴다() {
    let area = row(&[
        ("hpid", "H1"),
        ("dutyName", "병원"),
        ("wgs84Lat", "37.5"),
        ("wgs84Lon", "127.0"),
        ("dutyTime1s", "0900"),
        ("dutyTime1c", "1800"),
    ]);
    let place = provider::to_area_place(&area).expect("살아야 한다");
    assert_eq!(place.hours.len(), 1);
    assert_eq!(place.hours[0].day, 1);
}

#[test]
fn 기본정보_진료과목을_가른다() {
    let detail = provider::to_detail(&row(&[
        ("hpid", "H1"),
        ("dutyName", "병원"),
        ("dgidIdName", "내과, 외과"),
        ("dutyTime2s", "0900"),
        ("dutyTime2c", "1800"),
    ]));
    assert_eq!(detail.departments, vec!["내과", "외과"]);
}

// 스텁 약국 API: 받은 요청을 기록하고 정해진 본문을 돌려준다 (loopback만, 외부망 없음).
fn stub_nmc(body: String) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let seen: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let seen_in = seen.clone();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("스텁 서버를 열어야 한다");
    let url = format!(
        "http://{}",
        listener.local_addr().expect("주소가 있어야 한다")
    );
    std::thread::spawn(move || {
        for stream in listener.incoming().take(4) {
            let mut stream = match stream {
                Ok(s) => s,
                Err(_) => continue,
            };
            let mut buf = vec![0u8; 4096];
            let Ok(n) = stream.read(&mut buf) else {
                continue;
            };
            seen_in
                .lock()
                .expect("잠금")
                .push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body,
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    (url, seen)
}

#[tokio::test]
async fn 실조회_좌표는_셋째자리로_줄여_보낸다() {
    // Python test_pharmacies.py::test_real_source_through_mcp_rounds_location_and_caches와 같은 계약.
    let body = "<response><header><resultCode>00</resultCode></header><body><items>\
        <item><distance>0.29</distance><dutyAddr>서울특별시 강남구</dutyAddr><dutyName>희망약국</dutyName>\
        <dutyTel1>02-000-0000</dutyTel1><endTime>1930</endTime><hpid>A0031802</hpid>\
        <latitude>37.4858</latitude><longitude>127.0836</longitude><startTime>0830</startTime></item>\
        </items></body></response>";
    let (url, seen) = stub_nmc(body.to_string());
    let finder = provider::McpPharmacyFinder::new(
        Some(provider::NmcPharmacySource::new(
            &url,
            "k",
            5.0,
            provider::PlaceKind::Pharmacy,
        )),
        provider::MockPharmacySource::new(2, provider::PlaceKind::Pharmacy),
        provider::PharmacyCache::new(300.0, 40),
        provider::PharmacyCache::new(21600.0, 40),
        provider::PlaceKind::Pharmacy,
    );
    let found = finder
        .nearby(37.485912, 127.083312, 10, &[])
        .await
        .expect("스텁 조회가 있어야 한다");
    assert!(!found.is_sample);
    assert_eq!(found.items.len(), 1);
    assert_eq!(found.items[0].id, "A0031802");
    let guard = seen.lock().expect("잠금");
    assert_eq!(guard.len(), 1, "한 번만 부른다");
    assert!(
        guard[0].contains("WGS84_LAT=37.486"),
        "정확한 위도를 밖에 보내면 안 된다: {}",
        guard[0].lines().next().unwrap_or("")
    );
    assert!(guard[0].contains("WGS84_LON=127.083"), "경도도 줄인다");
    drop(guard);
    // 줄인 좌표가 같으면 다시 부르지 않는다 (캐시).
    finder
        .nearby(37.4861, 127.0831, 10, &[])
        .await
        .expect("캐시 조회");
    assert_eq!(seen.lock().expect("잠금").len(), 1, "캐시가 먹어야 한다");
}

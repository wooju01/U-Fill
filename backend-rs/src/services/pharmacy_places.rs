//! F13 약국/병원 찾기. Python `services/pharmacies.py` + `providers/pharmacy/mock.py`의 대응이다.
//!
//! 찾는 위치 둘레에 '(예시)' 약국·병원을 놓는다 (실제가 아님).
//! 지역 목록(`areas`)이 있으면 Python은 지역 전체에서 찾지만, 예시는 지역을 모르므로
//! 위치 둘레 예시로 대신한다 (Python `McpPharmacyFinder._from_areas`의 "예시 데이터면 None" 자리).
//! 실조회(`MOCK_PHARMACY=false`)는 국립중앙의료원 API를 직접 부른다
//! (Python `NmcPharmacySource` + `McpPharmacyFinder` + `services/pharmacies.py` 자리).
//! 키가 없거나 활용신청이 안 됐으면 죽지 않고 예시로 대신한다 (`is_sample=true`, Python과 같음).

use chrono::{Datelike, FixedOffset, NaiveDateTime, TimeZone, Utc};

use crate::{
    errors::AppError,
    providers::pharmacy::{Pharmacy, PlaceKind, make_pharmacy_finder},
    rules::pharmacy_hours::{self, KST},
    schemas::{
        common::default_disclaimer,
        pharmacies::{PharmaciesResponse, PharmacyDayHours, PharmacyDetailResponse, PharmacyItem},
    },
    state::AppState,
};

// 한 번에 찾는 약국 수 (가까운 순서). 시내에서는 100곳이 1km 안에서 끝나서 넉넉히 둔다
pub const NEARBY_LIMIT: usize = 300;
// 병원은 훨씬 촘촘하다 (강남역 300곳이 306m에서 끝나고, 1km 안에 799곳)
pub const HOSPITAL_LIMIT: usize = 1000;

/// 예시 1곳: (이름, 위도 차이, 경도 차이, 평일, 토, 일). 시간은 (여는, 닫는) 시각, 모르면 없음.
struct Sample {
    name: &'static str,
    dlat: f64,
    dlng: f64,
    week: Option<(&'static str, &'static str)>,
    sat: Option<(&'static str, &'static str)>,
    sun: Option<(&'static str, &'static str)>,
}

// (이름, 위도 차이, 경도 차이, 평일, 토, 일) — 시간은 (여는, 닫는) 시각, 모르면 None
const SAMPLES: [Sample; 7] = [
    Sample {
        name: "(예시) 가까운약국",
        dlat: 0.0012,
        dlng: 0.0010,
        week: Some(("0900", "1900")),
        sat: Some(("0900", "1500")),
        sun: None,
    },
    Sample {
        name: "(예시) 햇살약국",
        dlat: -0.0018,
        dlng: 0.0021,
        week: Some(("0830", "2000")),
        sat: Some(("0900", "1700")),
        sun: None,
    },
    Sample {
        name: "(예시) 이십사시약국",
        dlat: 0.0031,
        dlng: -0.0024,
        week: Some(("0000", "2400")),
        sat: Some(("0000", "2400")),
        sun: Some(("0000", "2400")),
    },
    Sample {
        name: "(예시) 심야약국",
        dlat: -0.0040,
        dlng: -0.0035,
        week: Some(("1000", "2500")),
        sat: Some(("1000", "2500")),
        sun: Some(("1400", "2500")),
    },
    Sample {
        name: "(예시) 시장약국",
        dlat: 0.0065,
        dlng: 0.0058,
        week: Some(("0900", "1900")),
        sat: Some(("0900", "1300")),
        sun: None,
    },
    Sample {
        name: "(예시) 주말약국",
        dlat: -0.0090,
        dlng: 0.0075,
        week: Some(("1000", "2100")),
        sat: Some(("1000", "2100")),
        sun: Some(("1000", "1800")),
    },
    Sample {
        name: "(예시) 시간미정약국",
        dlat: 0.0130,
        dlng: -0.0110,
        week: None,
        sat: None,
        sun: None,
    },
];

const HOSPITALS: [Sample; 5] = [
    Sample {
        name: "(예시) 가까운의원",
        dlat: -0.0010,
        dlng: -0.0016,
        week: Some(("0900", "1800")),
        sat: Some(("0900", "1300")),
        sun: None,
    },
    Sample {
        name: "(예시) 튼튼정형외과의원",
        dlat: 0.0024,
        dlng: -0.0009,
        week: Some(("0930", "1900")),
        sat: Some(("0930", "1400")),
        sun: None,
    },
    Sample {
        name: "(예시) 하얀치과의원",
        dlat: -0.0031,
        dlng: 0.0028,
        week: Some(("1000", "1830")),
        sat: None,
        sun: None,
    },
    Sample {
        name: "(예시) 종합병원",
        dlat: 0.0052,
        dlng: 0.0071,
        week: Some(("0830", "1730")),
        sat: Some(("0830", "1230")),
        sun: None,
    },
    Sample {
        name: "(예시) 달밤소아과의원",
        dlat: -0.0085,
        dlng: -0.0062,
        week: Some(("0900", "1900")),
        sat: Some(("0900", "2100")),
        sun: Some(("1000", "1800")),
    },
];

// 위 병원의 (종류, 진료과목)
const HOSPITAL_INFO: [(&str, &[&str]); 5] = [
    ("의원", &["내과", "가정의학과"]),
    ("의원", &["정형외과", "재활의학과"]),
    ("치과의원", &["치과"]),
    ("종합병원", &["내과", "외과", "신경과", "안과"]),
    ("의원", &["소아청소년과"]),
];

fn samples(kind: &str) -> &'static [Sample] {
    if kind == "hospital" {
        &HOSPITALS
    } else {
        &SAMPLES
    }
}

fn id_prefix(kind: &str) -> &'static str {
    // 약국 예시와 번호가 겹치지 않게
    if kind == "hospital" { "MOCKH" } else { "MOCK" }
}

/// 오늘 (여는, 닫는) 시각. `weekday`는 오늘 요일 1=월 … 7=일이다. 요일별 시간이 있으면 오늘 요일로 고른다.
/// 공휴일 시간은 공휴일 목록이 없어 쓰지 않는다.
fn today_hours(sample: &Sample, weekday: u32) -> (String, String) {
    let slot = if weekday <= 5 {
        sample.week
    } else if weekday == 6 {
        sample.sat
    } else {
        sample.sun
    };
    slot.map(|(o, c)| (o.to_string(), c.to_string()))
        .unwrap_or_default()
}

/// 테스트 고정 시각. `Settings.mock_now`(`MOCK_NOW`, `YYYY-MM-DDTHH:MM`, KST 기준)를
/// 읽어 영업 판정의 `now`로 쓴다. 없으면 `None` (호출 쪽이 지금 시각을 쓴다).
/// 형식이 틀리면 내부 오류로 알린다 (테스트 전용 값이라 운영에는 닿지 않는다).
fn mock_now(state: &AppState) -> Option<Result<chrono::DateTime<FixedOffset>, AppError>> {
    let raw = state.settings.mock_now.as_ref()?;
    let parsed = NaiveDateTime::parse_from_str(raw.trim(), "%Y-%m-%dT%H:%M");
    Some(match parsed {
        Ok(naive) => match KST.from_local_datetime(&naive).single() {
            Some(zoned) => Ok(zoned),
            None => Err(AppError::internal()),
        },
        Err(_) => Err(AppError::internal()),
    })
}

/// 소수 여섯째 자리로. Python `round(lat + dlat, 6)` 자리다.
fn round6(v: f64) -> f64 {
    (v * 1_000_000.0).round() / 1_000_000.0
}

/// Python `services/pharmacies._today_hours` 자리.
/// 요일별 시간이 있으면 오늘 요일로 고른다 (공휴일 시간은 공휴일 목록이 없어 쓰지 않음).
fn live_today_hours(place: &Pharmacy, weekday: u32) -> (String, String) {
    if place.hours.is_empty() {
        return (place.open_time.clone(), place.close_time.clone());
    }
    match place.hours.iter().find(|h| h.day == weekday as i64) {
        Some(h) => (h.open_time.clone(), h.close_time.clone()),
        None => (String::new(), String::new()),
    }
}

/// Python `services/pharmacies._item` 자리. 거리는 실제 위치에서 다시 잰다.
fn live_item(
    place: &Pharmacy,
    lat: f64,
    lng: f64,
    now: &NaiveDateTime,
    weekday: u32,
) -> PharmacyItem {
    let (open_time, close_time) = live_today_hours(place, weekday);
    PharmacyItem {
        id: place.id.clone(),
        name: place.name.clone(),
        address: place.address.clone(),
        tel: place.tel.clone(),
        lat: place.lat,
        lng: place.lng,
        distance_m: pharmacy_hours::distance_m(lat, lng, place.lat, place.lng),
        status: pharmacy_hours::open_status(&open_time, &close_time, now).to_string(),
        open_time,
        close_time,
        kind_name: place.kind_name.clone(),
    }
}

/// 실조회. Python `services/pharmacies.find_nearby` + `McpPharmacyFinder.nearby` 자리.
/// 키 없음·활용신청 없음이면 finder가 예시로 대신한다 (`is_sample=true`, 죽지 않음).
/// 빈 결과는 그대로 빈 목록이다. 시간 초과·연결 실패는 `AppError`로 알린다 (예시로 대신하지 않음).
/// 지역 목록(`areas`)은 라우터가 넘기지 않아 위치 조회만 쓴다 (Python `areas=None`과 같음).
async fn find_live(
    state: &AppState,
    kind: &str,
    lat: f64,
    lng: f64,
) -> Result<PharmaciesResponse, AppError> {
    let limit = if kind == "hospital" {
        HOSPITAL_LIMIT
    } else {
        NEARBY_LIMIT
    };
    let kst: FixedOffset = *KST;
    let now = match mock_now(state) {
        Some(fixed) => fixed?,
        None => Utc::now().with_timezone(&kst),
    };
    let weekday = now.weekday().number_from_monday();
    let naive = now.naive_local();
    let place_kind = if kind == "hospital" {
        PlaceKind::Hospital
    } else {
        PlaceKind::Pharmacy
    };
    let finder = make_pharmacy_finder(&state.settings, place_kind);
    let found = finder.nearby(lat, lng, limit as i64, &[]).await?;
    let mut items: Vec<PharmacyItem> = found
        .items
        .iter()
        .map(|p| live_item(p, lat, lng, &naive, weekday))
        .collect();
    items.sort_by_key(|item| item.distance_m);
    let truncated = items.len() >= limit;
    Ok(PharmaciesResponse {
        disclaimer: default_disclaimer(),
        items,
        is_sample: found.is_sample,
        truncated,
        open_only: found.open_only,
    })
}

/// 가까운 곳을 거리 순서로. 거리는 실제 위치에서 다시 잰다(조회는 약 100m 단위로 줄인 좌표로 하므로).
pub async fn find_nearby(
    state: &AppState,
    kind: &str,
    lat: f64,
    lng: f64,
) -> Result<PharmaciesResponse, AppError> {
    if !state.settings.is_mock("pharmacy") {
        return find_live(state, kind, lat, lng).await;
    }
    let limit = if kind == "hospital" {
        HOSPITAL_LIMIT
    } else {
        NEARBY_LIMIT
    };
    let kst: FixedOffset = *KST;
    // 테스트 고정 시각(`MOCK_NOW`)이 있으면 그 시각으로 판정한다. 없으면 지금 시각 (운영).
    let now = match mock_now(&state) {
        Some(fixed) => fixed?,
        None => Utc::now().with_timezone(&kst),
    };
    let weekday = now.weekday().number_from_monday();
    let naive = now.naive_local();
    let prefix = id_prefix(kind);
    let mut items: Vec<PharmacyItem> = Vec::new();
    for (i, sample) in samples(kind).iter().enumerate().take(limit) {
        let (open_time, close_time) = today_hours(sample, weekday);
        let plat = round6(lat + sample.dlat);
        let plng = round6(lng + sample.dlng);
        items.push(PharmacyItem {
            id: format!("{prefix}{:04}", i + 1),
            name: sample.name.to_string(),
            address: "예시 주소".to_string(),
            tel: String::new(),
            lat: plat,
            lng: plng,
            distance_m: pharmacy_hours::distance_m(lat, lng, plat, plng),
            status: pharmacy_hours::open_status(&open_time, &close_time, &naive).to_string(),
            open_time,
            close_time,
            kind_name: if kind == "hospital" {
                HOSPITAL_INFO[i].0.to_string()
            } else {
                String::new()
            },
        });
    }
    items.sort_by_key(|item| item.distance_m);
    let truncated = items.len() >= limit;
    Ok(PharmaciesResponse {
        disclaimer: default_disclaimer(),
        items,
        is_sample: true,
        truncated,
        open_only: false,
    })
}

/// 실조회 상세. Python `services/pharmacies.get_detail` 자리.
/// 없는 곳이면 404다. 키 없음·활용신청 없음이면 예시에서 찾는다.
async fn get_live_detail(
    state: &AppState,
    kind: &str,
    place_id: &str,
) -> Result<PharmacyDetailResponse, AppError> {
    let place_kind = if kind == "hospital" {
        PlaceKind::Hospital
    } else {
        PlaceKind::Pharmacy
    };
    let finder = make_pharmacy_finder(&state.settings, place_kind);
    let found = finder.detail(place_id).await?;
    let Some(item) = found.item else {
        return Err(AppError::not_found_msg(
            "약국·병원 정보를 찾을 수 없습니다.",
        ));
    };
    Ok(PharmacyDetailResponse {
        disclaimer: default_disclaimer(),
        id: item.id.clone(),
        name: item.name.clone(),
        address: item.address.clone(),
        tel: item.tel.clone(),
        hours: item
            .hours
            .iter()
            .map(|h| PharmacyDayHours {
                day: h.day,
                open_time: h.open_time.clone(),
                close_time: h.close_time.clone(),
            })
            .collect(),
        departments: item.departments.clone(),
        is_sample: found.is_sample,
    })
}

/// 약국·병원 상세. 없는 곳이면 404다.
pub async fn get_detail(
    state: &AppState,
    kind: &str,
    place_id: &str,
) -> Result<PharmacyDetailResponse, AppError> {
    if !state.settings.is_mock("pharmacy") {
        return get_live_detail(state, kind, place_id).await;
    }
    let prefix = id_prefix(kind);
    let number: usize = place_id
        .strip_prefix(prefix)
        .and_then(|rest| rest.parse().ok())
        .unwrap_or(0);
    let all = samples(kind);
    if number < 1 || number > all.len() {
        return Err(AppError::not_found_msg(
            "약국·병원 정보를 찾을 수 없습니다.",
        ));
    }
    let sample = &all[number - 1];
    // 자료가 있는 요일만 (상세는 오늘에 맞추지 않는다)
    let mut hours = Vec::new();
    for day in 1..=7 {
        let slot = if day <= 5 {
            sample.week
        } else if day == 6 {
            sample.sat
        } else {
            sample.sun
        };
        if let Some((open, close)) = slot {
            hours.push(PharmacyDayHours {
                day: day as i64,
                open_time: open.to_string(),
                close_time: close.to_string(),
            });
        }
    }
    Ok(PharmacyDetailResponse {
        disclaimer: default_disclaimer(),
        id: place_id.to_string(),
        name: sample.name.to_string(),
        address: "예시 주소".to_string(),
        tel: String::new(),
        hours,
        departments: if kind == "hospital" {
            HOSPITAL_INFO[number - 1]
                .1
                .iter()
                .map(|d| d.to_string())
                .collect()
        } else {
            Vec::new()
        },
        is_sample: true,
    })
}

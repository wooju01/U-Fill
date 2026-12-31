//! 약국·병원 찾기. Python `providers/pharmacy/` + `mcp_servers/pharmacy.py`의 대응이다.
//!
//! 병원도 같은 기관(국립중앙의료원)이 거의 같은 모양으로 주므로 약국과 같은 구조를 쓴다.
//! Python은 MCP 서버를 stdio로 띄워 도구로 부르지만,
//! Rust에는 MCP 상자가 없어 같은 도구 이름·같은 예시 폴백으로 자료를 직접 부른다.
//! 시각은 `'HHMM'` 글자 그대로 둔다 (자정을 넘기면 `'2500'`처럼 24를 넘을 수 있음).
//!
//! 실호출 코드는 있으나 실키가 없어 실행하지 않았다 (mock-only).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use chrono::Datelike;
use regex::Regex;

use crate::{config::Settings, errors::AppError, rules::pharmacy_hours::distance_m};

/// 약국 또는 병원.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceKind {
    Pharmacy,
    Hospital,
}

impl PlaceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pharmacy => "pharmacy",
            Self::Hospital => "hospital",
        }
    }

    /// 화면에 보여 줄 이름. Python `PLACE_NAMES`과 같다.
    pub fn display(&self) -> &'static str {
        match self {
            Self::Pharmacy => "약국",
            Self::Hospital => "병원",
        }
    }
}

/// 시·군·구 목록 조회에 쓰는 지역 (시·도, 시·군 — 세종처럼 시·군이 없으면 빈 글자).
/// 예: `("경기도", "화성시")`.
pub type Area = (String, String);

#[derive(Debug, Clone)]
pub struct DayHours {
    /// 1=월 … 7=일, 8=공휴일.
    pub day: i64,
    pub open_time: String,
    pub close_time: String,
}

#[derive(Debug, Clone)]
pub struct Pharmacy {
    /// 기관ID (`hpid`).
    pub id: String,
    pub name: String,
    pub address: String,
    pub tel: String,
    pub lat: f64,
    pub lng: f64,
    /// 오늘 여는 시각 HHMM.
    pub open_time: String,
    /// 오늘 닫는 시각 HHMM.
    pub close_time: String,
    /// 병원 종류 (의원·종합병원·치과의원 등), 약국은 빈 글자.
    pub kind_name: String,
    /// 요일별 운영 시간 (지역 목록 조회에만 있음).
    pub hours: Vec<DayHours>,
}

#[derive(Debug, Clone)]
pub struct PharmacyDetail {
    pub id: String,
    pub name: String,
    pub address: String,
    pub tel: String,
    /// 자료가 있는 요일만.
    pub hours: Vec<DayHours>,
    /// 진료과목 (병원만).
    pub departments: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct NearbyResult {
    pub items: Vec<Pharmacy>,
    /// 예시 데이터인지 (화면이 꼭 알려야 함).
    pub is_sample: bool,
    /// 지금 문을 연 곳만 들어 있는지 (위치 조회 API는 조회하는 순간 연 곳만 준다).
    pub open_only: bool,
}

#[derive(Debug, Clone)]
pub struct DetailResult {
    /// 없는 약국이면 `None`.
    pub item: Option<PharmacyDetail>,
    pub is_sample: bool,
}

/// 인증키가 없거나 이 서비스에 활용신청이 안 됨 → 예시 데이터로 대신한다.
#[derive(Debug, Clone)]
pub struct PharmacyKeyNotReady(pub String);

impl std::fmt::Display for PharmacyKeyNotReady {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "약국 인증키가 준비되지 않았습니다: {}", self.0)
    }
}

impl std::error::Error for PharmacyKeyNotReady {}

/// 활용신청이 안 됐거나(20·30) 기간이 끝난(31) 키.
const KEY_CODES: &[&str] = &["20", "30", "31"];
const QUOTA_CODES: &[&str] = &["22", "23"];

/// 종류마다 (주변 조회, 지역 목록 조회, 한 곳 조회) 이름.
fn operations(kind: PlaceKind) -> (&'static str, &'static str, &'static str) {
    match kind {
        PlaceKind::Pharmacy => (
            "getParmacyLcinfoInqire",
            "getParmacyListInfoInqire",
            "getParmacyBassInfoInqire",
        ),
        PlaceKind::Hospital => (
            "getHsptlMdcncLcinfoInqire",
            "getHsptlMdcncListInfoInqire",
            "getHsptlBassInfoInqire",
        ),
    }
}

/// 지역 목록은 한 번에 많이 받는다.
pub const AREA_PAGE_ROWS: i64 = 5000;
const AREA_MAX_PAGES: i64 = 4;

fn api_error(message: String, code: &'static str, status: u16) -> AppError {
    AppError::new(code, message, status)
}

/// `<tag>값` 여는 부분만 찾는다. 닫는 태그는 뒤에서 직접 맞춘다 (역참조 미지원).
static TAG_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<([A-Za-z0-9_]+)>([^<]*)").expect("정규식 오류"));

/// 응답 XML → `item` 목록. 정상(00)이 아니면 오류.
/// XML 상자가 없어 납작한 `<item><tag>값</tag>…</item>`만 읽는다 (이 API 응답 모양 그대로).
pub fn parse_items(xml_text: &str, name: &str) -> Result<Vec<HashMap<String, String>>, AppError> {
    // Python `parse_items` 자리: 응답이 XML이 아니면 `ET.fromstring`이 깨진다.
    // 정상 응답에는 두 코드 중 적어도 하나가 늘 있으므로, 둘 다 없으면 알 수 없는 응답이다.
    let mut seen_any = false;
    let mut code = String::new();
    for tag in ["returnReasonCode", "resultCode"] {
        let pattern = format!("<{tag}>([^<]*)</{tag}>");
        let found = Regex::new(&pattern)
            .ok()
            .and_then(|re| re.captures(xml_text))
            .map(|c| c[1].trim().to_string());
        if let Some(value) = found {
            seen_any = true;
            // Python `(returnReasonCode or resultCode or "")`와 같이 처음 있는 값을 쓴다.
            if code.is_empty() && !value.is_empty() {
                code = value;
            }
        }
    }
    if !seen_any {
        return Err(api_error(
            format!("{name} 정보 서버가 알 수 없는 응답을 보냈어요."),
            "PHARMACY_API_ERROR",
            502,
        ));
    }
    if KEY_CODES.contains(&code.as_str()) {
        return Err(api_error(code.clone(), "PHARMACY_KEY_NOT_READY", 502));
    }
    if QUOTA_CODES.contains(&code.as_str()) {
        return Err(api_error(
            format!("{name} 정보를 조회할 수 있는 횟수를 넘었어요. 나중에 다시 시도해 주세요."),
            "PHARMACY_QUOTA",
            503,
        ));
    }
    if code != "00" {
        let shown = if code.is_empty() {
            "없음".to_string()
        } else {
            code
        };
        return Err(api_error(
            format!("{name} 정보 조회에 실패했어요. (코드 {shown})"),
            "PHARMACY_API_ERROR",
            502,
        ));
    }
    // `<item>`…`</item>` 구간을 잘라 그 안의 납작한 태그만 읽는다.
    let mut items = Vec::new();
    for part in xml_text.split("<item>").skip(1) {
        let Some(end) = part.find("</item>") else {
            continue;
        };
        let body = &part[..end];
        let mut row = HashMap::new();
        for cap in TAG_OPEN.captures_iter(body) {
            let Some(whole) = cap.get(0) else {
                continue;
            };
            let name = &cap[1];
            if body[whole.end()..].starts_with(&format!("</{name}>")) {
                row.insert(name.to_string(), cap[2].trim().to_string());
            }
        }
        items.push(row);
    }
    Ok(items)
}

/// `'900'` → `'0900'`. 시각이 아니면 빈 글자.
pub fn hhmm(value: &str) -> String {
    let value = value.trim();
    if !(3..=4).contains(&value.len()) || !value.chars().all(|c| c.is_ascii_digit()) {
        return String::new();
    }
    let value = format!("{value:0>4}");
    if value[2..].parse::<u32>().unwrap_or(60) < 60 {
        value
    } else {
        String::new()
    }
}

/// 위치정보 `item` → `Pharmacy`. 번호·이름·좌표가 없으면 버린다.
pub fn to_pharmacy(row: &HashMap<String, String>) -> Option<Pharmacy> {
    let lat: f64 = row.get("latitude")?.parse().ok()?;
    let lng: f64 = row.get("longitude")?.parse().ok()?;
    let id = row.get("hpid").filter(|s| !s.is_empty())?.clone();
    let name = row.get("dutyName").filter(|s| !s.is_empty())?.clone();
    let div = row.get("dutyDivName").map(String::as_str).unwrap_or("");
    Some(Pharmacy {
        id,
        name,
        address: row.get("dutyAddr").cloned().unwrap_or_default(),
        tel: row.get("dutyTel1").cloned().unwrap_or_default(),
        lat,
        lng,
        open_time: hhmm(row.get("startTime").map(String::as_str).unwrap_or("")),
        close_time: hhmm(row.get("endTime").map(String::as_str).unwrap_or("")),
        kind_name: if div == "약국" {
            String::new()
        } else {
            div.to_string()
        },
        hours: Vec::new(),
    })
}

/// 여는·닫는 시각이 둘 다 있는 요일만 남긴다.
fn week_hours(row: &HashMap<String, String>) -> Vec<DayHours> {
    let mut hours = Vec::new();
    for day in 1..=8 {
        let start = hhmm(
            row.get(format!("dutyTime{day}s").as_str())
                .map(String::as_str)
                .unwrap_or(""),
        );
        let end = hhmm(
            row.get(format!("dutyTime{day}c").as_str())
                .map(String::as_str)
                .unwrap_or(""),
        );
        if !start.is_empty() && !end.is_empty() {
            hours.push(DayHours {
                day,
                open_time: start,
                close_time: end,
            });
        }
    }
    hours
}

/// 목록정보 `item` → `Pharmacy` (요일별 운영 시간 포함).
pub fn to_area_place(row: &HashMap<String, String>) -> Option<Pharmacy> {
    let lat: f64 = row.get("wgs84Lat")?.parse().ok()?;
    let lng: f64 = row.get("wgs84Lon")?.parse().ok()?;
    let id = row.get("hpid").filter(|s| !s.is_empty())?.clone();
    let name = row.get("dutyName").filter(|s| !s.is_empty())?.clone();
    let div = row.get("dutyDivNam").map(String::as_str).unwrap_or("");
    Some(Pharmacy {
        id,
        name,
        address: row.get("dutyAddr").cloned().unwrap_or_default(),
        tel: row.get("dutyTel1").cloned().unwrap_or_default(),
        lat,
        lng,
        open_time: String::new(),
        close_time: String::new(),
        kind_name: if div == "약국" {
            String::new()
        } else {
            div.to_string()
        },
        hours: week_hours(row),
    })
}

/// 기본정보 `item` → `PharmacyDetail`.
pub fn to_detail(row: &HashMap<String, String>) -> PharmacyDetail {
    PharmacyDetail {
        id: row.get("hpid").cloned().unwrap_or_default(),
        name: row.get("dutyName").cloned().unwrap_or_default(),
        address: row.get("dutyAddr").cloned().unwrap_or_default(),
        tel: row.get("dutyTel1").cloned().unwrap_or_default(),
        hours: week_hours(row),
        departments: row
            .get("dgidIdName")
            .map(|s| {
                s.split(',')
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// 국립중앙의료원 전국 약국·병의원 API (XML).
pub struct NmcPharmacySource {
    nearby_op: &'static str,
    area_op: &'static str,
    detail_op: &'static str,
    name: &'static str,
    base_url: String,
    api_key: String,
    timeout: f64,
}

impl NmcPharmacySource {
    pub fn new(base_url: &str, api_key: &str, timeout: f64, kind: PlaceKind) -> Self {
        let (nearby_op, area_op, detail_op) = operations(kind);
        Self {
            nearby_op,
            area_op,
            detail_op,
            name: kind.display(),
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
            timeout,
            // kind는 operation·이름에 녹아 있다.
        }
    }

    async fn get(
        &self,
        operation: &str,
        params: &[(&str, String)],
    ) -> Result<Vec<HashMap<String, String>>, AppError> {
        if self.api_key.is_empty() {
            return Err(AppError::new("PHARMACY_KEY_NOT_READY", "키 없음", 502));
        }
        // Python `_get`은 기본값 뒤에 호출자 값을 덮어쓴다 (딕셔너리라 키가 하나).
        // 호출자가 pageNo를 주면 그것을 쓴다.
        let mut all = vec![("serviceKey", self.api_key.clone())];
        if !params.iter().any(|(k, _)| *k == "pageNo") {
            all.push(("pageNo", "1".to_string()));
        }
        all.extend(params.iter().cloned());
        // XML 응답이라 원문을 받아 직접 읽는다.
        let text = self.get_text(operation, &all).await?;
        parse_items(&text, self.name)
    }

    /// 원문 XML을 받는다. 키가 주소에 들어가므로 오류에 주소·키를 남기지 않는다.
    async fn get_text(
        &self,
        operation: &str,
        params: &[(&str, String)],
    ) -> Result<String, AppError> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs_f64(self.timeout.max(1.0)))
            .build()
            .map_err(|_| {
                api_error(
                    format!("{} 정보 서버에 연결하지 못했어요. (Request)", self.name),
                    "PHARMACY_API_ERROR",
                    502,
                )
            })?;
        let mut req = client.get(format!("{}/{operation}", self.base_url));
        for (k, v) in params {
            req = req.query(&[(k, v)]);
        }
        let res = req.send().await.map_err(|e: reqwest::Error| {
            if e.is_timeout() {
                api_error(
                    format!(
                        "{} 정보 서버가 늦어지고 있어요. 잠시 뒤 다시 시도해 주세요.",
                        self.name
                    ),
                    "PHARMACY_API_TIMEOUT",
                    504,
                )
            } else {
                api_error(
                    format!("{} 정보 서버에 연결하지 못했어요. (Connect)", self.name),
                    "PHARMACY_API_ERROR",
                    502,
                )
            }
        })?;
        let status = res.status().as_u16();
        if status == 401 || status == 403 {
            return Err(AppError::new(
                "PHARMACY_KEY_NOT_READY",
                status.to_string(),
                502,
            ));
        }
        if status == 429 {
            return Err(api_error(
                format!(
                    "{} 정보 조회가 너무 많아요. 나중에 다시 시도해 주세요.",
                    self.name
                ),
                "PHARMACY_QUOTA",
                503,
            ));
        }
        if status != 200 {
            return Err(api_error(
                format!("{} 정보 조회에 실패했어요. (HTTP {status})", self.name),
                "PHARMACY_API_ERROR",
                502,
            ));
        }
        res.text().await.map_err(|_| {
            api_error(
                format!("{} 정보 서버에 연결하지 못했어요. (Decode)", self.name),
                "PHARMACY_API_ERROR",
                502,
            )
        })
    }

    /// 좌표에서 가까운 약국. API는 조회하는 순간 문을 연 곳만 준다.
    pub async fn nearby(&self, lat: f64, lng: f64, limit: i64) -> Result<Vec<Pharmacy>, AppError> {
        let rows = self
            .get(
                self.nearby_op,
                &[
                    ("WGS84_LON", lng.to_string()),
                    ("WGS84_LAT", lat.to_string()),
                    ("numOfRows", limit.to_string()),
                ],
            )
            .await?;
        Ok(rows.iter().filter_map(to_pharmacy).collect())
    }

    /// 시·군·구 안의 모든 약국 (문 닫은 곳 포함, 요일별 운영 시간 포함).
    pub async fn in_area(&self, area: &Area) -> Result<Vec<Pharmacy>, AppError> {
        let mut params = vec![
            ("Q0", area.0.clone()),
            ("numOfRows", AREA_PAGE_ROWS.to_string()),
        ];
        if !area.1.is_empty() {
            params.push(("Q1", area.1.clone()));
        }
        let mut rows = Vec::new();
        for page in 1..=AREA_MAX_PAGES {
            let mut paged = params.clone();
            paged.push(("pageNo", page.to_string()));
            let got = self.get(self.area_op, &paged).await?;
            let done = (got.len() as i64) < AREA_PAGE_ROWS;
            rows.extend(got);
            if done {
                break;
            }
        }
        Ok(rows.iter().filter_map(to_area_place).collect())
    }

    /// 약국 한 곳의 요일별 운영 시간.
    pub async fn detail(&self, pharmacy_id: &str) -> Result<Option<PharmacyDetail>, AppError> {
        let rows = self
            .get(
                self.detail_op,
                &[
                    ("HPID", pharmacy_id.to_string()),
                    ("numOfRows", "1".to_string()),
                ],
            )
            .await?;
        Ok(rows.first().map(to_detail))
    }
}

/// 예시 약국·병원 데이터. 찾는 위치 둘레에 '(예시)' 약국·병원을 놓는다 (실제가 아님).
pub struct MockPharmacySource {
    /// 오늘 요일 1=월 … 7=일.
    pub weekday: i64,
    kind: PlaceKind,
}

pub const ID_PREFIX: &str = "MOCK";
/// 약국 예시와 번호가 겹치지 않게.
const HOSPITAL_PREFIX: &str = "MOCKH";

/// 예시 한 줄: (이름, 위도 차이, 경도 차이, 평일, 토, 일). 시간은 (여는, 닫는) 시각, 모르면 `None`.
type SampleRow = (
    &'static str,
    f64,
    f64,
    Option<(&'static str, &'static str)>,
    Option<(&'static str, &'static str)>,
    Option<(&'static str, &'static str)>,
);

const SAMPLES: &[SampleRow] = &[
    (
        "(예시) 가까운약국",
        0.0012,
        0.0010,
        Some(("0900", "1900")),
        Some(("0900", "1500")),
        None,
    ),
    (
        "(예시) 햇살약국",
        -0.0018,
        0.0021,
        Some(("0830", "2000")),
        Some(("0900", "1700")),
        None,
    ),
    (
        "(예시) 이십사시약국",
        0.0031,
        -0.0024,
        Some(("0000", "2400")),
        Some(("0000", "2400")),
        Some(("0000", "2400")),
    ),
    (
        "(예시) 심야약국",
        -0.0040,
        -0.0035,
        Some(("1000", "2500")),
        Some(("1000", "2500")),
        Some(("1400", "2500")),
    ),
    (
        "(예시) 시장약국",
        0.0065,
        0.0058,
        Some(("0900", "1900")),
        Some(("0900", "1300")),
        None,
    ),
    (
        "(예시) 주말약국",
        -0.0090,
        0.0075,
        Some(("1000", "2100")),
        Some(("1000", "2100")),
        Some(("1000", "1800")),
    ),
    ("(예시) 시간미정약국", 0.0130, -0.0110, None, None, None),
];

const HOSPITALS: &[SampleRow] = &[
    (
        "(예시) 가까운의원",
        -0.0010,
        -0.0016,
        Some(("0900", "1800")),
        Some(("0900", "1300")),
        None,
    ),
    (
        "(예시) 튼튼정형외과의원",
        0.0024,
        -0.0009,
        Some(("0930", "1900")),
        Some(("0930", "1400")),
        None,
    ),
    (
        "(예시) 하얀치과의원",
        -0.0031,
        0.0028,
        Some(("1000", "1830")),
        None,
        None,
    ),
    (
        "(예시) 종합병원",
        0.0052,
        0.0071,
        Some(("0830", "1730")),
        Some(("0830", "1230")),
        None,
    ),
    (
        "(예시) 달밤소아과의원",
        -0.0085,
        -0.0062,
        Some(("0900", "1900")),
        Some(("0900", "2100")),
        Some(("1000", "1800")),
    ),
];
/// 위 병원의 (종류, 진료과목).
const HOSPITAL_INFO: &[(&str, &[&str])] = &[
    ("의원", &["내과", "가정의학과"]),
    ("의원", &["정형외과", "재활의학과"]),
    ("치과의원", &["치과"]),
    ("종합병원", &["내과", "외과", "신경과", "안과"]),
    ("의원", &["소아청소년과"]),
];

fn hours_of(
    week: Option<(&str, &str)>,
    sat: Option<(&str, &str)>,
    sun: Option<(&str, &str)>,
) -> Vec<DayHours> {
    let mut out = Vec::new();
    for day in 1..=5 {
        if let Some((o, c)) = week {
            out.push(DayHours {
                day,
                open_time: o.to_string(),
                close_time: c.to_string(),
            });
        }
    }
    for (day, slot) in [(6, sat), (7, sun)] {
        if let Some((o, c)) = slot {
            out.push(DayHours {
                day,
                open_time: o.to_string(),
                close_time: c.to_string(),
            });
        }
    }
    out
}

impl MockPharmacySource {
    pub fn new(weekday: i64, kind: PlaceKind) -> Self {
        Self { weekday, kind }
    }

    fn prefix(&self) -> &'static str {
        match self.kind {
            PlaceKind::Pharmacy => ID_PREFIX,
            PlaceKind::Hospital => HOSPITAL_PREFIX,
        }
    }

    fn samples(&self) -> &[SampleRow] {
        match self.kind {
            PlaceKind::Pharmacy => SAMPLES,
            PlaceKind::Hospital => HOSPITALS,
        }
    }

    pub fn nearby(&self, lat: f64, lng: f64, limit: i64) -> Vec<Pharmacy> {
        let mut result = Vec::new();
        for (i, (name, dlat, dlng, week, sat, sun)) in self.samples().iter().enumerate() {
            let today = hours_of(*week, *sat, *sun)
                .into_iter()
                .find(|h| h.day == self.weekday);
            let kind_name = match self.kind {
                PlaceKind::Pharmacy => String::new(),
                PlaceKind::Hospital => HOSPITAL_INFO[i].0.to_string(),
            };
            result.push(Pharmacy {
                id: format!("{}{:04}", self.prefix(), i + 1),
                name: name.to_string(),
                address: "예시 주소".to_string(),
                tel: String::new(),
                lat: ((lat + dlat) * 1_000_000.0).round() / 1_000_000.0,
                lng: ((lng + dlng) * 1_000_000.0).round() / 1_000_000.0,
                open_time: today
                    .as_ref()
                    .map(|h| h.open_time.clone())
                    .unwrap_or_default(),
                close_time: today
                    .as_ref()
                    .map(|h| h.close_time.clone())
                    .unwrap_or_default(),
                kind_name,
                hours: Vec::new(),
            });
        }
        result.into_iter().take(limit.max(0) as usize).collect()
    }

    /// 예시는 지역을 모르므로 비워 둔다 (finder가 예시면 위치 둘레 예시로 대신한다).
    pub fn in_area(&self, _area: &Area) -> Vec<Pharmacy> {
        Vec::new()
    }

    pub fn detail(&self, pharmacy_id: &str) -> Option<PharmacyDetail> {
        let number: usize = pharmacy_id.strip_prefix(self.prefix())?.parse().ok()?;
        if number == 0 || number > self.samples().len() {
            return None;
        }
        let (name, _, _, week, sat, sun) = self.samples()[number - 1];
        let departments = match self.kind {
            PlaceKind::Pharmacy => Vec::new(),
            PlaceKind::Hospital => HOSPITAL_INFO[number - 1]
                .1
                .iter()
                .map(|s| s.to_string())
                .collect(),
        };
        Some(PharmacyDetail {
            id: pharmacy_id.to_string(),
            name: name.to_string(),
            address: "예시 주소".to_string(),
            tel: String::new(),
            hours: hours_of(week, sat, sun),
            departments,
        })
    }
}

/// 같은 조회를 잠깐 기억한다 (공공 API 하루 1,000건 제한·요청 시간 절약).
pub struct PharmacyCache<T: Clone> {
    ttl: Duration,
    max_items: usize,
    items: Mutex<Vec<(String, (Instant, T))>>,
}

impl<T: Clone> PharmacyCache<T> {
    pub fn new(ttl_secs: f64, max_items: usize) -> Self {
        Self {
            ttl: Duration::from_secs_f64(ttl_secs.max(1.0)),
            max_items: max_items.max(1),
            items: Mutex::new(Vec::new()),
        }
    }

    pub fn get(&self, key: &str) -> Option<T> {
        let items = self.items.lock().ok()?;
        let (_, (saved_at, value)) = items.iter().find(|(k, _)| k == key)?;
        if saved_at.elapsed() < self.ttl {
            Some(value.clone())
        } else {
            None
        }
    }

    pub fn put(&self, key: String, value: T) {
        let Ok(mut items) = self.items.lock() else {
            return;
        };
        // Python `dict`와 같이 삽입 순서를 지킨다 (`get`은 순서를 바꾸지 않는다).
        items.retain(|(k, _)| k != &key);
        while items.len() >= self.max_items {
            if items.is_empty() {
                break;
            }
            items.remove(0);
        }
        items.push((key, (Instant::now(), value)));
    }
}

/// 시·군·구 목록은 자주 바뀌지 않고 크므로 오래 기억한다.
pub const AREA_TTL_SECONDS: f64 = 6.0 * 3600.0;
pub const AREA_CACHE_MAX_ITEMS: usize = 40;
pub const DEFAULT_CACHE_TTL_SECONDS: f64 = 300.0;
pub const DEFAULT_CACHE_MAX_ITEMS: usize = 200;
/// 찾는 수 상한.
pub const MAX_LIMIT: i64 = 1000;

/// 오늘 요일 (KST, 1=월 … 7=일).
pub fn kst_weekday() -> i64 {
    (chrono::Utc::now() + chrono::Duration::hours(9))
        .weekday()
        .number_from_monday() as i64
}

/// 백엔드 서비스가 쓰는 약국(또는 병원) 찾기. 실패하면 `AppError`.
pub struct McpPharmacyFinder {
    kind: PlaceKind,
    live: Option<NmcPharmacySource>,
    sample: MockPharmacySource,
    cache: PharmacyCache<NearbyResult>,
    area_cache: PharmacyCache<Vec<Pharmacy>>,
}

impl McpPharmacyFinder {
    pub fn new(
        live: Option<NmcPharmacySource>,
        sample: MockPharmacySource,
        cache: PharmacyCache<NearbyResult>,
        area_cache: PharmacyCache<Vec<Pharmacy>>,
        kind: PlaceKind,
    ) -> Self {
        Self {
            kind,
            live,
            sample,
            cache,
            area_cache,
        }
    }

    /// 좌표에서 가까운 약국. `areas`(위치 둘레의 시·군·구)를 주면 그 지역 전체에서 고른다.
    pub async fn nearby(
        &self,
        lat: f64,
        lng: f64,
        limit: i64,
        areas: &[Area],
    ) -> Result<NearbyResult, AppError> {
        let limit = limit.clamp(1, MAX_LIMIT);
        if !areas.is_empty()
            && let Some(found) = self.areas_nearby(lat, lng, limit, areas).await?
        {
            return Ok(found);
        }
        // 좌표를 소수 셋째 자리(약 100m)로 줄여 보내고 기억한다: 가까운 위치끼리
        // 결과를 같이 쓰고, 정확한 위치를 밖에 보내지 않는다 (Python과 같음).
        let lat = (lat * 1000.0).round() / 1000.0;
        let lng = (lng * 1000.0).round() / 1000.0;
        let key = format!("nearby:{lat:.3}:{lng:.3}:{limit}");
        if let Some(saved) = self.cache.get(&key) {
            return Ok(saved);
        }
        let (items, is_sample) = self.call_nearby(lat, lng, limit).await?;
        // 위치 조회 API는 지금 문을 연 곳만 준다 (예시는 문 닫은 곳도 있음).
        let result = NearbyResult {
            items,
            is_sample,
            open_only: !is_sample,
        };
        // 예시 데이터는 기억하지 않는다 (활용신청이 끝나면 바로 실제 약국이 보이게).
        if !result.is_sample {
            self.cache.put(key, result.clone());
        }
        Ok(result)
    }

    async fn call_nearby(
        &self,
        lat: f64,
        lng: f64,
        limit: i64,
    ) -> Result<(Vec<Pharmacy>, bool), AppError> {
        if let Some(live) = self.live.as_ref() {
            match live.nearby(lat, lng, limit).await {
                Ok(items) => return Ok((items, false)),
                Err(e) if e.code == "PHARMACY_KEY_NOT_READY" => {}
                Err(e) => return Err(e),
            }
        }
        Ok((self.sample.nearby(lat, lng, limit), true))
    }

    /// 시·군·구 목록을 모아 가까운 순서로 `limit`개. 예시 데이터면 `None` (위치 둘레 예시로 대신).
    async fn areas_nearby(
        &self,
        lat: f64,
        lng: f64,
        limit: i64,
        areas: &[Area],
    ) -> Result<Option<NearbyResult>, AppError> {
        let mut lists: HashMap<String, Vec<Pharmacy>> = HashMap::new();
        let mut missing: Vec<&Area> = Vec::new();
        let mut ordered: Vec<String> = Vec::new();
        for area in areas {
            let key = format!("area:{}:{}", area.0, area.1);
            if !ordered.contains(&key) {
                ordered.push(key.clone());
            }
            match self.area_cache.get(&key) {
                Some(items) => {
                    lists.insert(key, items);
                }
                None => missing.push(area),
            }
        }
        for area in missing {
            let key = format!("area:{}:{}", area.0, area.1);
            let items = self.call_in_area(area).await?;
            let Some(items) = items else {
                // 예시 데이터면 위치 둘레 예시로 대신한다.
                return Ok(None);
            };
            self.area_cache.put(key.clone(), items.clone());
            lists.insert(key, items);
        }
        // 이웃 지역끼리 겹치는 곳은 하나만 (먼저 준 지역 것).
        let mut places: HashMap<String, Pharmacy> = HashMap::new();
        for key in &ordered {
            if let Some(items) = lists.get(key) {
                for p in items {
                    places.entry(p.id.clone()).or_insert_with(|| p.clone());
                }
            }
        }
        let mut nearest: Vec<Pharmacy> = places.into_values().collect();
        nearest.sort_by(|a, b| {
            distance_m(lat, lng, a.lat, a.lng).cmp(&distance_m(lat, lng, b.lat, b.lng))
        });
        nearest.truncate(limit.max(0) as usize);
        Ok(Some(NearbyResult {
            items: nearest,
            is_sample: false,
            open_only: false,
        }))
    }

    async fn call_in_area(&self, area: &Area) -> Result<Option<Vec<Pharmacy>>, AppError> {
        if let Some(live) = self.live.as_ref() {
            match live.in_area(area).await {
                Ok(items) => return Ok(Some(items)),
                Err(e) if e.code == "PHARMACY_KEY_NOT_READY" => {}
                Err(e) => return Err(e),
            }
        }
        let _ = self.sample.in_area(area);
        Ok(None)
    }

    /// 약국 한 곳의 요일별 운영 시간.
    pub async fn detail(&self, pharmacy_id: &str) -> Result<DetailResult, AppError> {
        let only_sample = pharmacy_id.starts_with(ID_PREFIX);
        if only_sample {
            return Ok(DetailResult {
                item: self.sample.detail(pharmacy_id),
                is_sample: true,
            });
        }
        if let Some(live) = self.live.as_ref() {
            match live.detail(pharmacy_id).await {
                Ok(item) => {
                    return Ok(DetailResult {
                        item,
                        is_sample: false,
                    });
                }
                Err(e) if e.code == "PHARMACY_KEY_NOT_READY" => {}
                Err(e) => return Err(e),
            }
        }
        Ok(DetailResult {
            item: self.sample.detail(pharmacy_id),
            is_sample: true,
        })
    }

    /// 시·군·구 안의 모든 약국(또는 병원). 실제 자료가 준비되지 않았으면 `None`이다.
    /// 호출하는 쪽이 예시(빈 목록)로 대신한다. MCP 서버(`mcp_servers/pharmacy.py`의 `in_area`) 자리.
    pub async fn area_places(&self, area: &Area) -> Result<Option<Vec<Pharmacy>>, AppError> {
        self.call_in_area(area).await
    }

    pub fn is_mock(&self) -> bool {
        self.live.is_none()
    }

    pub fn kind(&self) -> PlaceKind {
        self.kind
    }
}

/// 약국/병원 찾기: 약국·병원 MCP 서버와 같은 도구 이름·같은 예시 폴백.
/// 예시 데이터일 때도 같은 경로를 거친다. `MOCK_PHARMACY=true`면 둘 다 늘 예시.
pub fn make_pharmacy_finder(settings: &Settings, kind: PlaceKind) -> McpPharmacyFinder {
    let mock = settings.is_mock("pharmacy");
    let pharmacy_key = if settings.pharmacy_api_key.is_empty() {
        settings.data_go_kr_api_key.clone()
    } else {
        settings.pharmacy_api_key.clone()
    };
    let (base_url, api_key) = match kind {
        PlaceKind::Pharmacy => (settings.pharmacy_api_url.clone(), pharmacy_key.clone()),
        PlaceKind::Hospital => (
            settings.hospital_api_url.clone(),
            if settings.hospital_api_key.is_empty() {
                pharmacy_key
            } else {
                settings.hospital_api_key.clone()
            },
        ),
    };
    let live = if mock {
        None
    } else {
        Some(NmcPharmacySource::new(
            &base_url,
            &api_key,
            settings.pharmacy_timeout_seconds,
            kind,
        ))
    };
    McpPharmacyFinder::new(
        live,
        MockPharmacySource::new(kst_weekday(), kind),
        PharmacyCache::new(DEFAULT_CACHE_TTL_SECONDS, DEFAULT_CACHE_MAX_ITEMS),
        PharmacyCache::new(AREA_TTL_SECONDS, AREA_CACHE_MAX_ITEMS),
        kind,
    )
}

/// 약국용 finder. Python `make_pharmacy_finder(settings, cache)`와 같다.
pub fn make_pharmacy(settings: &Settings) -> McpPharmacyFinder {
    make_pharmacy_finder(settings, PlaceKind::Pharmacy)
}

/// 병원용 finder.
pub fn make_hospital(settings: &Settings) -> McpPharmacyFinder {
    make_pharmacy_finder(settings, PlaceKind::Hospital)
}

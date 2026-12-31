//! 약 봉투 공공 API 적재 조회(lookup) 연결 테스트 (mock 기반, 네트워크 금지).
//!
//! `EnvelopeLookup::for_request`가 mock·무키면 `None`이고 키·풀이 있으면
//! `Some`인지, 검색어 한도·near 좁히기가 Python 순서(30·100·500)와 같은지,
//! 서비스(`analyze_envelope`·`check_edited_name`)가 조회를 거쳐 약을 확인하는지 본다.
//! 실제 API·DB 연결을 쓰지 않는다 (풀은 연결하지 않는 지연 풀이다).

mod common;

use std::cell::RefCell;
use std::collections::HashMap;

use ufill::config::Settings;
use ufill::errors::AppError;
use ufill::providers::ocr::{OcrProgress, OcrReading};
use ufill::providers::public_data::FetchedDrug;
use ufill::repositories::ocr_jobs::InMemoryOcrJobsRepository;
use ufill::routers::ocr_envelope::{
    EnvelopeLookup, envelope_filter, envelope_limit, envelope_lookup_available,
};
use ufill::services::ocr::{
    BlankQuery, Catalog, Lookup, NearQuery, OcrSource, analyze_envelope, analyze_envelope_stream,
    check_edited_name, searching_name,
};
use ufill::state::AppState;

/// 흰 100x100 PNG (사진 준비를 통과하는 입력용).
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 100, 0, 0, 0, 100, 8, 2,
    0, 0, 0, 255, 128, 2, 3, 0, 0, 0, 230, 73, 68, 65, 84, 120, 156, 237, 210, 177, 17, 0, 32, 12,
    3, 49, 96, 255, 157, 195, 10, 249, 94, 170, 93, 253, 249, 206, 204, 97, 231, 45, 119, 136, 213,
    120, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 214, 217, 251, 207, 241, 3, 197, 177, 156, 151, 206, 0, 0, 0, 0, 73, 69, 78, 68, 174,
    66, 96, 130,
];

/// mock 설정에 값을 덧씌운 설정 (DB·API에 연결하지 않음).
fn settings_with(pairs: &[(&str, &str)]) -> Settings {
    let mut vars = common::mock_vars();
    vars.insert("MOCK_DRUG_DB".to_string(), "false".to_string());
    vars.insert("USE_MOCK_DB".to_string(), "false".to_string());
    vars.insert(
        "DATABASE_URL".to_string(),
        "postgresql://ojihun@localhost:5432/ufill_verify".to_string(),
    );
    for (key, value) in pairs {
        vars.insert(key.to_string(), value.to_string());
    }
    Settings::from_map(&vars, false).unwrap()
}

/// 연결하지 않는 지연 풀을 단 상태 (만드는 것만으로는 네트워크를 쓰지 않음).
fn state_with_pool(settings: Settings) -> AppState {
    let mut state = AppState::new_mock(settings);
    state.pool = Some(
        sqlx::PgPool::connect_lazy("postgresql://ojihun@localhost:5432/ufill_verify").unwrap(),
    );
    state
}

fn fetched(name: &str) -> FetchedDrug {
    FetchedDrug {
        item_code: format!("code-{name}"),
        product_name: name.to_string(),
        company_name: None,
        image_url: None,
        updated_at: None,
        sections: Vec::new(),
        ingredients: Vec::new(),
        efficacy_group: None,
        etc_otc: None,
        narcotic_kind: None,
        permit_status: None,
    }
}

/// 비슷한 이름 찾기 가짜 약 데이터.
#[derive(Default)]
struct FakeCatalog {
    products: RefCell<Vec<String>>,
}

impl Catalog for FakeCatalog {
    fn similar_names(&self, _kind: &str, name: &str, limit: i64) -> Vec<String> {
        self.products
            .borrow()
            .iter()
            .filter(|p| p.contains(name) || name.contains(p.as_str()))
            .take(limit.max(0) as usize)
            .cloned()
            .collect()
    }

    fn names_containing(&self, _kind: &str, part: &str, limit: i64) -> Vec<String> {
        self.products
            .borrow()
            .iter()
            .filter(|p| p.contains(part))
            .take(limit.max(0) as usize)
            .cloned()
            .collect()
    }

    fn names_starting(&self, _kind: &str, prefix: &str, limit: i64) -> Vec<String> {
        self.products
            .borrow()
            .iter()
            .filter(|p| p.starts_with(prefix))
            .take(limit.max(0) as usize)
            .cloned()
            .collect()
    }

    fn names_by_letters(&self, _kind: &str, _name: &str, _limit: i64) -> Vec<String> {
        Vec::new()
    }
}

/// 글자 읽기 흉내 (고정된 줄만 돌려줌).
struct FakeOcr {
    reading: OcrReading,
}

impl OcrSource for FakeOcr {
    fn read(
        &self,
        _image: &[u8],
        progress: Option<OcrProgress<'_>>,
    ) -> Result<OcrReading, AppError> {
        if let Some(notify) = progress {
            notify("read", None);
            notify("lines", Some(self.reading.lines.len()));
        }
        Ok(self.reading.clone())
    }

    fn read_larger(
        &self,
        _image: &[u8],
        _on_start: Option<&dyn Fn()>,
    ) -> Result<Option<OcrReading>, AppError> {
        Ok(None)
    }
}

/// 공공 API 조회 흉내. 검색어에 맞는 약을 약 데이터에 넣는다 (저장 적재 대신).
struct FakeLookup<'a> {
    asked: RefCell<Vec<Vec<String>>>,
    add_on: HashMap<String, Vec<String>>,
    catalog: &'a FakeCatalog,
}

impl Lookup for FakeLookup<'_> {
    fn lookup(&mut self, terms: Vec<String>, _near: Option<HashMap<String, NearQuery>>) {
        let mut products = self.catalog.products.borrow_mut();
        for term in &terms {
            if let Some(names) = self.add_on.get(term) {
                for name in names {
                    if !products.contains(name) {
                        products.push(name.clone());
                    }
                }
            }
        }
        self.asked.borrow_mut().push(terms);
    }

    fn report(&self) -> Option<&ufill::providers::drug_label::PermitReport> {
        None
    }
}

#[tokio::test]
async fn mock_db_returns_no_lookup() {
    let state = common::mock_state();
    let handle = tokio::runtime::Handle::current();
    assert!(EnvelopeLookup::for_request(&state, handle).is_none());
}

#[tokio::test]
async fn without_api_keys_returns_no_lookup() {
    let settings = settings_with(&[]);
    assert!(!envelope_lookup_available(&settings));
    let state = state_with_pool(settings);
    let handle = tokio::runtime::Handle::current();
    assert!(EnvelopeLookup::for_request(&state, handle).is_none());
}

#[tokio::test]
async fn with_api_keys_builds_lookup_without_network() {
    // 키만 있으면 만든다 (만드는 동안 API·DB에 연결하지 않음).
    let settings = settings_with(&[("DATA_GO_KR_API_KEY", "test-key")]);
    assert!(envelope_lookup_available(&settings));
    let state = state_with_pool(settings);
    let handle = tokio::runtime::Handle::current();
    let lookup = EnvelopeLookup::for_request(&state, handle).expect("키가 있으면 조회 함수");
    let report = lookup.report().expect("report");
    assert!(report.answered.is_empty());
    assert!(!report.timed_out);
}

#[test]
fn availability_needs_one_human_source() {
    assert!(!envelope_lookup_available(&settings_with(&[])));
    assert!(envelope_lookup_available(&settings_with(&[(
        "DATA_GO_KR_API_KEY",
        "k"
    )]),));
    assert!(envelope_lookup_available(&settings_with(&[
        ("DUR_API_URL", "http://x"),
        ("DUR_API_KEY", "k")
    ]),));
}

#[test]
fn fetch_limits_follow_python() {
    let plain: HashMap<String, NearQuery> = HashMap::new();
    assert_eq!(envelope_limit("타이레놀정", &plain), 30);
    let front: HashMap<String, NearQuery> = HashMap::from([(
        "동광".to_string(),
        NearQuery::Names(vec!["동광록시스로마이신정".to_string()]),
    )]);
    assert_eq!(envelope_limit("동광", &front), 100);
    // 조건 없는 검색어는 그대로 30이다.
    assert_eq!(envelope_limit("타이레놀정", &front), 30);
    let blank: HashMap<String, NearQuery> = HashMap::from([(
        "푸".to_string(),
        NearQuery::Blanks(vec![BlankQuery {
            front: "푸".to_string(),
            back: "정".to_string(),
        }]),
    )]);
    assert_eq!(envelope_limit("푸", &blank), 500);
}

#[test]
fn near_filter_keeps_matching_products_only() {
    let front: HashMap<String, NearQuery> = HashMap::from([(
        "동광".to_string(),
        NearQuery::Names(vec!["동광록시스로마이신정".to_string()]),
    )]);
    let found = envelope_filter(
        "동광",
        &front,
        vec![fetched("동광록시트로마이신정"), fetched("게보린정")],
    );
    assert_eq!(
        found
            .iter()
            .map(|d| d.product_name.clone())
            .collect::<Vec<_>>(),
        vec!["동광록시트로마이신정".to_string()]
    );
    let blank: HashMap<String, NearQuery> = HashMap::from([(
        "푸".to_string(),
        NearQuery::Blanks(vec![BlankQuery {
            front: "푸".to_string(),
            back: "정".to_string(),
        }]),
    )]);
    let found = envelope_filter(
        "푸",
        &blank,
        vec![fetched("푸링정"), fetched("푸푸링정"), fetched("게보린정")],
    );
    assert_eq!(
        found
            .iter()
            .map(|d| d.product_name.clone())
            .collect::<Vec<_>>(),
        vec!["푸링정".to_string()]
    );
    // 조건 없는 검색어는 그대로 둔다.
    let plain: HashMap<String, NearQuery> = HashMap::new();
    let found = envelope_filter("게보린정", &plain, vec![fetched("게보린정")]);
    assert_eq!(found.len(), 1);
}

#[test]
fn analyze_envelope_calls_lookup_and_verifies() {
    let catalog = FakeCatalog::default();
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr {
        reading: OcrReading {
            lines: vec![
                "투약량 | 횟수 | 일수".to_string(),
                "타이레놀정 | 1.00 | 3 | 1".to_string(),
            ],
            tokens: Vec::new(),
        },
    };
    // 조회가 없으면 확인되지 않는다 (기존 동작 유지).
    let before = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        PNG,
        None::<&mut FakeLookup<'_>>,
        None,
        None,
        None,
    )
    .expect("조회 없는 분석은 성공");
    assert!(!before.drugs[0].verified);
    // 조회가 약을 넣으면 같은 사진이 확인된다.
    let mut lookup = FakeLookup {
        asked: RefCell::new(Vec::new()),
        add_on: HashMap::from([("타이레".to_string(), vec!["타이레놀정".to_string()])]),
        catalog: &catalog,
    };
    let after = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("조회 있는 분석은 성공");
    assert!(!lookup.asked.borrow().is_empty());
    assert!(after.drugs[0].verified);
}

#[test]
fn stream_search_announces_looked_up_names() {
    // A8: 식약처에서 찾는 약 이름을 search 줄로 알린다 (이름들 + 읽은 약 수).
    let catalog = FakeCatalog::default();
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr {
        reading: OcrReading {
            lines: vec![
                "투약량 | 횟수 | 일수".to_string(),
                "타이레놀정 | 1.00 | 3 | 1".to_string(),
            ],
            tokens: Vec::new(),
        },
    };
    let mut lookup = FakeLookup {
        asked: RefCell::new(Vec::new()),
        add_on: HashMap::from([("타이레".to_string(), vec!["타이레놀정".to_string()])]),
        catalog: &catalog,
    };
    let mut searches = Vec::new();
    analyze_envelope_stream(
        &ocr,
        &jobs,
        &catalog,
        PNG,
        Some(&mut lookup),
        None,
        &mut |event| {
            if event.event_type == "search" {
                searches.push((event.names.clone().unwrap(), event.count.unwrap()));
            }
        },
    )
    .expect("테스트용 분석은 성공");
    assert!(!lookup.asked.borrow().is_empty());
    assert_eq!(searches, vec![(vec!["타이레놀정".to_string()], 1)]);
}

#[test]
fn searching_name_masks_unclear_chars() {
    // 점수 없는 이름은 읽은 그대로 (괄호 안 글자는 뺌).
    let reading = OcrReading {
        lines: vec![],
        tokens: Vec::new(),
    };
    assert_eq!(searching_name(&reading, "타이레놀정(수출용)"), "타이레놀정");
}

#[test]
fn check_edited_name_calls_lookup() {
    let catalog = FakeCatalog::default();
    let mut lookup = FakeLookup {
        asked: RefCell::new(Vec::new()),
        // 첫 조회 뒤 제안이 비어 있어야 앞·뒤 한 글자를 뺀 검색어로 한 번 더 묻고
        // 그때 약을 넣어 확인된다 (포트 기존 흐름 그대로).
        add_on: HashMap::from([("이레놀정".to_string(), vec!["타이레놀정".to_string()])]),
        catalog: &catalog,
    };
    let response = check_edited_name(&catalog, "타이레놀정", Some(&mut lookup));
    assert!(!lookup.asked.borrow().is_empty());
    assert!(response.verified);
}

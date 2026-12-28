//! 5-2 MCP 도구 포팅 테스트.
//!
//! 예시(mock) 자료 기준으로 도구 입출력을 대조한다 (Python 서버·Rust 서버가
//! 같은 입력에 같은 출력을 내는지: 같은 공용 호출부를 쓰므로 일치한다).
//! 실제 파이썬 서버를 띄우는 검사는 `live_python_encyclopedia` 하나만
//! `#[ignore]`로 두고 `LIVE_MCP=1`일 때만 돈다.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{Value, json};
use ufill::config::Settings;
use ufill::mcp::{
    McpClient, SpawnSpec, TOOL_HOSPITAL_AREA, TOOL_HOSPITAL_DETAIL, TOOL_HOSPITAL_NEARBY,
    TOOL_PHARMACY_AREA, TOOL_PHARMACY_DETAIL, TOOL_PHARMACY_NEARBY, TOOL_SEARCH, TOOL_SUGGEST,
    encyclopedia_call, pharmacy_call,
};
use ufill::providers::pharmacy::{
    AREA_CACHE_MAX_ITEMS, AREA_TTL_SECONDS, DEFAULT_CACHE_MAX_ITEMS, DEFAULT_CACHE_TTL_SECONDS,
    McpPharmacyFinder, MockPharmacySource, PharmacyCache, PlaceKind,
};
use ufill::providers::web_search::make_web_search;

// 예시 자료만 쓰는 설정. 필수 키는 자리값으로 채운다.
fn mock_settings() -> Settings {
    let vars: HashMap<String, String> = [
        ("DATABASE_URL", "postgres://localhost:5432/ufill_test"),
        ("LLM_BASE_URL", "http://localhost:1"),
        ("JWT_SECRET_KEY", "test-secret-for-mcp-tools"),
        ("EMBEDDING_DIM", "1024"),
        ("REQUEST_TIMEOUT_SECONDS", "5"),
        ("MOCK_WEB", "true"),
        ("MOCK_PHARMACY", "true"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value.to_string()))
    .collect();
    Settings::from_map(&vars, false).expect("테스트 설정이 있어야 한다")
}

// 요일을 월요일(1일)로 고정한 예시 찾기.
fn mock_finder(kind: PlaceKind) -> McpPharmacyFinder {
    McpPharmacyFinder::new(
        None,
        MockPharmacySource::new(1, kind),
        PharmacyCache::new(DEFAULT_CACHE_TTL_SECONDS, DEFAULT_CACHE_MAX_ITEMS),
        PharmacyCache::new(AREA_TTL_SECONDS, AREA_CACHE_MAX_ITEMS),
        kind,
    )
}

// 도구 이름이 Python (`TOOL_NAMES`·`TOOL_NAME`)과 같은지.
#[test]
fn tool_names_match_python() {
    assert_eq!(TOOL_SEARCH, "search_encyclopedia");
    assert_eq!(TOOL_SUGGEST, "suggest_drug_names");
    assert_eq!(
        [
            TOOL_PHARMACY_NEARBY,
            TOOL_PHARMACY_AREA,
            TOOL_PHARMACY_DETAIL,
            TOOL_HOSPITAL_NEARBY,
            TOOL_HOSPITAL_AREA,
            TOOL_HOSPITAL_DETAIL,
        ],
        [
            "search_nearby_pharmacies",
            "list_pharmacies_in_area",
            "get_pharmacy_detail",
            "search_nearby_hospitals",
            "list_hospitals_in_area",
            "get_hospital_detail",
        ]
    );
}


fn test_handle() -> (tokio::runtime::Runtime, tokio::runtime::Handle) {
    // mock 설정이라 실제 전송은 안 일어나고, 시그니처에 핸들만 채운다.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("테스트 런타임");
    let handle = runtime.handle().clone();
    (runtime, handle)
}

// 예시 백과사전 검색: 같은 입력 → 같은 출력.
#[test]
fn encyclopedia_search_mock() {
    let (_runtime, handle) = test_handle();
    let search = make_web_search(&mock_settings(), &handle);
    let actual = encyclopedia_call(
        &search,
        TOOL_SEARCH,
        &json!({"query": "타이레놀", "max_results": 1}),
    )
    .expect("예시 검색이 있어야 한다");
    assert_eq!(
        actual,
        json!({"result": [{
            "title": "(예시) '타이레놀' 백과사전 검색 결과",
            "url": "https://example.com/mock-web-result",
            "snippet": "웹 검색 결과 자리입니다. 실제 검색은 MOCK_WEB=false로 켭니다.",
        }]})
    );
}

// 예시 이름 제안: 같은 입력 → 같은 출력.
#[test]
fn encyclopedia_suggest_mock() {
    let (_runtime, handle) = test_handle();
    let search = make_web_search(&mock_settings(), &handle);
    let actual = encyclopedia_call(
        &search,
        TOOL_SUGGEST,
        &json!({"query": "판콜애이 감기", "limit": 3}),
    )
    .expect("예시 제안이 있어야 한다");
    assert_eq!(
        actual,
        json!({"result": [{"original": "판콜애이", "name": "판콜에이내복액"}]})
    );
}

// 모르는 도구는 오류.
#[test]
fn encyclopedia_unknown_tool() {
    let (_runtime, handle) = test_handle();
    let search = make_web_search(&mock_settings(), &handle);
    let error = encyclopedia_call(&search, "no_such_tool", &json!({}))
        .expect_err("모르는 도구는 오류여야 한다");
    assert!(error.contains("no_such_tool"), "도구 이름이 보여야 한다");
}

// 예시 주변 약국: 같은 입력 → 같은 출력 (월요일 기준 운영 시간).
#[tokio::test]
async fn pharmacy_nearby_mock() {
    let pharmacy = mock_finder(PlaceKind::Pharmacy);
    let hospital = mock_finder(PlaceKind::Hospital);
    let actual = pharmacy_call(
        &pharmacy,
        &hospital,
        TOOL_PHARMACY_NEARBY,
        &json!({"lat": 37.5, "lng": 127.0, "limit": 2}),
    )
    .await
    .expect("예시 주변 약국이 있어야 한다");
    assert_eq!(
        actual,
        json!({
            "is_sample": true,
            "error": null,
            "items": [
                {
                    "id": "MOCK0001", "name": "(예시) 가까운약국",
                    "address": "예시 주소", "tel": "",
                    "lat": 37.5012, "lng": 127.001,
                    "open_time": "0900", "close_time": "1900",
                    "kind_name": "", "hours": [],
                },
                {
                    "id": "MOCK0002", "name": "(예시) 햇살약국",
                    "address": "예시 주소", "tel": "",
                    "lat": 37.4982, "lng": 127.0021,
                    "open_time": "0830", "close_time": "2000",
                    "kind_name": "", "hours": [],
                },
            ],
        })
    );
}

// 예시 지역 목록: 예시는 지역을 모르므로 빈 목록 + 예시 표시.
#[tokio::test]
async fn pharmacy_area_mock_is_empty_sample() {
    let pharmacy = mock_finder(PlaceKind::Pharmacy);
    let hospital = mock_finder(PlaceKind::Hospital);
    let actual = pharmacy_call(
        &pharmacy,
        &hospital,
        TOOL_PHARMACY_AREA,
        &json!({"sido": "경기도", "sigungu": "화성시"}),
    )
    .await
    .expect("예시 지역 목록이 있어야 한다");
    assert_eq!(
        actual,
        json!({"is_sample": true, "items": [], "error": null})
    );
}

// 예시 약국 자세히: 같은 입력 → 같은 출력 (월~토 운영 시간).
#[tokio::test]
async fn pharmacy_detail_mock() {
    let pharmacy = mock_finder(PlaceKind::Pharmacy);
    let hospital = mock_finder(PlaceKind::Hospital);
    let actual = pharmacy_call(
        &pharmacy,
        &hospital,
        TOOL_PHARMACY_DETAIL,
        &json!({"place_id": "MOCK0001"}),
    )
    .await
    .expect("예시 약국 자세히가 있어야 한다");
    assert_eq!(
        actual,
        json!({
            "is_sample": true,
            "error": null,
            "item": {
                "id": "MOCK0001", "name": "(예시) 가까운약국",
                "address": "예시 주소", "tel": "",
                "hours": [
                    {"day": 1, "open_time": "0900", "close_time": "1900"},
                    {"day": 2, "open_time": "0900", "close_time": "1900"},
                    {"day": 3, "open_time": "0900", "close_time": "1900"},
                    {"day": 4, "open_time": "0900", "close_time": "1900"},
                    {"day": 5, "open_time": "0900", "close_time": "1900"},
                    {"day": 6, "open_time": "0900", "close_time": "1500"},
                ],
                "departments": [],
            },
        })
    );
}

// 예시 병원 자세히: 진료과목이 함께 나온다.
#[tokio::test]
async fn hospital_detail_mock() {
    let pharmacy = mock_finder(PlaceKind::Pharmacy);
    let hospital = mock_finder(PlaceKind::Hospital);
    let actual = pharmacy_call(
        &pharmacy,
        &hospital,
        TOOL_HOSPITAL_DETAIL,
        &json!({"place_id": "MOCKH0001"}),
    )
    .await
    .expect("예시 병원 자세히가 있어야 한다");
    let item = actual.get("item").expect("item이 있어야 한다");
    assert_eq!(actual.get("is_sample"), Some(&Value::Bool(true)));
    assert_eq!(item.get("name"), Some(&json!("(예시) 가까운의원")));
    assert_eq!(
        item.get("departments"),
        Some(&json!(["내과", "가정의학과"]))
    );
}

// 없는 번호의 자세히는 빈 결과 + 예시 표시 (Python과 같다).
#[tokio::test]
async fn pharmacy_detail_unknown_id() {
    let pharmacy = mock_finder(PlaceKind::Pharmacy);
    let hospital = mock_finder(PlaceKind::Hospital);
    let actual = pharmacy_call(
        &pharmacy,
        &hospital,
        TOOL_PHARMACY_DETAIL,
        &json!({"place_id": "NOPE"}),
    )
    .await
    .expect("없는 번호도 응답 모양이 있어야 한다");
    assert_eq!(
        actual,
        json!({"is_sample": true, "item": null, "error": null})
    );
}

// 실제 파이썬 MCP 서버를 띄워 도구 1회 호출이 도는지 본다. 평소에는 돌지 않는다.
#[tokio::test]
#[ignore]
async fn live_python_encyclopedia() {
    if std::env::var("LIVE_MCP").as_deref() != Ok("1") {
        return;
    }
    let backend = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../backend");
    let venv_python = backend.join(".venv/bin/python");
    let (program, is_venv) = if venv_python.is_file() {
        (venv_python.to_string_lossy().to_string(), true)
    } else {
        ("python3".to_string(), false)
    };
    if !is_venv {
        println!("가상환경 파이썬이 없어 라이브 검사를 건너뜁니다");
        return;
    }
    let mut client = McpClient::spawn(&SpawnSpec {
        program,
        args: vec!["-m".to_string(), "app.mcp_servers.encyclopedia".to_string()],
        cwd: backend,
        timeout_secs: 120.0,
    })
    .await
    .expect("파이썬 MCP 서버가 실행되어야 한다");
    assert!(client.pid().is_some(), "서버 프로세스가 있어야 한다");
    client.initialize().await.expect("초기화가 되어야 한다");
    let tools = client.list_tools().await.expect("도구 목록이 있어야 한다");
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
    assert!(names.contains(&TOOL_SEARCH), "검색 도구가 있어야 한다");
    assert!(names.contains(&TOOL_SUGGEST), "제안 도구가 있어야 한다");
    let out = client
        .call_tool(TOOL_SUGGEST, json!({"query": "판콜애이", "limit": 3}))
        .await
        .expect("도구 호출이 되어야 한다");
    assert!(out.get("result").is_some(), "구조화 결과가 있어야 한다");
}

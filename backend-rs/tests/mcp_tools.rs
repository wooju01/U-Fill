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

// 스텁 SearXNG 서버: 받은 질의를 기록하고 정해진 상태·본문을 돌려준다.
fn stub_searxng(
    status: &'static str,
    body: String,
) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let seen: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let seen_in = seen.clone();
    let body_in = std::sync::Arc::new(body);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("스텁 서버를 열어야 한다");
    let url = format!(
        "http://{}",
        listener.local_addr().expect("주소가 있어야 한다")
    );
    std::thread::spawn(move || {
        for stream in listener.incoming().take(8) {
            let mut stream = match stream {
                Ok(s) => s,
                Err(_) => continue,
            };
            let mut buf = vec![0u8; 4096];
            let Ok(n) = stream.read(&mut buf) else {
                continue;
            };
            let head = String::from_utf8_lossy(&buf[..n]).into_owned();
            seen_in.lock().expect("잠금").push(head);
            let body = body_in.clone();
            let response = format!(
                "{status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len(),
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.write_all(body.as_bytes());
        }
    });
    (url, seen)
}

// SearXNG 설정 자리값 (스텁 주소만 꽂음).
fn searxng_vars(url: &str) -> HashMap<String, String> {
    [
        ("DATABASE_URL", "postgres://localhost:5432/ufill_test"),
        ("LLM_BASE_URL", "http://localhost:1"),
        ("JWT_SECRET_KEY", "test-secret-for-mcp-tools"),
        ("EMBEDDING_DIM", "1024"),
        ("REQUEST_TIMEOUT_SECONDS", "5"),
        ("MOCK_WEB", "false"),
        ("WEB_SEARCH_PROVIDER", "searxng"),
        ("SEARXNG_URL", url),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value.to_string()))
    .collect()
}

// SearXNG provider로 MCP 왕복: 실제 HTTP 전송(with_live)까지 스텁 서버로 탄다.
#[test]
fn encyclopedia_search_searxng_stub_server() {
    let body = r#"{"results": [
        {"title": "<b>타이레놀</b>정", "url": "https://terms.naver.com/entry.naver?docId=1",
         "content": "아세트아미노펜 성분의 해열 진통제"},
        {"title": "타이레놀 후기", "url": "https://blog.naver.com/x/1", "content": "해열 진통제 먹어 봄"},
        {"title": "타이레놀", "url": "https://namu.wiki/w/타이레놀", "content": "해열 진통제 문서"}
    ]}"#;
    let (url, seen) = stub_searxng("HTTP/1.1 200 OK", body.to_string());
    let vars = searxng_vars(&url);
    let settings = Settings::from_map(&vars, false).expect("테스트 설정이 있어야 한다");
    // 실제 전송(with_live)은 다른 OS 스레드에서 block_on하므로 멀티스레드 핸들이 필요하다
    // (current_thread 핸들은 다른 스레드에서 block_on하면 걸린다). 운영도 멀티스레드다.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("테스트 런타임");
    let search = make_web_search(&settings, runtime.handle());
    let actual = encyclopedia_call(
        &search,
        TOOL_SEARCH,
        &json!({"query": "타이레놀은뭐야", "max_results": 3}),
    )
    .expect("스텁 검색이 있어야 한다");
    assert_eq!(
        actual,
        json!({"result": [{
            "title": "타이레놀정",
            "url": "https://terms.naver.com/entry.naver?docId=1",
            "snippet": "아세트아미노펜 성분의 해열 진통제",
        }]})
    );
    let seen = seen.lock().expect("잠금");
    assert_eq!(seen.len(), 1, "한 번만 부른다");
    assert!(
        seen[0].starts_with("GET /search?"),
        "경로: {}",
        seen[0].lines().next().unwrap_or("")
    );
    assert!(seen[0].contains("format=json"), "형식 파라미터");
}

// 위키백과 기본 경로도 실제 HTTP 전송(with_live)까지 스텁 서버로 탄다.
// (회귀: with_live가 없어 기본 provider가 항상 빈 목록이었다.)
#[test]
fn encyclopedia_search_wikipedia_stub_server() {
    let body = r#"{"query": {"pages": [
        {"pageid": 1, "title": "타이레놀", "extract": "아세트아미노펜 성분의 해열 진통제이다.",
         "fullurl": "https://ko.wikipedia.org/wiki/타이레놀"},
        {"pageid": 2, "title": "없는문서", "missing": true}
    ]}}"#;
    let (url, seen) = stub_searxng("HTTP/1.1 200 OK", body.to_string());
    let mut vars = searxng_vars(&url);
    vars.insert("WEB_SEARCH_PROVIDER".to_string(), "wikipedia".to_string());
    vars.insert("WIKI_API_URL".to_string(), url.clone());
    vars.insert(
        "WIKI_USER_AGENT".to_string(),
        "U-Fill-Test/1.0 (test@example.com)".to_string(),
    );
    let settings = Settings::from_map(&vars, false).expect("테스트 설정이 있어야 한다");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("테스트 런타임");
    let search = make_web_search(&settings, runtime.handle());
    let actual = encyclopedia_call(
        &search,
        TOOL_SEARCH,
        &json!({"query": "타이레놀", "max_results": 3}),
    )
    .expect("스텁 검색이 있어야 한다");
    assert_eq!(
        actual,
        json!({"result": [{
            "title": "타이레놀 - 위키백과",
            "url": "https://ko.wikipedia.org/wiki/타이레놀",
            "snippet": "아세트아미노펜 성분의 해열 진통제이다.",
        }]})
    );
    let seen = seen.lock().expect("잠금");
    assert_eq!(seen.len(), 1, "한 번만 부른다");
    assert!(
        seen[0].contains("action=query"),
        "위키 파라미터: {}",
        seen[0].lines().next().unwrap_or("")
    );
}

// 302가 오면 따라가지 않고 빈 목록이다 (두 번째 요청이 없어야 한다).
#[test]
fn encyclopedia_search_searxng_redirect_empty() {
    let (url, seen) = stub_searxng("HTTP/1.1 302 Found", String::new());
    let settings =
        Settings::from_map(&searxng_vars(&url), false).expect("테스트 설정이 있어야 한다");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("테스트 런타임");
    let search = make_web_search(&settings, runtime.handle());
    let actual = encyclopedia_call(
        &search,
        TOOL_SEARCH,
        &json!({"query": "타이레놀은뭐야", "max_results": 3}),
    )
    .expect("호출 모양은 있어야 한다");
    assert_eq!(actual, json!({"result": []}));
    assert_eq!(seen.lock().expect("잠금").len(), 1, "따라가면 안 된다");
}

// 1MiB를 넘는 응답은 받는 도중에 끊고 빈 목록이다.
#[test]
fn encyclopedia_search_searxng_oversize_empty() {
    let big = "x".repeat(1024 * 1024 + 100);
    let (url, _) = stub_searxng("HTTP/1.1 200 OK", big);
    let settings =
        Settings::from_map(&searxng_vars(&url), false).expect("테스트 설정이 있어야 한다");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("테스트 런타임");
    let search = make_web_search(&settings, runtime.handle());
    let actual = encyclopedia_call(
        &search,
        TOOL_SEARCH,
        &json!({"query": "타이레놀은뭐야", "max_results": 3}),
    )
    .expect("호출 모양은 있어야 한다");
    assert_eq!(actual, json!({"result": []}));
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

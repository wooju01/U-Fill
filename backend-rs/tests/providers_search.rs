//! 5-1 웹 검색·약국 라우터 포팅 테스트.
//!
//! `parity/fixtures.json`의 `search_human`·`pharmacies_nearby`를
//! 실제 앱(`common::test_app`)에 로그인해 호출·비교한다.
//! 병원 라우트는 픽스처가 없어 구현만 두고 테스트는 두지 않는다.
//! 위키백과 실호출은 `#[ignore]`로만 두고 평소에는 돌리지 않는다.

mod common;

use std::sync::Arc;

use ufill::providers::web_search::{
    FetchRequest, NaverEncycSearch, WebSearchProvider, make_web_search,
};

/// 픽스처 하나를 실제 앱에 그대로 때려 비교한다.
async fn check_fixture(name: &str) {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "hong").await;
    let f = common::fixture(name);
    let method = f["method"].as_str().expect("method가 있어야 한다");
    let path = f["path"].as_str().expect("path가 있어야 한다");
    let body = match &f["request"] {
        serde_json::Value::Null => None,
        other => Some(other.clone()),
    };
    let (status, actual) = common::call(&app, method, path, Some(&auth), body).await;
    assert_eq!(
        status.as_u16(),
        f["status"].as_u64().expect("status가 있어야 한다") as u16,
        "{name} 상태 코드"
    );
    assert_eq!(
        common::scrub_request_id(actual),
        common::scrub_request_id(f["response"].clone()),
        "{name} 응답"
    );
}

#[tokio::test]
async fn 통합검색_mock_픽스처와_같다() {
    check_fixture("search_human").await;
}

#[tokio::test]
async fn 근처약국_mock_픽스처와_같다() {
    check_fixture("pharmacies_nearby").await;
}

#[tokio::test]
async fn 근처병원_mock_픽스처와_같다() {
    check_fixture("hospitals_nearby").await;
}

#[tokio::test]
async fn 약국상세_mock_픽스처와_같다() {
    check_fixture("pharmacy_one").await;
}

#[tokio::test]
async fn 병원상세_mock_픽스처와_같다() {
    check_fixture("hospital_one").await;
}

#[tokio::test]
async fn 오타검색_mock_픽스처와_같다() {
    check_fixture("search_typo").await;
}

#[tokio::test]
async fn 문장검색_mock_픽스처와_같다() {
    check_fixture("search_sentence").await;
}

#[tokio::test]
async fn 부분일치검색_mock_픽스처와_같다() {
    check_fixture("search_partial").await;
}

#[tokio::test]
async fn 동물검색_mock_픽스처와_같다() {
    check_fixture("search_animal").await;
}

#[tokio::test]
async fn 스트림_줄순서가_픽스처와_같다() {
    use axum::{body::Body, extract::Request};
    use tower::ServiceExt;
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "hong").await;
    let f = common::fixture("search_stream_typo");
    let req = Request::builder()
        .method("GET")
        .uri(f["path"].as_str().expect("path가 있어야 한다"))
        .header("authorization", auth)
        .body(Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    assert_eq!(
        res.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/x-ndjson")
    );
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 64)
        .await
        .unwrap();
    let text = String::from_utf8(bytes.to_vec()).expect("UTF-8이어야 한다");
    let got: Vec<serde_json::Value> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("NDJSON 한 줄이어야 한다"))
        .collect();
    assert_eq!(
        serde_json::to_value(&got).expect("직렬화돼야 한다"),
        f["response"]["lines"].clone(),
        "줄 순서·형식"
    );
}

/// 키가 비면 전송을 시도하지 않고 빈 목록을 돌려준다 (예시 대체는 `make_web_search`가 맡는다).
#[tokio::test]
async fn 네이버_키없으면_건너뜀() {
    let spy: Arc<dyn Fn(FetchRequest) -> Result<serde_json::Value, String> + Send + Sync> =
        Arc::new(|_| panic!("키가 없는데 전송을 시도하면 안 된다"));
    let naver = NaverEncycSearch::new(
        "https://example.com".to_string(),
        String::new(),
        String::new(),
        1.0,
    )
    .with_fetch(spy.clone());
    assert!(naver.search("판콜", 3).is_empty());
    assert!(naver.suggest("판콜애이", 3).is_empty());
}

/// `MOCK_WEB=true`면 예시 대체가 나온다.
#[tokio::test]
async fn 예시선택이면_예시결과() {
    let state = common::mock_state();
    let web = make_web_search(&state.settings, &tokio::runtime::Handle::current());
    let hits = web.search("타이레놀", 3);
    assert_eq!(hits.len(), 1);
    assert!(hits[0].title.contains("(예시)"));
    assert_eq!(hits[0].url, "https://example.com/mock-web-result");
}

/// `curl`로 한 번 가져온다. 전송체가 생기면 `crate::providers::http` 자리와 바꾼다.
fn curl_fetch(req: FetchRequest, timeout_secs: u64) -> Result<serde_json::Value, String> {
    let query: Vec<String> = req
        .params
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect();
    let url = format!("{}?{}", req.url, query.join("&"));
    let mut cmd = std::process::Command::new("curl");
    cmd.args(["-sS", "--fail", "--max-time", &timeout_secs.to_string()]);
    for (k, v) in &req.headers {
        cmd.arg("-H");
        cmd.arg(format!("{k}: {v}"));
    }
    cmd.arg(&url);
    let out = cmd.output().map_err(|e| format!("curl 실행 실패: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "HTTP 실패: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("JSON 파싱 실패: {e}"))
}

/// 쿼리 조각 `%XX` 감싸기. 붙여 쓴 한글 검색어도 그대로 보낸다.
fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 위키백과 실호출. 평소에는 건너뛰고 `LIVE_WEB=1`일 때만 돈다.
/// 실측 실행은 통합 때 한다.
#[tokio::test]
#[ignore]
async fn 위키백과_실호출() {
    if std::env::var("LIVE_WEB").as_deref() != Ok("1") {
        return;
    }
    let user_agent = std::env::var("WIKI_USER_AGENT")
        .unwrap_or_else(|_| "U-Fill-Test/1.0 (test@example.com)".to_string());
    let wiki = ufill::providers::web_search::WikipediaSearch::new(
        "https://ko.wikipedia.org/w/api.php".to_string(),
        user_agent,
        10.0,
    )
    .with_fetch(Arc::new(|req| curl_fetch(req, 10)));
    let hits = wiki.search("타이레놀", 3);
    for hit in &hits {
        assert!(!hit.title.is_empty());
        assert!(hit.url.starts_with("https://"));
        assert!(!hit.snippet.is_empty());
        assert!(hit.title.ends_with(" - 위키백과"));
    }
}

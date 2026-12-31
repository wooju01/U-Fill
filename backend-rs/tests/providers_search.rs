//! 5-1 웹 검색·약국 라우터 포팅 테스트.
//!
//! `parity/fixtures.json`의 `search_human`·`pharmacies_nearby`를
//! 실제 앱(`common::test_app`)에 로그인해 호출·비교한다.
//! 병원 라우트는 픽스처가 없어 구현만 두고 테스트는 두지 않는다.
//! 위키백과 실호출은 `#[ignore]`로만 두고 평소에는 돌리지 않는다.

mod common;

use std::sync::Arc;

use ufill::providers::web_search::{
    FetchRequest, NaverEncycSearch, SearxngSearch, WebSearchProvider, make_web_search,
    parse_results,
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

// 아래부터 자체 SearXNG (가짜 응답)

fn searxng_sample() -> serde_json::Value {
    serde_json::json!({
        "results": [
            {"title": "<b>타이레놀</b>정", "url": "https://terms.naver.com/entry.naver?docId=1",
             "content": "아세트아미노펜 성분의 해열 진통제", "engine": "naver"},
            {"title": "타이레놀 - 위키백과", "url": "https://ko.wikipedia.org/wiki/타이레놀",
             "content": "해열진통제 브랜드이다.", "engine": "wikipedia"},
            {"title": "타이레놀 효능", "url": "https://www.health.kr/drug_info/basedrug/show_detail_open.asp?idx=1",
             "content": "아세트아미노펜 단일 성분 의약품", "engine": "bing"},
            {"title": "타이레놀 후기", "url": "https://blog.naver.com/x/1", "content": "해열 진통제 먹어 봄"},
            {"title": "타이레놀 최저가", "url": "https://shopping.naver.com/x", "content": "해열 진통제 팝니다"},
            {"title": "타이레놀", "url": "https://namu.wiki/w/타이레놀", "content": "해열 진통제 문서"},
            {"title": "타이레놀", "url": "http://terms.naver.com/entry.naver?docId=9", "content": "해열 진통제"},
            {"title": "타이레놀 사칭", "url": "https://evilhealth.kr/x", "content": "해열 진통제 사칭 사이트"},
            {"title": "날씨", "url": "https://ko.wikipedia.org/wiki/기상", "content": "대기 중의 물리 현상이다"},
            {"title": "타이레놀정", "url": "https://terms.naver.com/entry.naver?docId=1", "content": "중복 주소"},
        ]
    })
}

fn searxng_stub(data: serde_json::Value) -> SearxngSearch {
    SearxngSearch::new("http://127.0.0.1:8888".to_string(), 10.0)
        .with_fetch(Arc::new(move |_| Ok(data.clone())))
}

#[tokio::test]
async fn searxng_허용도메인만_남긴다() {
    let hits = parse_results(&searxng_sample());
    let urls: Vec<&str> = hits.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://terms.naver.com/entry.naver?docId=1",
            "https://ko.wikipedia.org/wiki/타이레놀",
            "https://www.health.kr/drug_info/basedrug/show_detail_open.asp?idx=1",
        ]
    );
    assert_eq!(hits[0].title, "타이레놀정"); // HTML 태그 벗김
}

#[tokio::test]
async fn searxng_키워드없는_결과는_버린다() {
    let data = serde_json::json!({
        "results": [
            {"title": "혈압약 중 어떤 약이 좋은가", "url": "https://www.health.kr/a",
             "content": "항고혈압약제 의약품 처방"},
            {"title": "판콜에이내복액", "url": "https://www.health.kr/b", "content": "감기약 이야기"},
            {"title": "판콜에이내복액", "url": "https://www.health.kr/c", "content": "해열 진통 성분 의약품"},
        ]
    });
    let hits = searxng_stub(data).search("판콜 알려줘", 3);
    let urls: Vec<&str> = hits.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(urls, ["https://www.health.kr/c"]);
}

#[tokio::test]
async fn searxng_실패하면_빈목록() {
    let failing = SearxngSearch::new("http://127.0.0.1:8888".to_string(), 10.0)
        .with_fetch(Arc::new(|_| Err("서버 오류 흉내".to_string())));
    assert!(failing.search("타이레놀", 3).is_empty());
    let empty = searxng_stub(serde_json::json!({"results": []}));
    assert!(empty.search("타이레놀", 3).is_empty());
}

#[tokio::test]
async fn searxng_질의인코딩과_형식파라미터() {
    use std::sync::Mutex;
    // 보낸 요청 기록 (url, params)
    type Seen = Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>;
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let seen_in = seen.clone();
    let web = SearxngSearch::new("http://127.0.0.1:8888".to_string(), 10.0).with_fetch(Arc::new(
        move |req: FetchRequest| {
            seen_in.lock().expect("잠금").push((req.url, req.params));
            Ok(serde_json::json!({"results": []}))
        },
    ));
    web.search("타이레놀은뭐야", 3);
    let seen = seen.lock().expect("잠금");
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, "http://127.0.0.1:8888/search");
    let params = &seen[0].1;
    assert!(params.contains(&("q".to_string(), "타이레놀".to_string())));
    assert!(params.contains(&("format".to_string(), "json".to_string())));
    assert!(params.contains(&("language".to_string(), "ko".to_string())));
}

#[tokio::test]
async fn searxng_오타에서_비슷한이름_제안() {
    let data = serde_json::json!({
        "results": [
            {"title": "판콜에이내복액 - 약학정보원", "url": "https://www.health.kr/x",
             "content": "판콜에이는 해열 진통 성분 의약품"},
        ]
    });
    let out = searxng_stub(data).suggest("판콜애이 부작용있어?", 3);
    // 동점 후보(판콜에이는) 순서는 정렬 구현에 따라 달라질 수 있어 포함 여부만 본다
    assert!(out.iter().any(|s| s.name == "판콜에이내복액"));
}

#[tokio::test]
async fn 설정에서_searxng을_고른다() {
    let mut vars = common::mock_vars();
    vars.insert("MOCK_WEB".to_string(), "false".to_string());
    vars.insert("WEB_SEARCH_PROVIDER".to_string(), "searxng".to_string());
    let settings = ufill::config::Settings::from_map(&vars, false).unwrap();
    assert_eq!(settings.searxng_url, "http://127.0.0.1:8888");
    assert_eq!(settings.searxng_timeout_seconds, 10.0);
    let web = make_web_search(&settings, &tokio::runtime::Handle::current());
    assert!(matches!(
        web,
        ufill::providers::web_search::WebSearch::Searxng(_)
    ));
}

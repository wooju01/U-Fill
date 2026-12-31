//! 웹 보충 검색 제공자 (F07 AI 채팅 보충용). Python `providers/web_search/`의 대응이다.
//!
//! - 글자 처리(`text.py`): 질문에서 약 이름 후보 뽑기, 약 관련 문서 판단, HTML 태그 지우기.
//! - `WebResult`·`NameSuggestion`·`WebSearchProvider`(`base.py`).
//! - 예시 대체(`mock.py`): 숫자가 없는 예시 결과 하나.
//! - 네이버 백과사전(`naver.py`): 키가 없으면 건너뜀, 실패하면 빈 목록.
//! - 한국어 위키백과(`wikipedia.py`): 연락처(User-Agent)가 없으면 건너뜀, 실패하면 빈 목록.
//! - 자체 SearXNG(`searxng.py`): 키 없음. 허용 도메인만 쓰고 실패하면 빈 목록.
//! - `make_web_search`: `Settings`로 예시·실물을 고른다 (`WEB_SEARCH_PROVIDER` 전환).
//!
//! 실제 HTTP 전송은 다른 작업자가 만드는 `crate::providers::http`가 맡는다.
//! 여기서는 가져오기 함수(`FetchFn`)를 바깥에서 꽂는 자리만 둔다.
//! 기본 가져오기는 실패를 돌려줘 Python "실패하면 빈 목록" 계약을 지킨다
//! (우리 약 데이터에서 근거를 못 찾았을 때만 쓰므로, 웹 결과가 없어도 채팅은 멈추지 않는다).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::Settings;

// 단어 끝에 붙는 조사 (한 번만 뗀다)
static PARTICLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(이랑|랑|하고|이나|이는|이가|이야|이에요|예요|은요|는요|에서|은|는|을|를|과|와|의|도|에|가|이|야)$")
        .expect("고정 정규식")
});

// 붙여 쓴 질문 끝의 흔한 말. 여러 번 뗀다
static QUESTION_ENDING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "(뭐야|뭐예요|뭔가요|뭐임|알려줘|알려주세요|괜찮아|괜찮나요|어때요|어때|되나요|돼요|돼|\
         먹어도|먹으면|먹고|먹어야해|먹어야돼|먹어야|먹나요|먹어요|마셔도|마시면|같이|함께|\
         있어요|있어|있나요|씩|좀|효과|효능|부작용|주의사항)$",
    )
    .expect("고정 정규식")
});

// 약 이름이 아닌 흔한 말
static STOPWORDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    [
        "먹어도",
        "먹으면",
        "먹을",
        "먹고",
        "같이",
        "함께",
        "부작용",
        "효능",
        "주의",
        "주의사항",
        "복용",
        "복용법",
        "하루",
        "얼마나",
        "어떻게",
        "언제",
        "뭐야",
        "뭐예요",
        "무엇",
        "알려줘",
        "알려",
        "주세요",
        "괜찮아",
        "되나요",
        "돼요",
        "있어",
        "있나요",
        "없어",
        "그럼",
        "그리고",
        "오늘",
        "내가",
        "사용법",
        "정보",
        "약은",
        "먹어",
        "먹는",
        "먹은",
        "마셔",
        "마셔도",
        "마시면",
        "마실",
        "드셔도",
        "드시면",
        "얼마",
        "몇",
        "알약",
        "조심",
        "조심할",
        "주의할",
        "피해야",
        "있을까",
        "궁금해",
        "몇개",
        "몇알",
        "몇번",
        "효과",
        "효과좀",
        "좀",
        "상호작용",
        "상호",
        "작용",
        "병용",
        "병용금기",
        "금기",
        "주의점",
        "약물",
        "확인",
        "여부",
        "음식",
        "먹을때",
        "때",
        "주의해야할",
        "주의해야",
        "안되는",
        "안",
        "되는",
        "음료",
        "같이먹으면",
        "관하여",
        "관해서",
        "대하여",
        "대해서",
    ]
    .into_iter()
    .collect()
});

// 약 관련 문서인지 판단하는 단어 (하나라도 있어야 근거로 쓴다)
static DRUG_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "의약품|약물|성분|치료제|진통|해열|소염|항염|항생|제제|처방|효능|복용|영양제|비타민|\
         건강기능식품|지방산|보충제|백신|호르몬",
    )
    .expect("고정 정규식")
});

static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("[가-힣A-Za-z][가-힣A-Za-z0-9\\-]+").expect("고정 정규식"));

// 붙여 쓴 말 가운데서 약 이름을 나누는 연결어 ("이부프로펜이랑타이레놀" → 이부프로펜 / 타이레놀)
static JOINER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("이랑|랑|하고|및").expect("고정 정규식"));

static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new("<[^>]+>").expect("고정 정규식"));

// 백과사전 검색(위키백과·네이버)이 같이 쓰는 글자 처리 끝

/// 띄어쓰기·연결어로 나눈 단어 목록 (원래 순서).
pub fn split_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for m in WORD.find_iter(text) {
        for part in JOINER.split(m.as_str()) {
            if !part.is_empty() {
                out.push(part.to_string());
            }
        }
    }
    out
}

/// 질문 끝말과 조사를 뗀다 ("타이레놀은뭐야" → "타이레놀"). 끝말은 여러 개 붙어 있을 수 있어 반복해서 뗀다.
pub fn clean_word(word: &str) -> String {
    let mut word = word.to_string();
    for _ in 0..4 {
        let stripped = QUESTION_ENDING.replace(&word, "").to_string();
        if stripped == word || stripped.chars().count() < 2 {
            break;
        }
        word = stripped;
    }
    PARTICLE.replace(&word, "").to_string()
}

/// 검색어로 쓸 약 이름 후보. 최근 말(뒤쪽)부터, 흔한 말은 뺀다.
pub fn keywords(text: &str, limit: usize) -> Vec<String> {
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for word in split_words(text).into_iter().rev() {
        let w = clean_word(&word);
        if w.chars().count() >= 2 && !STOPWORDS.contains(w.as_str()) && !seen.contains_key(&w) {
            seen.insert(w.clone(), ());
            order.push(w);
        }
    }
    order.into_iter().take(limit).collect()
}

/// AI가 적은 검색어에서 흔한 말을 빼고 약 이름만 남긴다 ('콜라 타이레놀 상호작용' → '콜라 타이레놀').
///
/// AI는 약 이름을 조사 없이 적으므로 조사는 떼지 않는다 ('판콜에이'가 '판콜에'로 보이지 않도록). 원래 순서를 지킨다.
pub fn clean_query(text: &str) -> String {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for m in WORD.find_iter(text) {
        let w = m.as_str();
        if STOPWORDS.contains(w)
            || STOPWORDS.contains(clean_word(w).as_str())
            || w.chars().count() < 2
            || !seen.insert(w.to_string())
        {
            continue;
        }
        out.push(w);
    }
    out.join(" ")
}

// 이름 제안 기준: 질문한 이름과 글자가 이만큼 겹쳐야 '혹시 이 약?'으로 보여 준다 (판콜애이 ↔ 판콜에이 0.75)
pub const SIMILAR_RATIO: f64 = 0.7;

/// difflib `SequenceMatcher(None, a, b).ratio()`의 작은 대응. `2 * 겹치는 글자 수 / 전체 글자 수`다.
fn matcher_ratio(a: &[char], b: &[char]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let hits = matching_len(a, 0, a.len(), b, 0, b.len());
    2.0 * hits as f64 / (a.len() + b.len()) as f64
}

/// 겹치는 덩어리 길이 합. difflib처럼 가장 긴 겹침부터 양옆으로 나눠 센다.
fn matching_len(a: &[char], alo: usize, ahi: usize, b: &[char], blo: usize, bhi: usize) -> usize {
    let (i, j, n) = longest_match(a, alo, ahi, b, blo, bhi);
    if n == 0 {
        return 0;
    }
    n + matching_len(a, alo, i, b, blo, j) + matching_len(a, i + n, ahi, b, j + n, bhi)
}

/// `[alo, ahi)` × `[blo, bhi)` 구간에서 가장 긴 겹침 (a 시작, b 시작, 길이).
fn longest_match(
    a: &[char],
    alo: usize,
    ahi: usize,
    b: &[char],
    blo: usize,
    bhi: usize,
) -> (usize, usize, usize) {
    let mut index: HashMap<char, Vec<usize>> = HashMap::new();
    for (k, ch) in b.iter().enumerate().take(bhi).skip(blo) {
        index.entry(*ch).or_default().push(k);
    }
    let mut best = (alo, blo, 0);
    for (i, ch) in a.iter().enumerate().take(ahi).skip(alo) {
        let Some(js) = index.get(ch) else {
            continue;
        };
        for &j in js {
            let mut n = 1;
            while i + n < ahi && j + n < bhi && a[i + n] == b[j + n] {
                n += 1;
            }
            if n > best.2 {
                best = (i, j, n);
            }
        }
    }
    best
}

/// `name`의 앞부분(길이 ±1)과 `word`가 얼마나 비슷한지 (판콜애이 ↔ 판콜에이내복액의 '판콜에이').
fn prefix_ratio(word: &str, name: &str) -> f64 {
    let word: Vec<char> = word.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let start = 1.max(word.len().saturating_sub(1));
    (start..=word.len() + 1)
        .map(|n| matcher_ratio(&word, &name[..n.min(name.len())]))
        .fold(0.0, f64::max)
}

/// `keywords()`가 뽑은 `word`의 원래 모습 (조사·끝말을 떼기 전, '판콜애' → '판콜애이'). 못 찾으면 `word`.
pub fn raw_word(text: &str, word: &str) -> String {
    split_words(text)
        .into_iter()
        .find(|w| clean_word(w) == word)
        .unwrap_or_else(|| word.to_string())
}

/// 오타로 보이는 `word`와 비슷한 이름들 (비슷한 순). `word`가 그대로 들어간 이름은 오타가 아니므로 뺀다.
pub fn similar_names(word: &str, names: &[String], limit: usize) -> Vec<String> {
    if word.chars().count() < 3 {
        return Vec::new();
    }
    let first = word.chars().next();
    let mut scored: HashMap<String, f64> = HashMap::new();
    for name in names {
        // 오타는 보통 첫 글자는 맞게 친다 (프리네어캡슐 → 올프리캡슐처럼 가운데 글자만 겹치는 다른 약을 막는다)
        if name.chars().count() < 2 || name.contains(word) || name.chars().next() != first {
            continue;
        }
        let ratio = prefix_ratio(word, name);
        if ratio >= SIMILAR_RATIO {
            let slot = scored.entry(name.clone()).or_insert(0.0);
            *slot = ratio.max(*slot);
        }
    }
    let mut scored: Vec<(String, f64)> = scored.into_iter().collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().map(|(n, _)| n).take(limit).collect()
}

/// 검색 결과의 `<b>` 같은 태그와 `&amp;` 같은 기호를 지운다.
pub fn strip_html(text: &str) -> String {
    let no_tags = TAG.replace_all(text, "");
    unescape_html(&no_tags).trim().to_string()
}

/// HTML 기호 풀기. `&amp;`·`&lt;`·`&gt;`·`&quot;`·`&#39;`·숫자 참조를 처리한다.
fn unescape_html(text: &str) -> String {
    static ENTITY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("&(#x[0-9A-Fa-f]+|#[0-9]+|[A-Za-z]+);").expect("고정 정규식"));
    ENTITY
        .replace_all(text, |caps: &regex::Captures| {
            let body = &caps[1];
            if let Some(number) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
                u32::from_str_radix(number, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| caps[0].to_string())
            } else if let Some(number) = body.strip_prefix('#') {
                number
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| caps[0].to_string())
            } else {
                match body {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "apos" | "#39" => "'",
                    "nbsp" => " ",
                    _ => &caps[0],
                }
                .to_string()
            }
        })
        .to_string()
}

// 아래부터 제공자 본체 (`base.py`·`mock.py`·`naver.py`·`wikipedia.py` 자리)

/// 웹 검색 결과 한 건.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebResult {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// 오타로 보이는 이름과 비슷한 실제 약 이름 ('판콜애이' → '판콜에이내복액').
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NameSuggestion {
    pub original: String,
    pub name: String,
}

/// 웹 검색 인터페이스. 실패하거나 결과가 없으면 빈 목록을 돌려준다 (채팅이 멈추지 않도록).
pub trait WebSearchProvider {
    /// 웹 검색. 실패하거나 결과가 없으면 빈 목록.
    fn search(&self, query: &str, max_results: usize) -> Vec<WebResult>;

    /// 질문의 약 이름이 오타일 때 비슷한 실제 약 이름. 지원하지 않거나 없으면 빈 목록.
    fn suggest(&self, query: &str, limit: usize) -> Vec<NameSuggestion> {
        let _ = (query, limit);
        Vec::new()
    }
}

/// 웹 검색 mock. 숫자가 없는 예시 결과 하나를 돌려준다.
pub struct MockWebSearch;

impl WebSearchProvider for MockWebSearch {
    fn search(&self, query: &str, max_results: usize) -> Vec<WebResult> {
        let head: String = query.chars().take(30).collect();
        vec![WebResult {
            title: format!("(예시) '{head}' 백과사전 검색 결과"),
            url: "https://example.com/mock-web-result".to_string(),
            snippet: "웹 검색 결과 자리입니다. 실제 검색은 MOCK_WEB=false로 켭니다.".to_string(),
        }]
        .into_iter()
        .take(max_results)
        .collect()
    }

    fn suggest(&self, query: &str, limit: usize) -> Vec<NameSuggestion> {
        // 예시: '판콜애이'(오타) → '판콜에이내복액'
        if query.contains("판콜애이") {
            vec![NameSuggestion {
                original: "판콜애이".to_string(),
                name: "판콜에이내복액".to_string(),
            }]
            .into_iter()
            .take(limit)
            .collect()
        } else {
            Vec::new()
        }
    }
}

/// 가져오기 요청 한 건. URL·쿼리·헤더만 담는다 (전송은 `crate::providers::http` 자리).
#[derive(Debug, Clone)]
pub struct FetchRequest {
    pub url: String,
    pub params: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
}

/// 실제 HTTP 한 번. `Ok`는 파싱된 JSON, `Err`는 실패 사유(키 값은 담지 않는다).
pub type FetchFn = Arc<dyn Fn(FetchRequest) -> Result<Value, String> + Send + Sync>;

/// 아직 전송체가 없으므로 실패를 돌려준다. Python "실패하면 빈 목록" 계약 그대로 빈 목록이 된다.
fn unconnected_fetch(_: FetchRequest) -> Result<Value, String> {
    Err("HTTP 전송 미연동 (crate::providers::http 자리)".to_string())
}

fn default_fetch() -> FetchFn {
    Arc::new(unconnected_fetch)
}

// 아래부터 네이버 백과사전 (`naver.py` 자리)

const NAVER_PATH: &str = "/search/v1/encyc";

// 지식백과 링크 주소 속 분류 (예: https://terms.naver.com/약학/...). 약학 → 의학·건강 → 나머지 순으로 앞에 둔다
const CATEGORY_RANK: [(&str, i64); 5] = [
    ("/약학/", 0),
    ("/의학", 1),
    ("/건강", 1),
    ("/생명", 1),
    ("/출산", 1),
];

fn rank_url(url: &str) -> i64 {
    // Python `unquote` 자리에 `%XX` 되돌리기를 손으로 처리한다 (분류 글자만 보면 된다).
    let decoded = percent_decode(url);
    CATEGORY_RANK
        .iter()
        .find(|(key, _)| decoded.contains(key))
        .map(|(_, rank)| *rank)
        .unwrap_or(2)
}

/// `%XX` 되돌리기. 잘못된 조각은 그대로 둔다.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

static NAME_PART: LazyLock<Regex> = LazyLock::new(|| Regex::new("\\(| - ").expect("고정 정규식"));

/// 백과사전 응답 items에서 약 관련 항목만 WebResult로 바꾼다.
pub fn parse_items(data: &Value) -> Vec<WebResult> {
    let mut results = Vec::new();
    let items = data.get("items").and_then(|v| v.as_array());
    for item in items.into_iter().flatten() {
        let title = strip_html(item.get("title").and_then(|v| v.as_str()).unwrap_or(""));
        let snippet = strip_html(
            item.get("description")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
        );
        let url = item
            .get("link")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if title.is_empty() || snippet.is_empty() || !url.starts_with("https://") {
            continue;
        }
        if !DRUG_WORDS.is_match(&format!("{title} {snippet}")) {
            continue;
        }
        results.push(WebResult {
            title: format!("{title} - 네이버 지식백과"),
            url,
            snippet,
        });
    }
    // 약학 분류(약학정보원 등)를 먼저, 기사·사건 같은 다른 분류는 뒤로 (같은 분류 안에서는 네이버 순서 유지)
    results.sort_by_key(|r| rank_url(&r.url));
    results
}

/// 네이버 백과사전 검색. 블로그·카페·지식iN·웹문서는 쓰지 않는다 (광고·개인 의견이 많음). 백과사전만 쓴다.
pub struct NaverEncycSearch {
    api_url: String,
    key_id: String,
    key: String,
    timeout_secs: f64,
    fetch: FetchFn,
}

impl NaverEncycSearch {
    pub fn new(api_url: String, key_id: String, key: String, timeout_secs: f64) -> Self {
        Self {
            api_url: api_url.trim_end_matches('/').to_string(),
            key_id,
            key,
            timeout_secs,
            fetch: default_fetch(),
        }
    }

    /// 테스트용 가짜 응답 꽂기 (Python `transport` 자리).
    pub fn with_fetch(mut self, fetch: FetchFn) -> Self {
        self.fetch = fetch;
        self
    }

    /// 실제 HTTP 전송으로 바꾸기. 동기 자리에서 부르므로 새 OS 스레드에서
    /// `block_on`한다 (`routers::chat_agent::Blocker`와 같은 이유).
    /// 핸들은 멀티스레드 런타임 것이어야 한다 (current_thread 핸들은
    /// 다른 스레드에서 `block_on`하면 걸린다).
    /// 키가 비면 `ready()`에서 걸러 빈 목록이 된다 (Python과 같음).
    pub fn with_live(mut self, handle: tokio::runtime::Handle) -> Self {
        let timeout_secs = self.timeout_secs;
        self.fetch = Arc::new(move |req: FetchRequest| {
            let res = std::thread::scope(|s| {
                s.spawn(|| {
                    handle.block_on(super::http::get_json(
                        &req.url,
                        &req.params,
                        &req.headers,
                        timeout_secs,
                    ))
                })
                .join()
            });
            match res {
                Ok(Ok(data)) => Ok(data),
                // 키 값이 로그에 남지 않도록 상태만 남긴다
                Ok(Err(err)) => Err(err.message),
                Err(_) => Err("네이버 백과사전 검색 스레드 실패".to_string()),
            }
        });
        self
    }

    fn ready(&self) -> bool {
        if self.key_id.is_empty() || self.key.is_empty() {
            // Python `logger.warning` 자리: 키 값이 로그에 남지 않도록 상태만 남긴다
            tracing::warn!(
                "NAVER_API_KEY_ID·NAVER_API_KEY가 비어 있어 네이버 백과사전 검색을 건너뜁니다"
            );
            return false;
        }
        true
    }

    /// 백과사전 API를 부르고 약 관련 항목만 돌려준다. 실패하면 빈 목록.
    fn fetch_words(&self, words: &[String], display: usize) -> Vec<WebResult> {
        let req = FetchRequest {
            url: format!("{}{NAVER_PATH}", self.api_url),
            params: vec![
                ("query".to_string(), words.join(" ")),
                ("display".to_string(), display.to_string()),
                ("start".to_string(), "1".to_string()),
                ("format".to_string(), "json".to_string()),
            ],
            headers: vec![
                ("X-NCP-APIGW-API-KEY-ID".to_string(), self.key_id.clone()),
                ("X-NCP-APIGW-API-KEY".to_string(), self.key.clone()),
            ],
        };
        let _timeout = self.timeout_secs;
        match (self.fetch)(req) {
            Ok(data) => parse_items(&data),
            Err(_) => {
                // 키 값이 로그에 남지 않도록 상태만 남긴다
                tracing::warn!("네이버 백과사전 검색 실패");
                Vec::new()
            }
        }
    }
}

impl WebSearchProvider for NaverEncycSearch {
    fn search(&self, query: &str, max_results: usize) -> Vec<WebResult> {
        let words = keywords(query, 3);
        if words.is_empty() || !self.ready() {
            return Vec::new();
        }
        // 약 관련이 아닌 항목을 걸러 내므로 조금 넉넉히 받는다
        let items = self.fetch_words(&words, (max_results * 3).min(30));
        // 질문의 약 이름이 제목·요약에 없는 문서는 버린다
        items
            .into_iter()
            .filter(|r| {
                words
                    .iter()
                    .any(|w| r.title.contains(w) || r.snippet.contains(w))
            })
            .take(max_results)
            .collect()
    }

    /// 네이버는 오타를 어느 정도 알아채고 비슷한 약 문서를 준다 ('판콜애이' → 판콜에이내복액).
    /// 그 제목·요약에서 질문한 이름과 비슷한 약 이름을 골라 '혹시 이 약?'으로 제안한다 (답하지는 않는다).
    fn suggest(&self, query: &str, limit: usize) -> Vec<NameSuggestion> {
        let words = keywords(query, 3);
        if words.is_empty() || !self.ready() {
            return Vec::new();
        }
        let mut suggestions: Vec<NameSuggestion> = Vec::new();
        for word in &words {
            let items = self.fetch_words(std::slice::from_ref(word), 10);
            // 제목의 약 이름('판콜에이내복액(…) - 네이버 지식백과' → '판콜에이내복액')과 요약 속 낱말이 후보
            let mut names: Vec<String> = items
                .iter()
                .map(|r| {
                    NAME_PART
                        .split(&r.title)
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_string()
                })
                .collect();
            for r in &items {
                names.extend(WORD.find_iter(&r.snippet).map(|m| m.as_str().to_string()));
            }
            let original = raw_word(query, word); // 화면이 질문 속 이 글자를 제안 이름으로 바꿔 다시 묻는다
            for n in similar_names(word, &names, limit) {
                suggestions.push(NameSuggestion {
                    original: original.clone(),
                    name: n,
                });
            }
        }
        // Python `dict.fromkeys` 자리: 전체가 같은 제안은 한 번만
        let mut seen = HashSet::new();
        suggestions
            .into_iter()
            .filter(|s| seen.insert((s.original.clone(), s.name.clone())))
            .take(limit)
            .collect()
    }
}

// 아래부터 위키백과 (`wikipedia.py` 자리)

// 위키백과 API가 한 번에 받는 제목 수 상한
const MAX_TITLES: usize = 50;
// 붙여 쓴 말에서 앞부분을 후보로 만들 때 볼 최대 글자 수
const MAX_WORD_LEN: usize = 15;

/// 질문에서 문서 제목 후보(약 이름일 수 있는 말)를 뽑는다. 최근 말이 뒤에 있으므로 뒤에서부터.
///
/// 띄어쓰기 없이 붙여 쓴 말("타이레놀은뭐야")도 찾도록 앞부분(타이레놀은뭐, 타이레놀은, 타이레놀, …)을 모두 후보로 넣는다.
/// 후보가 많아도 요청은 한 번이고, 약 문서가 아닌 것은 `parse_pages`가 걸러 낸다.
pub fn candidate_titles(text: &str, limit: usize) -> Vec<String> {
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut push = |w: &str| {
        if w.chars().count() >= 2 && !STOPWORDS.contains(w) && !seen.contains_key(w) {
            seen.insert(w.to_string(), ());
            order.push(w.to_string());
        }
    };
    for word in split_words(text).into_iter().rev() {
        let word: String = word.chars().take(MAX_WORD_LEN).collect();
        push(&word);
        push(&PARTICLE.replace(&word, ""));
        let chars: Vec<char> = word.chars().collect();
        for n in (2..chars.len()).rev() {
            push(&chars[..n].iter().collect::<String>());
        }
    }
    order.into_iter().take(limit).collect()
}

/// 찾은 문서 제목 → 그 문서를 찾게 한 후보 (대소문자 정리·리다이렉트를 따라간다).
fn source_map(query: &Value, candidates: &[String]) -> HashMap<String, String> {
    let mut normalized: HashMap<String, String> = HashMap::new();
    for n in query
        .get("normalized")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        if let (Some(from), Some(to)) = (
            n.get("from").and_then(|v| v.as_str()),
            n.get("to").and_then(|v| v.as_str()),
        ) {
            normalized.insert(from.to_string(), to.to_string());
        }
    }
    let mut redirects: HashMap<String, String> = HashMap::new();
    for r in query
        .get("redirects")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        if let (Some(from), Some(to)) = (
            r.get("from").and_then(|v| v.as_str()),
            r.get("to").and_then(|v| v.as_str()),
        ) {
            redirects.insert(from.to_string(), to.to_string());
        }
    }
    let mut sources: HashMap<String, String> = HashMap::new();
    for c in candidates {
        let title = normalized.get(c).cloned().unwrap_or_else(|| c.clone());
        let title = redirects.get(&title).cloned().unwrap_or(title);
        // 같은 문서를 여러 후보가 찾으면 가장 긴 후보를 남긴다
        if c.len() > sources.get(&title).map(|s| s.len()).unwrap_or(0) {
            sources.insert(title, c.clone());
        }
    }
    sources
}

/// 위키백과 query 응답에서 약 관련 문서만 WebResult로 바꾼다.
///
/// 붙여 쓴 말의 앞부분 후보끼리 겹치면(예: "아세트"와 "아세트아미노펜") 더 긴 후보로 찾은 문서만 남긴다.
pub fn parse_pages(data: &Value, candidates: &[String]) -> Vec<WebResult> {
    let query = data.get("query").cloned().unwrap_or(Value::Null);
    let sources = source_map(&query, candidates);
    let mut found: Vec<(String, WebResult)> = Vec::new();
    for p in query
        .get("pages")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        let extract = p
            .get("extract")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let title = p.get("title").and_then(|v| v.as_str()).unwrap_or("");
        if p.get("missing").is_some() || extract.is_empty() || !DRUG_WORDS.is_match(&extract) {
            continue;
        }
        let source = sources
            .get(title)
            .cloned()
            .unwrap_or_else(|| title.to_string());
        found.push((
            source,
            WebResult {
                title: format!("{title} - 위키백과"),
                url: p
                    .get("fullurl")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                snippet: extract,
            },
        ));
    }

    let found_sources: Vec<String> = found.iter().map(|(s, _)| s.clone()).collect();
    let mut kept: Vec<(String, WebResult)> = found
        .into_iter()
        .filter(|(s, _)| {
            !found_sources
                .iter()
                .any(|o| o != s && o.starts_with(s.as_str()))
        })
        .collect();
    // 후보 순서(최근 말 먼저)대로 정렬
    let order: HashMap<&str, usize> = candidates
        .iter()
        .enumerate()
        .map(|(i, c)| (c.as_str(), i))
        .collect();
    kept.sort_by_key(|(s, _)| order.get(s.as_str()).copied().unwrap_or(order.len()));
    kept.into_iter().map(|(_, r)| r).collect()
}

/// 한국어 위키백과 공식 API로 약 정보를 찾는다.
///
/// 질문 문장을 그대로 검색하면 엉뚱한 문서가 나오므로, 질문에서 단어를 뽑아 **문서 제목으로 정확히** 찾는다
/// (리다이렉트 따라감: "오메가3" → "오메가-3 지방산").
/// 내용은 CC BY-SA라 화면에 출처 링크를 보여 준다.
pub struct WikipediaSearch {
    api_url: String,
    user_agent: String,
    timeout_secs: f64,
    fetch: FetchFn,
}

impl WikipediaSearch {
    pub fn new(api_url: String, user_agent: String, timeout_secs: f64) -> Self {
        Self {
            api_url,
            user_agent,
            timeout_secs,
            fetch: default_fetch(),
        }
    }

    /// 테스트용 가짜 응답 꽂기 (Python `transport` 자리).
    pub fn with_fetch(mut self, fetch: FetchFn) -> Self {
        self.fetch = fetch;
        self
    }

    /// 실제 HTTP 전송으로 바꾸기. 동기 자리에서 부르므로 새 OS 스레드에서
    /// `block_on`한다. 핸들은 멀티스레드 런타임 것이어야 한다.
    /// 연락처가 비면 `search`에서 걸러 빈 목록이 된다 (Python과 같음).
    pub fn with_live(mut self, handle: tokio::runtime::Handle) -> Self {
        let timeout_secs = self.timeout_secs;
        self.fetch = Arc::new(move |req: FetchRequest| {
            let res = std::thread::scope(|s| {
                s.spawn(|| {
                    handle.block_on(super::http::get_json(
                        &req.url,
                        &req.params,
                        &req.headers,
                        timeout_secs,
                    ))
                })
                .join()
            });
            match res {
                Ok(Ok(data)) => Ok(data),
                Ok(Err(err)) => Err(err.message),
                Err(_) => Err("위키백과 검색 스레드 실패".to_string()),
            }
        });
        self
    }
}

impl WebSearchProvider for WikipediaSearch {
    fn search(&self, query: &str, max_results: usize) -> Vec<WebResult> {
        if self.user_agent.is_empty() {
            tracing::warn!(
                "WIKI_USER_AGENT가 비어 있어 위키백과 검색을 건너뜁니다 (위키미디어 정책상 연락처 필요)"
            );
            return Vec::new();
        }
        let titles = candidate_titles(query, MAX_TITLES);
        if titles.is_empty() {
            return Vec::new();
        }
        let req = FetchRequest {
            url: self.api_url.clone(),
            params: vec![
                ("action".to_string(), "query".to_string()),
                ("titles".to_string(), titles.join("|")),
                ("redirects".to_string(), "1".to_string()),
                ("prop".to_string(), "extracts|info".to_string()),
                ("exintro".to_string(), "1".to_string()),
                ("explaintext".to_string(), "1".to_string()),
                ("exsentences".to_string(), "3".to_string()),
                ("inprop".to_string(), "url".to_string()),
                ("format".to_string(), "json".to_string()),
                ("formatversion".to_string(), "2".to_string()),
            ],
            headers: vec![("User-Agent".to_string(), self.user_agent.clone())],
        };
        let _timeout = self.timeout_secs;
        // 요청은 한 번에 하나씩만 보낸다 (위키미디어 정책: 동시 요청 1개)
        match (self.fetch)(req) {
            Ok(data) => parse_pages(&data, &titles)
                .into_iter()
                .take(max_results)
                .collect(),
            Err(_) => {
                tracing::warn!("위키백과 검색 실패");
                Vec::new()
            }
        }
    }
}

// 아래부터 자체 SearXNG (`searxng.py` 자리)

// 허용 도메인. 호스트가 이와 정확히 같거나 그 서브도메인일 때만 통과한다.
const ALLOWED_DOMAINS: [&str; 6] = [
    "terms.naver.com",
    "ko.wikipedia.org",
    "health.kr",
    "mfds.go.kr",
    "nedrug.mfds.go.kr",
    "kdca.go.kr",
];

// 요약 길이 상한 (글자 수).
const MAX_SNIPPET_CHARS: usize = 500;

// 응답 크기 상한 (1MiB, Python과 같음). 받는 도중에 넘기면 끊고 빈 목록이다.
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

/// `https://호스트/...`에서 호스트만 소문자로. https가 아니면 `None`.
fn host_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split('/').next().unwrap_or("");
    let host = host.split('@').next_back().unwrap_or("");
    let host = host.split(':').next().unwrap_or("");
    if host.is_empty() {
        return None;
    }
    Some(host.to_lowercase())
}

/// https URL이고 호스트가 허용 도메인(또는 그 서브도메인)인지.
/// 접미사 흉내(`evilhealth.kr`)를 막으려고 점(`.`) 경계로 본다.
fn allowed_host(url: &str) -> bool {
    let Some(host) = host_of(url) else {
        return false;
    };
    ALLOWED_DOMAINS
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// SearXNG JSON 응답(results)에서 허용·약 관련 항목만 WebResult로 바꾼다.
pub fn parse_results(data: &Value) -> Vec<WebResult> {
    let mut results = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let items = data.get("results").and_then(|v| v.as_array());
    for item in items.into_iter().flatten() {
        let url = item
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if seen.contains(&url) || !allowed_host(&url) {
            continue;
        }
        let title = strip_html(item.get("title").and_then(|v| v.as_str()).unwrap_or(""));
        let snippet: String =
            strip_html(item.get("content").and_then(|v| v.as_str()).unwrap_or(""))
                .chars()
                .take(MAX_SNIPPET_CHARS)
                .collect();
        if title.is_empty() || snippet.is_empty() {
            continue;
        }
        if !DRUG_WORDS.is_match(&format!("{title} {snippet}")) {
            continue;
        }
        seen.insert(url.clone());
        results.push(WebResult {
            title,
            url,
            snippet,
        });
    }
    results
}

/// 자체 SearXNG 검색. 네이버 지식백과 API가 막혀 그 자리를 대신한다.
/// 블로그·카페·지식iN·쇼핑·뉴스·나무위키는 버리고, 허용 도메인 결과가
/// 0건이면 빈 목록으로 끝낸다 (블로그로 폴백 금지).
pub struct SearxngSearch {
    base_url: String,
    timeout_secs: f64,
    fetch: FetchFn,
}

impl SearxngSearch {
    pub fn new(base_url: String, timeout_secs: f64) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            timeout_secs,
            fetch: default_fetch(),
        }
    }

    /// 테스트용 가짜 응답 꽂기 (Python `transport` 자리).
    pub fn with_fetch(mut self, fetch: FetchFn) -> Self {
        self.fetch = fetch;
        self
    }

    /// 실제 HTTP 전송으로 바꾸기. 동기 자리에서 부르므로 새 OS 스레드에서
    /// `block_on`한다. 핸들은 멀티스레드 런타임 것이어야 한다 (current_thread
    /// 핸들은 다른 스레드에서 `block_on`하면 걸린다). 운영은 멀티스레드다.
    pub fn with_live(mut self, handle: tokio::runtime::Handle) -> Self {
        let timeout_secs = self.timeout_secs;
        self.fetch = Arc::new(move |req: FetchRequest| {
            let res = std::thread::scope(|s| {
                s.spawn(|| {
                    handle.block_on(super::http::get_json_capped(
                        &req.url,
                        &req.params,
                        &req.headers,
                        timeout_secs,
                        MAX_RESPONSE_BYTES,
                    ))
                })
                .join()
            });
            match res {
                Ok(Ok(data)) => Ok(data),
                Ok(Err(err)) => Err(err.message),
                Err(_) => Err("SearXNG 검색 스레드 실패".to_string()),
            }
        });
        self
    }

    /// SearXNG을 부르고 허용·약 관련 항목만 돌려준다. 실패하면 빈 목록.
    fn fetch_words(&self, words: &[String]) -> Vec<WebResult> {
        let req = FetchRequest {
            url: format!("{}/search", self.base_url),
            params: vec![
                ("q".to_string(), words.join(" ")),
                ("format".to_string(), "json".to_string()),
                ("language".to_string(), "ko".to_string()),
            ],
            headers: Vec::new(),
        };
        let _timeout = self.timeout_secs;
        match (self.fetch)(req) {
            Ok(data) => parse_results(&data),
            Err(_) => {
                tracing::warn!("SearXNG 검색 실패");
                Vec::new()
            }
        }
    }
}

impl WebSearchProvider for SearxngSearch {
    fn search(&self, query: &str, max_results: usize) -> Vec<WebResult> {
        let words = keywords(query, 3);
        if words.is_empty() {
            return Vec::new();
        }
        let items = self.fetch_words(&words);
        // 질문의 약 이름이 제목·요약에 없는 문서는 버린다 (네이버 방식과 같음)
        items
            .into_iter()
            .filter(|r| {
                words
                    .iter()
                    .any(|w| r.title.contains(w) || r.snippet.contains(w))
            })
            .take(max_results)
            .collect()
    }

    /// 제목·요약에서 질문한 이름과 비슷한 약 이름을 골라 '혹시 이 약?'으로 제안한다 (답하지는 않는다).
    fn suggest(&self, query: &str, limit: usize) -> Vec<NameSuggestion> {
        let words = keywords(query, 3);
        if words.is_empty() {
            return Vec::new();
        }
        let mut suggestions: Vec<NameSuggestion> = Vec::new();
        for word in &words {
            let items = self.fetch_words(std::slice::from_ref(word));
            // 제목의 약 이름('판콜에이내복액 - 약학정보원' → '판콜에이내복액')과 요약 속 낱말이 후보
            let mut names: Vec<String> = items
                .iter()
                .map(|r| {
                    NAME_PART
                        .split(&r.title)
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_string()
                })
                .collect();
            for r in &items {
                names.extend(WORD.find_iter(&r.snippet).map(|m| m.as_str().to_string()));
            }
            let original = raw_word(query, word); // 화면이 질문 속 이 글자를 제안 이름으로 바꿔 다시 묻는다
            for n in similar_names(word, &names, limit) {
                suggestions.push(NameSuggestion {
                    original: original.clone(),
                    name: n,
                });
            }
        }
        // Python `dict.fromkeys` 자리: 전체가 같은 제안은 한 번만
        let mut seen = HashSet::new();
        suggestions
            .into_iter()
            .filter(|s| seen.insert((s.original.clone(), s.name.clone())))
            .take(limit)
            .collect()
    }
}

// 아래부터 선택 (`factory.make_web_search` 자리)

// MCP 클라이언트(`mcp_client.py`)는 Python 전용(mcp 크레이트 없음)이라 Rust에서는 직접 고른다.
// Python 공장에서 백과사전 MCP 서버에 넘기던 `WEB_SEARCH_PROVIDER` 값을 여기서 그대로 쓴다.

/// 예시·네이버·위키백과·SearXNG 중 하나. Python `WebSearchProvider` 자리에 둔다.
pub enum WebSearch {
    Mock(MockWebSearch),
    Naver(NaverEncycSearch),
    Wikipedia(WikipediaSearch),
    Searxng(SearxngSearch),
}

impl WebSearchProvider for WebSearch {
    fn search(&self, query: &str, max_results: usize) -> Vec<WebResult> {
        match self {
            Self::Mock(inner) => inner.search(query, max_results),
            Self::Naver(inner) => inner.search(query, max_results),
            Self::Wikipedia(inner) => inner.search(query, max_results),
            Self::Searxng(inner) => inner.search(query, max_results),
        }
    }

    fn suggest(&self, query: &str, limit: usize) -> Vec<NameSuggestion> {
        match self {
            Self::Mock(inner) => inner.suggest(query, limit),
            Self::Naver(inner) => inner.suggest(query, limit),
            Self::Wikipedia(inner) => inner.suggest(query, limit),
            Self::Searxng(inner) => inner.suggest(query, limit),
        }
    }
}

/// `Settings`로 예시·실물을 고른다. `MOCK_WEB`이면 예시, 아니면 `WEB_SEARCH_PROVIDER` 전환이다.
/// 키·연락처가 비어도 실물을 돌려준다 (건너뜀은 각 제공자의 `search` 안에서 Python과 같이 판단한다).
pub fn make_web_search(settings: &Settings, handle: &tokio::runtime::Handle) -> WebSearch {
    if settings.is_mock("web") {
        return WebSearch::Mock(MockWebSearch);
    }
    if settings.web_search_provider == "naver" {
        return WebSearch::Naver(
            NaverEncycSearch::new(
                settings.naver_api_url.clone(),
                settings.naver_api_key_id.clone(),
                settings.naver_api_key.clone(),
                settings.request_timeout_seconds,
            )
            .with_live(handle.clone()),
        );
    }
    if settings.web_search_provider == "searxng" {
        return WebSearch::Searxng(
            SearxngSearch::new(
                settings.searxng_url.clone(),
                settings.searxng_timeout_seconds,
            )
            .with_live(handle.clone()),
        );
    }
    WebSearch::Wikipedia(
        WikipediaSearch::new(
            settings.wiki_api_url.clone(),
            settings.wiki_user_agent.clone(),
            settings.request_timeout_seconds,
        )
        .with_live(handle.clone()),
    )
}

// REGEX-NOTE: Rust regex 크레이트는 전후방탐색을 지원하지 않아 원본의 아래 검사를 코드로 대체했다.
// ① 멀미 패턴의 `타(?!는\s*듯|는\s*것\s*같|들)`: '타' 뒤에 '는 듯'·'는 것 같'·'들'이 오면('타는 듯이') 탄 것이 아니다.
// ② 생리통 패턴의 `생리(?!식염)`: '생리식염'은 생리통이 아니다.
// ③ 고혈압 패턴의 `(?<!저)혈압`: '저혈압'은 고혈압이 아니다.
// ④ `RIDE.*SICK|SICK.*RIDE`는 같은 줄에 타는 말과 속 안 좋은 말이 둘 다 있는지로 본다 (`.`는 줄바꿈을 넘지 않음).
//! 약 검색(F06): 돌려 말한 증상 문장을 설명서에 쓰는 낱말로 바꾼다. '차만 타면 속이 울렁거려요' → 멀미.
//!
//! Python `rules/search_phrases.py`의 Rust 대응이다.

use std::sync::LazyLock;

use regex::Regex;

/// 타는 말. `(?:^|\s)`부터 동사까지 — 동사 뒤 검사는 `has_ride`에서 한다.
static RIDE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:^|\s)(?:차|버스|택시|기차|지하철|배|비행기|자동차)(?:만|를|을|에|에서|에만)?\s*(?:오래\s*|자주\s*)?(?:타|탈|탔)",
    )
    .expect("정규식")
});
/// 속 안 좋은 말.
static SICK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"울렁|메스|미식|어지|토할|토해|토가|토하|구역").expect("정규식"));
/// '타는 듯'·'타는 것 같' — 타고 가는 것이 아니다.
static RIDE_NOT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^는\s*듯|^는\s*것\s*같").expect("정규식"));

static TOOTHACHE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:^|\s)(?:이가|이빨[이도]?|어금니[가도]?|사랑니[가도]?|잇몸[이도]?)\s*(?:너무\s*|자꾸\s*|계속\s*)?(?:욱신|쑤시|쑤셔|시큰|아프|아파|아픈)",
    )
    .expect("정규식")
});
/// 생리통 — `생리` 뒤 검사는 `has_menstrual`에서 한다.
static MENSTRUAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"생리.*(?:배|허리).*(?:아프|아파|아픈)").expect("정규식"));
static ATHLETE_FOOT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"발가락.*(?:가렵|가려|벗겨|갈라)").expect("정규식"));
static SPRAIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:허리|발목|손목).*(?:삐끗|삐었|접질)").expect("정규식"));
/// 고혈압 — 앞 글자 검사는 `has_high_pressure`에서 한다.
static HIGH_PRESSURE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"혈압이?\s*(?:너무\s*|좀\s*|자꾸\s*)?높").expect("정규식"));

/// 약을 찾는 말이 아니라 주의·부작용·같이 먹기를 묻는 문장은 바꾸지 않는다.
static NOT_LOOKING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"안\s*(?:되|돼|좋)|부작용|주의|피해야|같이|함께|먹어도|복용해도|되나|될까")
        .expect("정규식")
});

/// 같은 줄에 타는 말(가짜 '타는 듯' 제외)과 속 안 좋은 말이 둘 다 있는지.
fn has_motion_sickness(line: &str) -> bool {
    if !SICK.is_match(line) {
        return false;
    }
    for m in RIDE.find_iter(line) {
        let rest = &line[m.end()..];
        // 동사가 '타'고 뒤가 '는 듯'·'는 것 같'·'들'이면 탄 것이 아니다.
        if line[..m.end()].ends_with('타') && (rest.starts_with('들') || RIDE_NOT.is_match(rest))
        {
            continue;
        }
        return true;
    }
    false
}

/// '생리식염'이 아닌 '생리' 뒤에 배·허리 아픔이 있는지.
fn has_menstrual(query: &str) -> bool {
    let mut from = 0;
    while let Some(pos) = query[from..].find("생리") {
        let start = from + pos;
        let after = &query[start + "생리".len()..];
        if !after.starts_with("식염") && MENSTRUAL.is_match(&query[start..]) {
            return true;
        }
        from = start + "생리".len();
    }
    false
}

/// '저혈압'이 아닌 혈압 높음이 있는지.
fn has_high_pressure(query: &str) -> bool {
    for m in HIGH_PRESSURE.find_iter(query) {
        if !query[..m.start()].ends_with('저') {
            return true;
        }
    }
    false
}

/// 문장이 뜻하는 증상을 설명서의 낱말로. 해당하는 표현이 없으면 빈 목록.
/// Python `phrase_words`와 같다.
pub fn phrase_words(query: &str) -> Vec<String> {
    if NOT_LOOKING.is_match(query) {
        return Vec::new();
    }
    // (표현 검사, 효능 글에서 찾을 낱말). 앞에서부터 맞는 것을 쓴다.
    if query.lines().any(has_motion_sickness) {
        return vec!["멀미".to_string()];
    }
    if TOOTHACHE.is_match(query) {
        return vec!["치통".to_string()];
    }
    if has_menstrual(query) {
        return ["생리통", "월경통", "월경곤란"]
            .iter()
            .map(|s| s.to_string())
            .collect();
    }
    if ATHLETE_FOOT.is_match(query) {
        return ["무좀", "백선"].iter().map(|s| s.to_string()).collect();
    }
    if SPRAIN.is_match(query) {
        return ["염좌", "요통", "삠"]
            .iter()
            .map(|s| s.to_string())
            .collect();
    }
    if has_high_pressure(query) {
        return vec!["고혈압".to_string()];
    }
    Vec::new()
}

// REGEX-NOTE: Rust regex 크레이트는 전후방탐색을 지원하지 않아 두 군데를 직접 검사로 대체했다.
// ① _PER·parse_dose의 `g(?![a-zA-Z])`: 단위 'g' 바로 뒤가 영문자인 경우(예: 'mg')를 만나면 그 조각을 버린다.
// ② _SUSTAINED의 `(?<![A-Za-z])(?:SR|ER|…)(?![A-Za-z])`: 영문 약자 앞뒤가 ASCII 영숫자가 아닐 때만 인정한다.
// 동등성은 backend-rs/tests/rules_misc.rs의 단위 뒤 영문자·서방 약자 경계 테스트로 확인한다.
//! 하루 최대 용량·투여기간 판정 (내 정보 '복용 주의').
//!
//! 기준은 식약처 DUR 성분정보(용량주의·투여기간주의)만 쓴다. 기준이 없거나 읽을 수 없는 성분은 판정하지 않는다
//! ('안전'이 아니라 '기준 없음'). 염·수화물 이름이 달라 양을 똑같이 견줄 수 없으면 크게 넘을 때만 알린다.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use chrono::{Duration, NaiveDate};
use regex::Regex;

use super::interaction_rules::base_ingredient;

/// DUR 용량주의 출처 표기.
pub const DOSE_SOURCE: &str = "식약처 DUR 용량주의";
/// DUR 투여기간주의 출처 표기.
pub const PERIOD_SOURCE: &str = "식약처 DUR 투여기간주의";

// 염·수화물 이름이 달라 무게를 그대로 견줄 수 없을 때, 이만큼 넘어야 알린다
/// 확실하지 않은 비교에서 초과로 보는 배율.
pub const _UNSURE_RATIO: f64 = 1.5;
// 같은 약을 이만큼 일찍 다시 받은 것은 앞 약을 다 먹고 이어 먹는 것으로 본다 (겹쳐 먹는 것으로 세지 않게)
/// 이어 먹는 것으로 보는 앞당김 일수.
pub const EARLY_REFILL_DAYS: i64 = 3;

/// 무게 단위 → mg 배율. 무게 단위가 아니면(아이.유·밀리리터) None.
fn _unit_scale(unit: &str) -> Option<f64> {
    match unit.trim() {
        "그램" | "g" => Some(1000.0),
        "밀리그램" | "mg" | "㎎" => Some(1.0),
        "마이크로그램" | "μg" | "㎍" | "mcg" => Some(0.001),
        _ => None,
    }
}

/// 띄어쓰기를 뗀다.
fn _squash(text: &str) -> String {
    text.split_whitespace().collect()
}

/// 쉼표를 뗀 실수. 숫자가 아니면 None.
fn _number(text: &str) -> Option<f64> {
    text.replace(',', "").trim().parse::<f64>().ok()
}

/// '2.4', '그램' → 2400.0. 무게 단위가 아니면(아이.유·밀리리터) None.
pub fn to_mg(amount: &str, unit: &str) -> Option<f64> {
    let (value, scale) = (_number(amount)?, _unit_scale(unit)?);
    Some((value * scale * 1e6).round() / 1e6)
}

// ---------- 약에 든 성분 양 ----------

/// 제품에 든 주성분 하나. pers는 이 양이 든 제품 양: ((1, '정'),), ((20, 'mL'), (1, '포')).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Strength {
    pub name: String,
    pub amount_mg: Option<f64>,
    pub pers: Vec<(f64, String)>,
    pub code: String,
    pub as_name: String,
    pub as_mg: Option<f64>,
}

/// 한 번에 먹는 양 × 하루 횟수.
#[derive(Debug, Clone, PartialEq)]
pub struct Dose {
    pub amount: f64,
    pub unit: String,
    pub times: f64,
}

// 총량 속 제품 양 조각. 'g' 뒤 영문자는 만나면 그 조각을 버린다 (원본 g(?![a-zA-Z])와 같게).
static _PER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d+(?:\.\d+)?)\s*(정|캡슐|포|매|mL|ml|㎖|밀리리터|g|그램)").expect("정규식 오류")
});
static _PER_UNIT: &[(&str, &str)] = &[
    ("ml", "mL"),
    ("㎖", "mL"),
    ("밀리리터", "mL"),
    ("그램", "g"),
];

/// 단위 뒤가 영문자인지 (원본의 g(?![a-zA-Z]) 전방탐색 대체).
fn _g_followed_by_letter(text: &str, end: usize) -> bool {
    text[end..]
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic())
}

fn _canon_unit(unit: &str) -> String {
    _PER_UNIT
        .iter()
        .find(|(k, _)| *k == unit)
        .map(|(_, v)| (*v).to_string())
        .unwrap_or_else(|| unit.to_string())
}

/// '총량' 글자 → 제품 양. '1정125.7밀리그램' → ((1, 정),), '이 약 20mL 중-1포' → ((20, mL), (1, 포)).
pub fn parse_pers(total: &str) -> Vec<(f64, String)> {
    let mut found = Vec::new();
    for cap in _PER.captures_iter(total) {
        if &cap[2] == "g" && _g_followed_by_letter(total, cap.get(0).unwrap().end()) {
            continue;
        }
        if let Some(value) = _number(&cap[1])
            && value > 0.0
        {
            found.push((value, _canon_unit(&cap[2])));
        }
    }
    found
}

static _DOSE_UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(\d+(?:\.\d+)?)?\s*(정|캡슐|포|매|mL|ml|g)(?:\s*/\s*(\S+))?")
        .expect("정규식 오류")
});
static _DOSE_MEMO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"1회\s*(\d+(?:\.\d+)?)\s*(정|캡슐|포|매|mL|ml|g)").expect("정규식 오류")
});

/// 단위 칸을 뜯는다. (배수, 단위, 분모) — 원본 `re.match`처럼 앞에서만 맞춘다.
/// 'g' 뒤에 영문자가 오면('mg') 단위가 아니다 (원본 g(?![a-zA-Z])와 같게).
fn _split_dose_unit(unit: &str) -> Option<(Option<f64>, String, Option<String>)> {
    let cap = _DOSE_UNIT.captures(unit)?;
    let unit_end = cap.get(2).unwrap().end();
    if &cap[2] == "g"
        && unit[unit_end..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic())
    {
        return None;
    }
    let num = match cap.get(1) {
        Some(m) if !m.as_str().is_empty() => _number(m.as_str()),
        _ => None,
    };
    Some((
        num,
        _canon_unit(&cap[2]),
        cap.get(3).map(|m| m.as_str().to_string()),
    ))
}

/// 내 약에 적힌 양 → Dose. 1회 양이나 하루 횟수를 모르면 None (짐작하지 않는다.
///
/// 심평원에서 가져온 약은 1회투약량·1일투여횟수·단위('1정', '20mL/포'), 사진·직접 등록은 메모('1회 1정, 식후 30분')와
/// 시간대 수로 안다. 병째로 받는 물약('100mL/병')은 한 번에 먹는 양을 알 수 없어 None.
pub fn parse_dose(
    dose_once: &str,
    doses_daily: &str,
    unit: &str,
    memo: &str,
    slots: usize,
) -> Option<Dose> {
    let mut amount = _number(dose_once);
    let mut times = _number(doses_daily);
    if times.is_none() {
        times = if slots > 0 { Some(slots as f64) } else { None };
    }
    let kind: String;
    if amount.is_some() {
        let (num, k, denom) = _split_dose_unit(unit)?;
        // 원본과 같은 조건: mL·g 뒤에 포·팩·스틱이 아닌 분모가 오면 한 번에 먹는 양을 알 수 없다.
        // ('ml'은 위에서 'mL으로 정규화했으므로 원본의 ("mL", "ml", "g") 검사와 결과가 같다.)
        if let Some(d) = denom
            && (k == "mL" || k == "g")
            && !["포", "팩", "스틱"].contains(&d.as_str())
        {
            return None;
        }
        amount = Some(amount.unwrap() * num.unwrap_or(1.0));
        kind = k;
    } else {
        let cap = _DOSE_MEMO.captures(memo)?;
        let unit_end = cap.get(2).unwrap().end();
        if &cap[2] == "g"
            && memo[unit_end..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic())
        {
            return None;
        }
        amount = _number(&cap[1]);
        kind = _canon_unit(&cap[2]);
    }
    let (amount, times) = (amount?, times?);
    if amount <= 0.0 || times <= 0.0 {
        return None;
    }
    Some(Dose {
        amount,
        unit: kind,
        times,
    })
}

/// 하루에 먹는 성분 양. 제품 양의 단위가 먹는 단위와 맞는 줄만 쓴다(맞는 것이 없으면 빈 목록).
///
/// 포장마다 같은 성분을 되풀이해 적은 제품('100mL 중', '20mL 중')은 먼저 나온 제품 양 하나만 쓴다.
pub fn daily_strengths(strengths: &[Strength], dose: &Dose) -> Vec<Strength> {
    let mut chosen: Option<Vec<(f64, String)>> = None;
    let mut per = 0.0;
    let mut out: HashMap<String, Strength> = HashMap::new();
    for s in strengths {
        if chosen.is_none() {
            per = s
                .pers
                .iter()
                .find(|(_, u)| *u == dose.unit)
                .map(|(n, _)| *n)
                .unwrap_or(0.0);
            if per == 0.0 {
                continue;
            }
            chosen = Some(s.pers.clone());
        }
        if Some(&s.pers) != chosen.as_ref() || s.amount_mg.is_none() {
            continue;
        }
        let scale = dose.amount / per * dose.times;
        let mut as_mg = s.as_mg.map(|v| v * scale);
        let amount = s.amount_mg.unwrap() * scale;
        if let Some(old) = out.get(&s.name) {
            // 층마다 나눠 적은 정제(타이레놀8시간이알: 325 + 325)는 더한다
            let merged_as = match (old.as_mg, as_mg) {
                (Some(a), Some(b)) => Some(a + b),
                _ => None,
            };
            as_mg = merged_as;
            let merged = Strength {
                amount_mg: Some(old.amount_mg.unwrap_or(0.0) + amount),
                as_mg,
                ..s.clone()
            };
            out.insert(s.name.clone(), merged);
        } else {
            out.insert(
                s.name.clone(),
                Strength {
                    amount_mg: Some(amount),
                    as_mg,
                    ..s.clone()
                },
            );
        }
    }
    out.into_values().collect()
}

// ---------- 먹는 약·주사·바르는 약 ----------

static _EXTERNAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"점안|점이|점비|안연고|크림|연고|로션|패취|패치|플라스[타터]|카타플라스마|첩부|경피|스프레이|나잘|비액|분무|흡입|에어로솔|좌제|좌약|질정|질좌|질용|관장|샴푸|가글|외용|라카|피부|%",
    )
    .expect("정규식 오류")
});
static _PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^)]*\)").expect("정규식 오류"));
static _DIGIT_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d").expect("정규식 오류"));
static _INJECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"주사|시린지|프리믹스|바이알|앰플").expect("정규식 오류"));
static _FORM_EXTERNAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"겔|질").expect("정규식 오류"));
static _FORM_ORAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"정|캡슐|고형|액제|시럽|산제|과립|경구|필름|내용").expect("정규식 오류")
});

/// 제품명으로 본 먹는 법: 'oral'·'injection'·'external'.
pub fn route_of_product(name: &str) -> String {
    let bare = _squash(&_PAREN.replace_all(name, ""));
    if _EXTERNAL.is_match(&bare) {
        return "external".to_string();
    }
    let stem = _DIGIT_SPLIT.split(&bare).next().unwrap_or("");
    if _INJECTION.is_match(&bare) || stem.ends_with('주') {
        return "injection".to_string();
    }
    if stem.ends_with("겔") {
        "external".to_string()
    } else {
        "oral".to_string()
    }
}

/// DUR 제형 칸 → 먹는 법들. 비어 있으면 먹는 약 기준으로 본다.
fn _routes_of_form(form: &str) -> HashSet<String> {
    let mut routes = HashSet::new();
    for token in form.split('/').map(|t| t.trim()) {
        if token.is_empty() {
            continue;
        }
        if token.contains("주사") {
            routes.insert("injection".to_string());
        } else if _EXTERNAL.is_match(token) || _FORM_EXTERNAL.is_match(token) {
            routes.insert("external".to_string());
        } else if _FORM_ORAL.is_match(token) {
            routes.insert("oral".to_string());
        } else {
            routes.insert("external".to_string());
        }
    }
    if routes.is_empty() {
        routes.insert("oral".to_string());
    }
    routes
}

// 서방성 글자·약자. 영문 약자는 앞뒤가 ASCII 영숫자가 아닐 때만 본다 (원본 후방·전방탐색 대체).
static _SUSTAINED_KO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"서방|이알|오알|엑스알|씨알|에스알").expect("정규식 오류"));

/// 서방형 표시가 있는지. 영문 약자(SR·ER·XR·CR·OR·XL)는 앞뒤가 ASCII 영숫자가 아닐 때만 인정한다.
fn _sustained(text: &str) -> bool {
    if _SUSTAINED_KO.is_match(text) {
        return true;
    }
    let upper = text.to_uppercase();
    for token in ["SR", "ER", "XR", "CR", "OR", "XL"] {
        let mut start = 0;
        while let Some(pos) = upper[start..].find(token) {
            let i = start + pos;
            let before = upper[..i].chars().next_back();
            let after = upper[i + token.len()..].chars().next();
            let bounded = |ch: Option<char>| ch.is_none_or(|c: char| !c.is_ascii_alphanumeric());
            if bounded(before) && bounded(after) {
                return true;
            }
            start = i + 1;
        }
    }
    false
}

// ---------- 기준 ----------

/// DUR 성분정보 한 줄. parts는 (성분 이름, 하루 최대 mg), days는 최대 투여일수 (둘 중 하나만 있다).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Limit {
    pub ingredient: String,
    pub codes: HashSet<String>,
    pub size: usize,
    pub form: String,
    pub parts: Vec<(String, f64)>,
    pub days: i64,
    pub condition: String,
}

static _PART: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:\((?P<cond>[^)]*)\)\s*)?(?P<name>\D*?)\s*(?P<num>\d[\d,]*(?:\.\d+)?)\s*(?P<unit>마이크로그램|밀리그램|그램)$",
    )
    .expect("정규식 오류")
});

/// ''캅토프릴 100밀리그램/히드로클로로티아지드 50밀리그램' → ((이름, mg), …), 조건.
///
/// '비고 참고'·'1주 …'·아이.유처럼 하루 mg으로 읽을 수 없으면 None (지어내지 않는다).
pub fn parse_max_qty(ingredient: &str, text: &str) -> Option<(Vec<(String, f64)>, String)> {
    let mut parts = Vec::new();
    let mut condition = String::new();
    for piece in text.split('/') {
        // '디클로페낙나트륨 100밀리그램 또는 디클로페낙칼륨 100밀리그램': 큰 쪽 하나 (동점이면 앞엣것 — 원본 max와 같게)
        let mut choices = Vec::new();
        for alt in piece.split("또는") {
            choices.push(_PART.captures(alt.trim())?);
        }
        let mut best = &choices[0];
        for candidate in &choices[1..] {
            let a = to_mg(&candidate["num"], &candidate["unit"]).unwrap_or(0.0);
            let b = to_mg(&best["num"], &best["unit"]).unwrap_or(0.0);
            if a > b {
                best = candidate;
            }
        }
        let mg = to_mg(&best["num"], &best["unit"])?;
        if condition.is_empty() {
            condition = best
                .name("cond")
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
        }
        let name = best["name"].trim();
        parts.push((
            if name.is_empty() {
                ingredient.to_string()
            } else {
                name.to_string()
            },
            mg,
        ));
    }
    Some((parts, condition))
}

/// 이 기준이 이 성분의 것인지 (성분 코드가 같거나 기본 이름이 같으면).
fn _matches(s: &Strength, limit: &Limit) -> bool {
    (!s.code.is_empty() && limit.codes.contains(&s.code))
        || base_ingredient(&s.name) == base_ingredient(&limit.ingredient)
}

/// 이 기준이 이 제품의 것인지: 단일제 기준은 단일제, 복합제 기준은 성분 구성이 같은 복합제.
fn _applies(limit: &Limit, strengths: &[Strength]) -> bool {
    let names: HashSet<String> = strengths.iter().map(|s| base_ingredient(&s.name)).collect();
    if names.len() != limit.size || !strengths.iter().any(|s| _matches(s, limit)) {
        return false;
    }
    limit.size == 1 || strengths.iter().all(|s| limit.codes.contains(&s.code))
}

/// 제품과 먹는 법이 같은 기준만. 조건 없는 기준이 있으면 그것만, 서방정인지가 같은 기준이 있으면 그것만 남긴다.
fn _best(limits: &[Limit], product: &str) -> Vec<Limit> {
    let route = route_of_product(product);
    let mut found: Vec<Limit> = limits
        .iter()
        .filter(|x| _routes_of_form(&x.form).contains(&route))
        .cloned()
        .collect();
    if found.iter().any(|x| x.condition.is_empty()) {
        found.retain(|x| x.condition.is_empty());
    }
    let sustained = _sustained(&_PAREN.replace_all(product, ""));
    let same: Vec<Limit> = found
        .iter()
        .filter(|x| _sustained(&x.form) == sustained)
        .cloned()
        .collect();
    if same.is_empty() { found } else { same }
}

/// 기준이 적은 이름(염·무수물)으로 본 양과, 똑같이 견줄 수 있는지.
fn _amount_as(s: &Strength, name: &str) -> (f64, bool) {
    fn plain(x: &str) -> String {
        _squash(&_PAREN.replace_all(x, ""))
    }
    let (want, own) = (plain(name), plain(&s.name));
    if own == want {
        return (s.amount_mg.unwrap_or(0.0), true);
    }
    if let Some(as_mg) = s.as_mg {
        let as_name = plain(&s.as_name);
        static WATER: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(삼|이|일|반)?수화물$").expect("정규식 오류"));
        if as_name == want
            || (as_name.ends_with("무수물") && WATER.replace_all(&own, "").as_ref() == want)
        {
            return (as_mg, true);
        }
    }
    let min = [s.amount_mg, s.as_mg]
        .into_iter()
        .flatten()
        .fold(f64::INFINITY, f64::min);
    (if min.is_finite() { min } else { 0.0 }, false)
}

// ---------- 복용 기간 ----------

/// 내 약 한 건. key가 같으면 같은 제품. start가 None이면(날짜 없는 직접 등록) 늘 먹는 것으로 본다.
#[derive(Debug, Clone, PartialEq)]
pub struct MedUse {
    pub key: String,
    pub name: String,
    pub start: Option<NaiveDate>,
    pub days: i64,
    pub dose: Option<Dose>,
    pub strengths: Vec<Strength>,
}

impl MedUse {
    /// 처방 마지막 날.
    pub fn end(&self) -> Option<NaiveDate> {
        self.start.map(|s| s + Duration::days(self.days - 1))
    }

    /// 그 날 먹는 약인지.
    pub fn on(&self, day: &NaiveDate) -> bool {
        match self.start {
            None => true,
            Some(s) => self.end().map(|e| s <= *day && *day <= e).unwrap_or(false),
        }
    }

    /// 기간(first~last)에 걸치는 약인지.
    pub fn in_window(&self, first: &NaiveDate, last: &NaiveDate) -> bool {
        match self.start {
            None => true,
            Some(s) => self
                .end()
                .map(|e| s <= *last && e >= *first)
                .unwrap_or(false),
        }
    }
}

/// 같은 제품의 겹침 정리: 같은 날 받은 똑같은 약(가져오기·사진으로 두 번 등록)은 하나로,
/// 며칠 일찍 다시 받은 약은 앞 약 다음날부터 먹는 것으로 본다.
pub fn arrange(uses: &[MedUse]) -> Vec<MedUse> {
    let mut groups: HashMap<String, Vec<MedUse>> = HashMap::new();
    for u in uses {
        groups.entry(u.key.clone()).or_default().push(u.clone());
    }
    let mut out = Vec::new();
    for group in groups.values() {
        let mut kept: HashMap<Option<NaiveDate>, MedUse> = HashMap::new();
        for u in group {
            if let Some(old) = kept.get(&u.start) {
                let days = old.days.max(u.days);
                let dose = old.dose.clone().or(u.dose.clone());
                kept.insert(
                    u.start,
                    MedUse {
                        days,
                        dose,
                        ..u.clone()
                    },
                );
            } else {
                kept.insert(u.start, u.clone());
            }
        }
        if let Some(dateless) = kept.remove(&None) {
            out.push(dateless);
        }
        let mut starts: Vec<NaiveDate> = kept.keys().filter_map(|k| *k).collect();
        starts.sort();
        let mut previous: Option<MedUse> = None;
        for start in starts {
            let mut u = kept.remove(&Some(start)).unwrap();
            if let Some(prev) = &previous {
                let prev_end = prev.end().unwrap();
                let gap = (prev_end - u.start.unwrap()).num_days() + 1;
                if 0 < gap && gap <= EARLY_REFILL_DAYS {
                    u = MedUse {
                        start: Some(prev_end + Duration::days(1)),
                        ..u
                    };
                }
            }
            previous = Some(u.clone());
            out.push(u);
        }
    }
    out
}

/// 같은 날 먹은 약 묶음들 (처음 날, 마지막 날, uses의 번호들).
pub fn same_day_groups(
    uses: &[MedUse],
    first: &NaiveDate,
    last: &NaiveDate,
) -> Vec<(NaiveDate, NaiveDate, Vec<usize>)> {
    let mut spans: HashMap<Vec<usize>, Vec<NaiveDate>> = HashMap::new();
    let mut day = *first;
    while day <= *last {
        let members: Vec<usize> = uses
            .iter()
            .enumerate()
            .filter(|(_, u)| u.on(&day))
            .map(|(i, _)| i)
            .collect();
        if members.len() >= 2 {
            spans.entry(members).or_default().push(day);
        }
        day += Duration::days(1);
    }
    spans
        .into_iter()
        .map(|(m, days)| (*days.first().unwrap(), *days.last().unwrap(), m))
        .collect()
}

// ---------- 판정 ----------

/// 하루 최대 용량 초과 적중 한 건.
#[derive(Debug, Clone, PartialEq)]
pub struct DoseHit {
    pub ingredient: String,
    pub total_mg: f64,
    pub limit_mg: f64,
    pub condition: String,
    pub drugs: Vec<String>,
    pub first: NaiveDate,
    pub last: NaiveDate,
}

/// 최대 투여기간 초과 적중 한 건.
#[derive(Debug, Clone, PartialEq)]
pub struct PeriodHit {
    pub ingredient: String,
    pub days: i64,
    pub limit_days: i64,
    pub drugs: Vec<String>,
    pub first: NaiveDate,
    pub last: NaiveDate,
}

/// 하루 용량 판정 결과. unsure는 염 이름이 달라 넘었는지 정할 수 없는 약, covered는 견줄 기준이 있는 약의 key.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DoseResult {
    pub hits: Vec<DoseHit>,
    pub unsure: Vec<String>,
    pub covered: HashSet<String>,
}

/// 하루 합계와 기준 비교. 소수 계산 오차(0.1%)는 넘은 것으로 보지 않는다.
fn _verdict(total: f64, limit: f64, exact: bool) -> &'static str {
    if total <= limit * 1.001 {
        return "ok";
    }
    if exact || total > limit * _UNSURE_RATIO {
        "over"
    } else {
        "unsure"
    }
}

/// 하루에 먹은 양이 하루 최대 용량을 넘은 성분. 같은 성분이 든 약은 같은 날 먹은 것끼리 더한다.
pub fn find_over_dose(
    uses: &[MedUse],
    limits: &[Limit],
    first: &NaiveDate,
    last: &NaiveDate,
) -> DoseResult {
    let mut result = DoseResult::default();
    let daily: Vec<Vec<Strength>> = uses
        .iter()
        .map(|u| {
            u.dose
                .as_ref()
                .map(|d| daily_strengths(&u.strengths, d))
                .unwrap_or_default()
        })
        .collect();
    let mut singles: HashMap<String, Vec<Limit>> = HashMap::new();
    for x in limits {
        if !x.parts.is_empty() && x.size == 1 {
            singles
                .entry(base_ingredient(&x.ingredient))
                .or_default()
                .push(x.clone());
        }
    }

    for rows in singles.values() {
        // (약 번호, 그 약에 맞는 기준들)
        let mut members: Vec<(usize, Vec<Limit>)> = Vec::new();
        for (i, u) in uses.iter().enumerate() {
            if u.strengths.iter().any(|s| _matches(s, &rows[0])) {
                let best = _best(rows, &u.name);
                if !best.is_empty() {
                    result.covered.insert(u.key.clone());
                    members.push((i, best));
                }
            }
        }
        if members.is_empty() {
            continue;
        }
        let mut worst: Option<(f64, Limit, Vec<String>)> = None;
        let mut over_days: Vec<NaiveDate> = Vec::new();
        let mut day = *first;
        while day <= *last {
            let mut total = 0.0;
            let mut exact = true;
            let mut names: Vec<String> = Vec::new();
            let mut options: Vec<Limit> = Vec::new();
            for (i, best) in &members {
                if !uses[*i].on(&day) {
                    continue;
                }
                for s in &daily[*i] {
                    if !_matches(s, &rows[0]) {
                        continue;
                    }
                    let (amount, same) = _amount_as(s, &best[0].parts[0].0);
                    total += amount;
                    exact = exact && same;
                    options.extend(best.iter().cloned());
                    if !names.contains(&uses[*i].name) {
                        names.push(uses[*i].name.clone());
                    }
                }
            }
            if !options.is_empty() {
                // 제형마다 기준이 다르면 높은 쪽 (동점이면 앞엣것 — 원본 max와 같게)
                let mut top = &options[0];
                for candidate in &options[1..] {
                    if candidate.parts[0].1 > top.parts[0].1 {
                        top = candidate;
                    }
                }
                let top = top.clone();
                match _verdict(total, top.parts[0].1, exact) {
                    "over" => {
                        // 가장 많이 먹은 날들만 적는다 (날마다 양과 약이 달라 범위를 합치면 틀린 날이 섞임)
                        let is_new_worst =
                            worst.as_ref().map(|w| total > w.0 + 1e-6).unwrap_or(true);
                        if is_new_worst {
                            worst = Some((total, top, names.clone()));
                            over_days = Vec::new();
                        }
                        if total > worst.as_ref().unwrap().0 - 1e-6 {
                            over_days.push(day);
                        }
                    }
                    "unsure" => result.unsure.extend(names),
                    _ => {}
                }
            }
            day += Duration::days(1);
        }
        if let Some((total, top, names)) = worst {
            result.hits.push(DoseHit {
                ingredient: top.ingredient.clone(),
                total_mg: total,
                limit_mg: top.parts[0].1,
                condition: top.condition.clone(),
                drugs: names,
                first: *over_days.first().unwrap(),
                last: *over_days.last().unwrap(),
            });
        }
    }

    // 복합제는 그 제품만의 기준도 본다 (아세트아미노펜+트라마돌은 아세트아미노펜 2,600mg)
    let combos: Vec<&Limit> = limits
        .iter()
        .filter(|x| !x.parts.is_empty() && x.size > 1)
        .collect();
    for (i, u) in uses.iter().enumerate() {
        let candidates: Vec<Limit> = combos
            .iter()
            .filter(|x| _applies(x, &u.strengths))
            .map(|x| (*x).clone())
            .collect();
        let rows = _best(&candidates, &u.name);
        if rows.is_empty() || !u.in_window(first, last) {
            continue;
        }
        result.covered.insert(u.key.clone());
        for s in &daily[i] {
            let key = base_ingredient(&s.name);
            let mut caps: Vec<(f64, String, &Limit)> = Vec::new();
            for x in &rows {
                for (name, mg) in &x.parts {
                    if base_ingredient(name) == key {
                        caps.push((*mg, name.clone(), x));
                    }
                }
            }
            if caps.is_empty() {
                continue;
            }
            // 동점이면 앞엣것 (원본 max와 같게)
            let mut best_cap = &caps[0];
            for candidate in &caps[1..] {
                if candidate.0 > best_cap.0 {
                    best_cap = candidate;
                }
            }
            let (cap, name, row) = best_cap.clone();
            let (amount, same) = _amount_as(s, &name);
            match _verdict(amount, cap, same) {
                "unsure" => result.unsure.push(u.name.clone()),
                "over" => {
                    let already = result.hits.iter().any(|h| {
                        base_ingredient(&h.ingredient) == key && h.drugs.contains(&u.name)
                    });
                    if !already {
                        let begin = u.start.unwrap_or(*first).max(*first);
                        let end = u.end().unwrap_or(*last).min(*last);
                        result.hits.push(DoseHit {
                            ingredient: key,
                            total_mg: amount,
                            limit_mg: cap,
                            condition: row.condition.clone(),
                            drugs: vec![u.name.clone()],
                            first: begin,
                            last: end,
                        });
                    }
                }
                _ => {}
            }
        }
    }
    result.unsure = {
        let mut seen = HashSet::new();
        result
            .unsure
            .into_iter()
            .filter(|n| seen.insert(n.clone()))
            .collect()
    };
    result
}

/// 같은 성분을 쉬지 않고 이어 먹는 날이 최대 투여기간보다 긴 것 (first~last에 걸친 것만), 기준이 있는 약의 key.
///
/// 처방받은 마지막 날까지 센다. 날짜 없는 직접 등록은 며칠 먹었는지 몰라 판정하지 않는다.
pub fn find_long_use(
    uses: &[MedUse],
    limits: &[Limit],
    first: &NaiveDate,
    last: &NaiveDate,
) -> (Vec<PeriodHit>, HashSet<String>) {
    let mut groups: HashMap<String, Vec<(MedUse, i64)>> = HashMap::new();
    let mut covered: HashSet<String> = HashSet::new();
    for u in uses {
        let mut rows: HashMap<String, Vec<Limit>> = HashMap::new();
        for x in limits {
            if x.days > 0 && _applies(x, &u.strengths) {
                rows.entry(x.ingredient.clone())
                    .or_default()
                    .push(x.clone());
            }
        }
        for (ingredient, found) in &rows {
            let best = _best(found, &u.name);
            if best.is_empty() {
                continue;
            }
            covered.insert(u.key.clone());
            if u.start.is_some() {
                let cap = best.iter().map(|x| x.days).max().unwrap_or(0);
                groups
                    .entry(ingredient.clone())
                    .or_default()
                    .push((u.clone(), cap));
            }
        }
    }
    let mut hits = Vec::new();
    for (ingredient, members) in groups {
        let mut sorted = members;
        sorted.sort_by_key(|(u, _)| u.start);
        let mut runs: Vec<Vec<(MedUse, i64)>> = Vec::new();
        let mut end: Option<NaiveDate> = None;
        for (u, cap) in sorted {
            let start = u.start.unwrap();
            if end.map(|e| start > e + Duration::days(1)).unwrap_or(true) {
                runs.push(Vec::new());
                end = u.end();
            }
            end = Some(end.unwrap().max(u.end().unwrap()));
            runs.last_mut().unwrap().push((u, cap));
        }
        for run in runs {
            let begin = run[0].0.start.unwrap();
            let until = run.iter().map(|(u, _)| u.end().unwrap()).max().unwrap();
            let cap = run.iter().map(|(_, c)| *c).max().unwrap_or(0);
            let days = (until - begin).num_days() + 1;
            if days > cap && begin <= *last && until >= *first {
                let names: Vec<String> = {
                    let mut seen = HashSet::new();
                    run.iter()
                        .map(|(u, _)| u.name.clone())
                        .filter(|n| seen.insert(n.clone()))
                        .collect()
                };
                hits.push(PeriodHit {
                    ingredient: ingredient.clone(),
                    days,
                    limit_days: cap,
                    drugs: names,
                    first: begin,
                    last: until,
                });
            }
        }
    }
    (hits, covered)
}

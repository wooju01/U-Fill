//! 알약 사진에서 읽은 생김새와 식약처 낱알식별 정보를 견줘 일치도(0~100)를 매긴다.
//!
//! 점수: 각인 60, 모양 15, 색 15, 분할선 5, 제형 5.
//! Qwen2.5-VL 실측(알약 3장): 영어 각인·색은 맞고 분할선·캡슐 종류는 3장 다 틀려 분할선·제형은 작게 둔다.
//! 각인을 읽었으면 모양·색은 점수에만 넣고, 각인이 없을 때만 모양·색으로 걸러 후보를 줄인다.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::repositories::drugs::nfkc_fold;

/// 항목별 배점.
pub static WEIGHTS: &[(&str, f64)] = &[
    ("각인", 60.0),
    ("모양", 15.0),
    ("색", 15.0),
    ("분할선", 5.0),
    ("제형", 5.0),
];
/// 이 점수보다 낮고 마지막으로 받은 지 오래됐으면 낱알식별 데이터를 다시 받는다.
pub const REFRESH_SCORE: i64 = 60;
/// 가장 잘 맞는 약도 이 점수보다 낮으면 화면에 '맞는 약을 못 찾았을 수 있어요'.
pub const LOW_SCORE: i64 = 60;
/// 다시 받는 기준이 되는 날수.
pub const REFRESH_DAYS: f64 = 7.0;
// 각인이 이만큼 닮았으면 '맞음', 이보다 낮으면 '다름'
/// 각인 '맞음' 기준.
pub const IMPRINT_MATCH: f64 = 0.8;
/// 각인 '다름' 기준.
pub const IMPRINT_DIFFERENT: f64 = 0.5;

// 식약처 각인 칸에 섞여 오는 표시 ('V분할선T', '마크분할선C8', 'TONEX-F 마크', 'Λ')
static _MARK_WORDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"마크|분할선").expect("정규식 오류"));
static _NOT_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^0-9A-Z가-힣]").expect("정규식 오류"));
// 색 칸의 꾸밈 말 ('초록, 투명', '파랑, 옅은') — 색 비교에서 뺀다
static _COLOR_EXTRA: &[&str] = &["투명", "옅은", "진한", ""];

/// 식약처 모양 값들.
pub static SHAPES: &[&str] = &[
    "원형",
    "타원형",
    "장방형",
    "반원형",
    "삼각형",
    "사각형",
    "마름모형",
    "오각형",
    "육각형",
    "팔각형",
    "기타",
];
/// 식약처 색 값들.
pub static COLORS: &[&str] = &[
    "하양", "노랑", "주황", "분홍", "빨강", "갈색", "연두", "초록", "청록", "파랑", "남색", "자주",
    "보라", "회색", "검정", "투명",
];
/// 분할선 값들.
pub static LINES: &[&str] = &["없음", "-", "+"];
/// 제형 값들.
pub static FORMS: &[&str] = &["정제", "경질캡슐", "연질캡슐"];

// AI(Qwen2.5-VL)가 고르는 영어 값 → 식약처 낱알식별 정보의 한국어 이름.
// 실측(알약 3장): 한국어 값에서 고르게 하면 3장 다 '정제'를 고르고 동그란 약에 '오각형'을 골랐고,
// 영어 값에서 고르면 제형·모양·색이 맞았다 (각인은 같음). 한국어로 바꾸는 건 이 표대로 코드가 한다.
/// AI가 고르는 영어 모양 값 → 식약처 한국어 이름.
pub static EN_SHAPES: &[(&str, &str)] = &[
    ("round", "원형"),
    ("oval", "타원형"),
    ("oblong", "장방형"),
    ("semicircle", "반원형"),
    ("triangle", "삼각형"),
    ("square", "사각형"),
    ("diamond", "마름모형"),
    ("pentagon", "오각형"),
    ("hexagon", "육각형"),
    ("octagon", "팔각형"),
    ("other", "기타"),
];
/// AI가 고르는 영어 색 값 → 식약처 한국어 이름.
pub static EN_COLORS: &[(&str, &str)] = &[
    ("white", "하양"),
    ("yellow", "노랑"),
    ("orange", "주황"),
    ("pink", "분홍"),
    ("red", "빨강"),
    ("brown", "갈색"),
    ("light green", "연두"),
    ("green", "초록"),
    ("teal", "청록"),
    ("blue", "파랑"),
    ("navy", "남색"),
    ("magenta", "자주"),
    ("purple", "보라"),
    ("gray", "회색"),
    ("black", "검정"),
    ("transparent", "투명"),
];
/// AI가 고르는 영어 제형 값 → 식약처 한국어 이름.
pub static EN_FORMS: &[(&str, &str)] = &[
    ("tablet", "정제"),
    ("hard capsule", "경질캡슐"),
    ("soft capsule", "연질캡슐"),
];
/// AI가 고르는 영어 분할선 값 → 식약처 한국어 이름.
pub static EN_LINES: &[(&str, &str)] = &[("none", "없음"), ("single", "-"), ("cross", "+")];

/// 각인을 비교용으로 다듬는다: NFKC, 대문자, '마크'·'분할선' 표시와 글자·숫자 아닌 것은 뺀다.
pub fn imprint_key(text: &str) -> String {
    let upper = nfkc_fold(text).to_uppercase();
    let no_mark = _MARK_WORDS.replace_all(&upper, "");
    _NOT_KEY.replace_all(&no_mark, "").to_string()
}

static _COLOR_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[,/·]").expect("정규식 오류"));

/// ''초록, 투명' → {'초록'}'.
pub fn color_set(text: &str) -> HashSet<String> {
    _COLOR_SPLIT
        .split(text)
        .map(|c| c.trim().to_string())
        .filter(|c| !_COLOR_EXTRA.contains(&c.as_str()))
        .collect()
}

/// 식약처 제형 이름 → 정제·경질캡슐·연질캡슐·캡슐 (모르면 빈 글).
pub fn form_kind(form_name: &str) -> String {
    let f = form_name;
    if f.contains("연질캡슐") {
        return "연질캡슐".to_string();
    }
    if f.contains("경질캡슐") {
        return "경질캡슐".to_string();
    }
    if f.contains("캡슐") || f.contains("스팬슐") {
        return "캡슐".to_string();
    }
    if f.contains("정") {
        return "정제".to_string();
    }
    String::new()
}

/// 분할선: '-'·'+'만 남기고 나머지('없음'·빈 글)는 빈 글.
pub fn line_value(text: &str) -> String {
    let t = text.trim();
    if t == "-" || t == "+" {
        t.to_string()
    } else {
        String::new()
    }
}

// difflib.SequenceMatcher와 같은 겹치는 덩어리 찾기 (짧은 각인이라 자동 정크를 쓰지 않는 범위와 같다).
/// difflib 이식이라 인덱스로 돈다.
#[allow(clippy::needless_range_loop)]
fn _find_longest_match(
    a: &[char],
    b: &[char],
    b2j: &std::collections::HashMap<char, Vec<usize>>,
    alo: usize,
    ahi: usize,
    blo: usize,
    bhi: usize,
) -> (usize, usize, usize) {
    let mut besti = alo;
    let mut bestj = blo;
    let mut bestsize = 0;
    let mut j2len: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for i in alo..ahi {
        let mut newj2len: std::collections::HashMap<usize, usize> =
            std::collections::HashMap::new();
        if let Some(js) = b2j.get(&a[i]) {
            for &j in js {
                if j < blo {
                    continue;
                }
                if j >= bhi {
                    break;
                }
                let k = j2len.get(&(j.wrapping_sub(1))).copied().unwrap_or(0) + 1;
                newj2len.insert(j, k);
                if k > bestsize {
                    // 파이썬 `i-k+1`과 같다. 중간값이 음수가 될 수 있으니 `i+1-k` 순서로 뺀다.
                    besti = i + 1 - k;
                    bestj = j + 1 - k;
                    bestsize = k;
                }
            }
        }
        j2len = newj2len;
    }
    while besti > alo && bestj > blo && a[besti - 1] == b[bestj - 1] {
        besti -= 1;
        bestj -= 1;
        bestsize += 1;
    }
    while besti + bestsize < ahi
        && bestj + bestsize < bhi
        && a[besti + bestsize] == b[bestj + bestsize]
    {
        bestsize += 1;
    }
    (besti, bestj, bestsize)
}

fn _matching_blocks(a: &[char], b: &[char]) -> Vec<(usize, usize, usize)> {
    let mut b2j: std::collections::HashMap<char, Vec<usize>> = std::collections::HashMap::new();
    for (j, &ch) in b.iter().enumerate() {
        b2j.entry(ch).or_default().push(j);
    }
    let mut queue = vec![(0, a.len(), 0, b.len())];
    let mut matches = Vec::new();
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = _find_longest_match(a, b, &b2j, alo, ahi, blo, bhi);
        if k > 0 {
            matches.push((i, j, k));
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    matches.sort();
    matches.push((a.len(), b.len(), 0));
    // 겹치지 않게 다듬는다 (원본과 같은 마무리).
    let mut non_adjacent: Vec<(usize, usize, usize)> = Vec::new();
    let (mut i1, mut j1, mut k1) = (0, 0, 0);
    for (i2, j2, k2) in matches {
        if i1 + k1 > i2 || j1 + k1 > j2 {
            continue;
        }
        non_adjacent.push((i1, j1, k1));
        (i1, j1, k1) = (i2, j2, k2);
    }
    non_adjacent.push((i1, j1, k1));
    non_adjacent
        .into_iter()
        .filter(|&(_, _, k)| k > 0)
        .collect()
}

// 부분 일치 (사용자 결정 2026-12-28, 약 봉투 이름 찾기의 '잘 읽은 부분이 들어간 약이 3개 이하' 규칙과 같은 생각):
// 사진에서 읽은 각인(2글자 이상)이 식약처 각인에 그대로 들어 있고, 그 글자가 들어간 약이 DB 전체에 3개 이하면
// 각인이 맞은 것으로 본다. 그 글자가 드물수록 높게(1개 0.9 · 2개 0.85 · 3개 0.8, 모두 '각인 맞음' 0.8 이상),
// 글자가 똑같은 약(1.0)보다는 낮게. 흔한 글자와 한 글자는 지금처럼 글자 비교만.
pub const PART_MIN: usize = 2;
/// 부분 일치로 보는 약 수 상한 (이하일 때만).
pub const PART_MATCH_LIMIT: i64 = 3;
/// 들어간 약 수 → 부분 일치 점수.
pub static PART_SCORES: &[(i64, f64)] = &[(1, 0.9), (2, 0.85), (3, 0.8)];
// 읽은 각인이 어느 약에도 들어 있지 않으면(글자를 틀리게 읽음) 앞·뒤 한 글자를 뺀 글자로 한 번 더 본다.
// 한 글자를 버린 만큼 덜 확실해 점수에서 0.05를 뺀다.
pub const VARIANT_PENALTY: f64 = 0.05;

/// 읽은 각인이 들어간 약 수 → 부분 일치 점수 (없거나 3개 넘으면 0).
pub fn part_score(count: i64) -> f64 {
    PART_SCORES
        .iter()
        .find(|(n, _)| *n == count)
        .map(|(_, s)| *s)
        .unwrap_or(0.0)
}

/// 앞·뒤 한 글자를 뺀 각인 ('풀넥신' → '넥신', '풀넥'). 2글자보다 짧으면 뺀다.
pub fn variants(key: &str) -> Vec<String> {
    let chars: Vec<char> = key.chars().collect();
    let mut out = Vec::new();
    if chars.len() >= 1 {
        for v in [
            chars[1..].iter().collect::<String>(),
            chars[..chars.len().saturating_sub(1)]
                .iter()
                .collect::<String>(),
        ] {
            if v.chars().count() >= PART_MIN && !out.contains(&v) {
                out.push(v);
            }
        }
    }
    out
}

/// 읽은 각인 → [(드문 부분 글자, 점수)]. 서비스가 DB에서 세어 넘긴다.
pub type RareParts = std::collections::HashMap<String, Vec<(String, f64)>>;

/// 다듬은 각인 두 개의 닮은 정도. `rare`(읽은 각인 → [(드문 부분 글자, 점수)])의 글자가
/// 식약처 각인에 들어 있으면 그 점수까지 올린다.
pub fn imprint_similarity(read: &str, side: &str, rare: Option<&RareParts>) -> f64 {
    let mut s = similarity(read, side);
    if let Some(rare) = rare {
        if !read.is_empty() && !side.is_empty() && read != side {
            if let Some(parts) = rare.get(read) {
                for (part, score) in parts {
                    if side.contains(part.as_str()) {
                        s = s.max(*score);
                    }
                }
            }
        }
    }
    s
}

/// 다듬은 각인 두 개의 닮은 정도 (0~1). 둘 다 없으면 1, 한쪽만 없으면 0.
pub fn similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let matched: usize = _matching_blocks(&ac, &bc).iter().map(|&(_, _, k)| k).sum();
    2.0 * matched as f64 / (ac.len() + bc.len()) as f64
}

/// 파이썬 round()와 같은 반올림 (딱 절반은 짝수 쪽으로).
fn _py_round(x: f64) -> i64 {
    let f = x.floor();
    let d = x - f;
    if d < 0.5 {
        f as i64
    } else if d > 0.5 {
        f as i64 + 1
    } else if (f as i64) % 2 == 0 {
        f as i64
    } else {
        f as i64 + 1
    }
}

/// 사진 한 장에서 읽은 생김새.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    pub imprint: String,
    pub shape: String,
    pub color: String,
    pub line: String,
    pub form: String,
}

/// 견줄 식약처 낱알식별 정보.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pill {
    pub print_front: String,
    pub print_back: String,
    pub drug_shape: String,
    pub color_front: String,
    pub color_back: String,
    pub line_front: String,
    pub line_back: String,
    pub form_name: String,
}

/// 일치도와 맞은 칸·다른 칸.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub score: i64,
    pub matched: Vec<String>,
    pub different: Vec<String>,
}

// 캡슐끼리 같은 모양으로 보는 모양들. 식약처 자료(실측): 경질캡슐은 장방형 3,208개, 연질캡슐은 타원형 1,211개·장방형 397개.
// AI(Qwen2.5-VL)는 캡슐 종류(경질·연질)를 자주 틀리고(실측: 연질캡슐 MXD를 경질로) 타원형·장방형도 헷갈려서,
// 사진이 캡슐이고 식약처 약도 캡슐이면 이 둘은 같은 모양으로 본다.
// 예전엔 AI가 경질캡슐이라 하면 모양을 장방형으로 덮어써서, 연질캡슐을 경질로 읽으면 모양·제형이 둘 다 틀렸음
/// 캡슐끼리 같은 모양으로 보는 모양들.
pub static CAPSULE_SHAPES: &[&str] = &["타원형", "장방형"];

/// 캡슐인지 (제형 글자에 '캡슐'이 있으면).
pub fn is_capsule(form: &str) -> bool {
    form.contains("캡슐")
}

/// 후보를 모양으로 거를 때 같은 모양으로 볼 모양들 (캡슐이면 타원형·장방형 둘 다).
pub fn shape_group(shape: &str, form: &str) -> HashSet<String> {
    if shape.is_empty() {
        return HashSet::new();
    }
    if is_capsule(form) && CAPSULE_SHAPES.contains(&shape) {
        return CAPSULE_SHAPES.iter().map(|s| (*s).to_string()).collect();
    }
    [shape.to_string()].into_iter().collect()
}

/// 같은 모양인지 (캡슐끼리는 타원형·장방형을 가리지 않는다).
pub fn same_shape(shape: &str, form: &str, pill_shape: &str, pill_form_name: &str) -> bool {
    if shape == pill_shape {
        return true;
    }
    is_capsule(form)
        && is_capsule(&form_kind(pill_form_name))
        && [shape, pill_shape]
            .iter()
            .all(|s| CAPSULE_SHAPES.contains(s))
}

/// 정제끼리 타원형·장방형이면 '비슷한 모양'(모양 점수 절반). AI가 길쭉한 정제를 둘 중 아무거나로 읽어서
/// (실측: 식약처 '장방형'인 낙센에프정을 '타원형'으로 읽어 85점, 사용자 결정 2026-12-22).
pub fn near_shape(shape: &str, form: &str, pill_shape: &str, pill_form_name: &str) -> bool {
    !is_capsule(form)
        && !is_capsule(&form_kind(pill_form_name))
        && shape != pill_shape
        && [shape, pill_shape]
            .iter()
            .all(|s| CAPSULE_SHAPES.contains(s))
}

/// 사진에서 각인을 읽었는지 (앞면·뒷면 중 하나라도).
pub fn has_imprint(front: &Look, back: Option<&Look>) -> bool {
    !imprint_key(&front.imprint).is_empty()
        || back
            .map(|b| !imprint_key(&b.imprint).is_empty())
            .unwrap_or(false)
}

/// 사진은 앞면·뒷면이 바뀌어 찍혔을 수 있어 두 방향 중 더 닮은 쪽을 쓴다.
fn _imprint_score(front: &Look, back: Option<&Look>, pill: &Pill, rare: Option<&RareParts>) -> f64 {
    let pf = imprint_key(&front.imprint);
    let cf = imprint_key(&pill.print_front);
    let cb = imprint_key(&pill.print_back);
    match back {
        None => {
            // 한 면만 찍었으면 식약처의 앞면·뒷면 중 더 닮은 쪽 (한쪽 면에만 각인이 있는 약은 빈 면과 견주지 않는다)
            if pf.is_empty() {
                if cf.is_empty() && cb.is_empty() {
                    1.0
                } else {
                    0.0
                }
            } else {
                let s = if cf.is_empty() {
                    0.0
                } else {
                    imprint_similarity(&pf, &cf, rare)
                };
                let t = if cb.is_empty() {
                    0.0
                } else {
                    imprint_similarity(&pf, &cb, rare)
                };
                s.max(t)
            }
        }
        Some(b) => {
            let pb = imprint_key(&b.imprint);
            let same =
                (imprint_similarity(&pf, &cf, rare) + imprint_similarity(&pb, &cb, rare)) / 2.0;
            let flipped =
                (imprint_similarity(&pf, &cb, rare) + imprint_similarity(&pb, &cf, rare)) / 2.0;
            same.max(flipped)
        }
    }
}

/// 일치도와 맞은 칸·다른 칸. 사진에서 못 읽은 칸(빈 글)은 점수도 주지 않고 '다름'에도 넣지 않는다.
/// 예전 1단계 응답(`PillIdentifyResponse`)이 쓰는 자리라 `rare` 없이 부른다.
pub fn score_pill(front: &Look, back: Option<&Look>, pill: &Pill) -> Match {
    score_pill_with_rare(front, back, pill, None)
}

/// 일치도와 맞은 칸·다른 칸. `rare`(읽은 각인 → [(드문 부분 글자, 점수)])가 있으면 부분 일치까지 본다.
/// 3단계 약 찾기(`services::pill_photo::search`)가 쓰는 자리다.
pub fn score_pill_with_rare(
    front: &Look,
    back: Option<&Look>,
    pill: &Pill,
    rare: Option<&RareParts>,
) -> Match {
    let mut total = 0.0;
    let mut matched: Vec<String> = Vec::new();
    let mut different: Vec<String> = Vec::new();

    // 사진에서 각인을 못 읽었으면 각인 점수는 매기지 않는다 — 각인이 있는데 AI가 못 읽었을 수 있다.
    // 그래서 최고 40점.
    if has_imprint(front, back) {
        let imp = _imprint_score(front, back, pill, rare);
        total += WEIGHTS[0].1 * imp;
        if imp >= IMPRINT_MATCH {
            matched.push("각인".to_string());
        } else if imp < IMPRINT_DIFFERENT {
            different.push("각인".to_string());
        }
    }

    let looks: Vec<&Look> = match back {
        Some(b) => vec![front, b],
        None => vec![front],
    };
    let form = looks
        .iter()
        .find(|lk| !lk.form.is_empty())
        .map(|lk| lk.form.as_str())
        .unwrap_or("");
    let shape = looks
        .iter()
        .find(|lk| !lk.shape.is_empty())
        .map(|lk| lk.shape.as_str())
        .unwrap_or("");
    if !shape.is_empty() {
        if same_shape(shape, form, &pill.drug_shape, &pill.form_name) {
            total += WEIGHTS[1].1;
            matched.push("모양".to_string());
        } else if near_shape(shape, form, &pill.drug_shape, &pill.form_name) {
            total += WEIGHTS[1].1 / 2.0;
        } else {
            different.push("모양".to_string());
        }
    }

    let photo_colors: HashSet<String> = looks.iter().flat_map(|lk| color_set(&lk.color)).collect();
    if !photo_colors.is_empty() {
        let mut pill_colors = color_set(&pill.color_front);
        pill_colors.extend(color_set(&pill.color_back));
        let hit: HashSet<String> = photo_colors.intersection(&pill_colors).cloned().collect();
        if hit == photo_colors {
            total += WEIGHTS[2].1;
            matched.push("색".to_string());
        } else if !hit.is_empty() {
            total += WEIGHTS[2].1 / 2.0;
        } else {
            different.push("색".to_string());
        }
    }

    // 빈 글만 미리 뺀다. `'없음'` → 빈 글은 집합에 남긴다 (Python과 같음).
    let photo_lines: HashSet<String> = looks
        .iter()
        .filter(|lk| !lk.line.is_empty())
        .map(|lk| line_value(&lk.line))
        .collect();
    if !photo_lines.is_empty() {
        let pill_lines: HashSet<String> =
            [line_value(&pill.line_front), line_value(&pill.line_back)]
                .into_iter()
                .collect();
        if photo_lines.is_subset(&pill_lines) {
            total += WEIGHTS[3].1;
            matched.push("분할선".to_string());
        } else {
            different.push("분할선".to_string());
        }
    }

    let kind = form_kind(&pill.form_name);
    if !form.is_empty() && !kind.is_empty() {
        // 캡슐끼리는 경질·연질을 가리지 않는다 — AI가 캡슐 종류를 자주 틀림 (위 CAPSULE_SHAPES 설명)
        if form == kind || (is_capsule(&kind) && is_capsule(form)) {
            total += WEIGHTS[4].1;
            matched.push("제형".to_string());
        } else {
            different.push("제형".to_string());
        }
    }

    Match {
        score: _py_round(total),
        matched,
        different,
    }
}

/// 가장 잘 맞는 약의 점수가 60 미만이고(후보가 없으면 0점) 마지막으로 받은 지 7일이 넘었거나 받은 적이 없으면 다시 받는다.
///
/// 각인을 못 읽은 사진은 최고 40점이라 늘 60 미만이므로, 자료가 하나도 없을 때(days None)만 받는다.
/// 예전 1단계 응답(`PillIdentifyResponse`)이 쓰는 자리라 둔다.
pub fn needs_refresh(
    top_score: Option<i64>,
    days_since_refresh: Option<f64>,
    imprint_read: bool,
) -> bool {
    if !imprint_read {
        return days_since_refresh.is_none();
    }
    if top_score.unwrap_or(0) >= REFRESH_SCORE {
        return false;
    }
    days_since_refresh.is_none() || days_since_refresh.unwrap_or(0.0) > REFRESH_DAYS
}

/// 마지막으로 전체를 받은 지 7일이 넘었거나 받은 적이 없으면 다시 받는다 (점수와 상관없이).
/// 3단계 약 찾기(`services::pill_photo::search`)가 쓰는 자리다.
pub fn needs_refresh_days(days_since_refresh: Option<f64>) -> bool {
    days_since_refresh.is_none_or(|days| days > REFRESH_DAYS)
}

// ─── 사진 밝기 (실측 2026-12-21: 일부러 어둡게 만든 알약 7조각) ───
// 자른 사진의 '가장 밝은 부분'(밝기 상위 5% 값, 0~255)으로 판정한다. 알약이 아니라 사진 전체를 보므로 검은 알약도
// 배경 덕에 어둡다고 잘못 보지 않는다. 원본 199~233, 빛 25% 105~124, 8% 63~73, 2.5% 37~43.
// 빛 25%는 밝기를 올려도 차이가 없었고, 8%는 올리면 색·모양이 나아졌고, 2.5%는 올려도 각인을 틀리게 읽었다('125' → 'K251').
/// 이 이상이면 그대로 둔다.
pub const LIGHT_OK: f64 = 90.0;
/// 이보다 어두우면 다시 찍기 안내.
pub const LIGHT_MIN: f64 = 50.0;
/// 밝기를 올릴 때 알약 바깥(배경) 밝기를 이만큼으로.
pub const LIGHT_TARGET: f64 = 110.0;
/// 빛을 최대 몇 배까지 (선형 빛 기준).
pub const LIGHT_MAX_GAIN: f64 = 8.0;

/// ('ok' | 'brighten' | 'too_dark', 빛 배수). 대비·회전·키우기·반사광 보정은 하지 않는다 — 각인을 더 틀리게 읽음(실측).
pub fn light_plan(bright95: f64, edge_median: f64) -> (&'static str, f64) {
    if bright95 >= LIGHT_OK {
        return ("ok", 1.0);
    }
    if bright95 < LIGHT_MIN {
        return ("too_dark", 1.0);
    }
    let gain = (LIGHT_TARGET / edge_median.max(1.0)).powf(2.2);
    ("brighten", gain.min(LIGHT_MAX_GAIN).max(1.0))
}

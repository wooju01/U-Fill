//! 채팅 질문이 약국·병원 '찾기'인지 가려낸다 ('내 주변 약국 알려줘', '강남역 근처 병원 어디 있어?').
//!
//! `backend/app/rules/place_request.py`를 그대로 옮긴다.
//!
//! AI를 부르지 않고 지도로 바로 답하는 질문이라 좁게 잡는다: 아는 말을 하나씩 지우고
//! 모르는 말이 남으면 `None`을 돌려준다.
//!
//! REGEX-NOTE: `regex`는 전후방탐색을 못 써서 원본의 가드(`(?![가-힣])` 등)는 매치 뒤에
//! 이웃 글자를 직접 보고 가린다. 엔진 전진(가드 실패 시 시작점을 한 글자 뒤로)도 따라서 한다.
//! - 조사 붙임(`_PARTICLE` 상당): 탐욕 매치 뒤 한 번만 가드한다. 탐욕 선택이 가드에 걸리면
//!   짧은 선택은 한글 한가운데서 끝나 가드에 못 붙으므로(조사가 전부 한글이어서)
//!   파이썬 백트래킹과 결과가 같다.
//! - 붙여 쓴 물음(`_GLUED_ASK` 상당)의 앞보기(좀·알려·보여·…·지도)도 마찬가지다:
//!   앞보기 낱말의 첫 글자가 조사 글자와 안 겹쳐 짧은 선택이 붙을 자리가 없다.
//! - `어디` 갈래는 `(에\s*)?` 유무 × 끝말 8가지를 파이썬 백트래킹 순서대로 훑는다
//!   ('약국 어디에요?'가 탐욕 한 번에는 안 걸려서).
//! - `_ME`의 선택 셋(앞 조사·근처·뒤 조사)도 같은 순서로 훑는다.
//!
//! 동등성은 `tests/place_map.rs`의 파이썬 계약 케이스 68개 + 증상·진료과목으로 확인한다.

use std::sync::LazyLock;

use regex::Regex;

use crate::rules::symptoms::SYMPTOMS;

/// 약국·병원 찾기 요청. `kinds`는 "pharmacy"·"hospital", `place`는 찾을 장소 이름(비면 내 위치).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceRequest {
    pub kinds: Vec<String>,
    pub place: String,
    /// 아프다는 말이 함께 있음 (급하면 119 안내를 붙인다).
    pub symptom: bool,
    /// 진료과목을 말함 (지도는 진료과목으로 고르지 못한다).
    pub department: bool,
}

fn is_hangul(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

/// `idx`(바이트) 바로 앞 글자.
fn char_before(text: &str, idx: usize) -> Option<char> {
    text[..idx].chars().next_back()
}

/// `idx`(바이트) 바로 뒤 글자.
fn char_after(text: &str, idx: usize) -> Option<char> {
    text[idx..].chars().next()
}

/// `idx` 다음 글자 경계 (엔진 전진용).
fn next_boundary(text: &str, idx: usize) -> usize {
    let mut i = idx + 1;
    while i < text.len() && !text.is_char_boundary(i) {
        i += 1;
    }
    i.min(text.len())
}

/// 뒤에 한글이 없는지 (`(?![가-힣])` 자리).
fn guard_not_hangul_after(text: &str, end: usize) -> bool {
    char_after(text, end).is_none_or(|c| !is_hangul(c))
}

/// 앞에 한글이 없는지 (`(?<![가-힣])` 자리).
fn guard_not_hangul_before(text: &str, start: usize) -> bool {
    char_before(text, start).is_none_or(|c| !is_hangul(c))
}

/// 가드를 만족하는 매치를 왼쪽부터 찾는다. 가드에 걸리면 시작점을 한 글자 뒤로 하고 계속한다.
fn guarded_find_iter<F>(re: &Regex, text: &str, mut guard: F) -> Vec<(usize, usize)>
where
    F: FnMut(&str, usize, usize) -> bool,
{
    let mut out = Vec::new();
    let mut pos = 0;
    while pos <= text.len() {
        let Some(m) = re.find_at(text, pos) else {
            break;
        };
        if guard(text, m.start(), m.end()) {
            out.push((m.start(), m.end()));
            pos = if m.end() > m.start() {
                m.end()
            } else {
                next_boundary(text, m.start())
            };
        } else {
            pos = next_boundary(text, m.start());
        }
        if pos > text.len() {
            break;
        }
    }
    out
}

/// 매치 구간들을 `replacement`로 바꾼다 (원본 기준, 겹치지 않음).
fn replace_ranges(text: &str, ranges: &[(usize, usize)], replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    for &(s, e) in ranges {
        out.push_str(&text[pos..s]);
        out.push_str(replacement);
        pos = e;
    }
    out.push_str(&text[pos..]);
    out
}

// 자료에 없거나 지도로 답하면 안 되는 것.
static _OTHER_PLACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"동물|응급실|보건소|수의").unwrap());

const _DEPARTMENT_SRC: &str = "소아청소년과|소아과|산부인과|이비인후과|정형외과|신경외과|성형외과|피부과|비뇨의학과|비뇨기과|정신건강의학과|정신과|가정의학과|신경과|내과|외과|안과|치과|한의원";
static _DEPARTMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(_DEPARTMENT_SRC).unwrap());

const _NEAR_WORD_SRC: &str = r"(?:근처|주변|주위|인근|부근|가까이|근방)";
// 종류 낱말에 붙여 쓴 말 ('병원알려줘', '약국이랑병원') — 띄어 쓴 것과 똑같이 읽는다.
const _KIND_WORD_SRC: &str = "소아청소년과|소아과|산부인과|이비인후과|정형외과|신경외과|성형외과|피부과|비뇨의학과|비뇨기과|정신건강의학과|정신과|가정의학과|신경과|내과|외과|안과|치과|한의원|약국|병원|의원";

/// 조사 붙임 (탐욕 매치 + 뒤 한글 가드).
const _PARTICLE_TAIL: &str = r"(?:들)?(?:이랑|하고|이나|이|가|을|를|은|는|도|과|와|랑|의)?";
static _PHARMACY_CORE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"약국{_PARTICLE_TAIL}")).unwrap());
static _HOSPITAL_CORE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"(?:{_DEPARTMENT_SRC}|병원|의원){_PARTICLE_TAIL}")).unwrap()
});

/// 문장부호 뭉치 → 공백.
static _PUNCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[?!.,~…'"“”‘’()]+"#).unwrap());

/// '붙여 쓴 강남역근처약국도 읽게 띄운다' 앞보기: 뒤에 종류 낱말.
fn _kind_ahead(text: &str, pos: usize) -> bool {
    static _KIND_HEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"^(?:{_KIND_WORD_SRC})")).unwrap());
    _KIND_HEAD.is_match(&text[pos..])
}

static _NEAR_SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"({_NEAR_WORD_SRC}|가까운)")).unwrap());

/// `붙은_종류 + 조사` 뒤에 종류 낱말이 오는 자리 (`_GLUED_KINDS`).
fn _glued_kinds_at(text: &str, pos: usize) -> Option<usize> {
    static _CORE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"(?:{_KIND_WORD_SRC})(?:이랑|하고|이나|과|와|랑)")).unwrap()
    });
    let m = _CORE.find_at(text, pos)?;
    if m.start() != pos || !_kind_ahead(text, m.end()) {
        return None;
    }
    Some(m.end())
}

/// `붙은_종류 + 조사?` 뒤에 묻는 말이 오는 자리 (`_GLUED_ASK`).
fn _glued_ask_at(text: &str, pos: usize) -> Option<usize> {
    static _CORE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?:{_KIND_WORD_SRC})(?:들)?(?:이랑|하고|이나|이|을|은|도)?"
        ))
        .unwrap()
    });
    static _ASK_HEAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:좀|알려|보여|찾아|추천|어디|있어|있나|있니|있을까|위치|지도)").unwrap()
    });
    let m = _CORE.find_at(text, pos)?;
    if m.start() != pos || !_ASK_HEAD.is_match(&text[m.end()..]) {
        return None;
    }
    Some(m.end())
}

/// '좀알려' 앞의 좀 (`_GLUED_PLEASE`).
fn _glued_please_at(text: &str, pos: usize) -> Option<usize> {
    static _HEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:알려|보여|찾아|추천)").unwrap());
    if !text[pos..].starts_with("좀") || !guard_not_hangul_before(text, pos) {
        return None;
    }
    let end = pos + "좀".len();
    if !_HEAD.is_match(&text[end..]) {
        return None;
    }
    Some(end)
}

/// 위치 찾기에서 `시작점 → 끝점` 규칙을 왼쪽부터 전부 찾아 공백으로 띄운다.
fn _space_split<F>(text: &str, mut at: F) -> String
where
    F: FnMut(&str, usize) -> Option<usize>,
{
    let mut out = String::with_capacity(text.len() + 8);
    let mut pos = 0;
    while pos < text.len() {
        if let Some(end) = at(text, pos) {
            out.push_str(&text[pos..end]);
            out.push(' ');
            pos = end;
        } else {
            let next = next_boundary(text, pos);
            out.push_str(&text[pos..next]);
            pos = next;
        }
    }
    out
}

/// 이름 붙은 병원 둘레 ('서울대병원 근처 약국'). 1번 묶음(이름)과 전체 끝을 돌려준다.
fn _landmark_at(text: &str, pos: usize) -> Option<(String, usize)> {
    static _CORE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"([가-힣A-Za-z0-9]+(?:병원|의원))\s*(?:{_NEAR_WORD_SRC}(?:에|의)?|앞|옆)(?:\s*(?:에\s*)?있는)?\s+"
        ))
        .unwrap()
    });
    let caps = _CORE.captures_at(text, pos)?;
    let m = caps.get(0)?;
    if m.start() != pos {
        return None;
    }
    // (?=\S): 뒤에 글자가 있어야 한다.
    if char_after(text, m.end()).is_none_or(|c| c.is_whitespace()) {
        return None;
    }
    Some((caps.get(1)?.as_str().to_string(), m.end()))
}

/// 병원에 가려는 까닭 앞의 '약국·병원에' (`_KIND_GOING`).
fn _kind_going_ranges(text: &str) -> Vec<(usize, usize)> {
    static _CORE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:약국|병원)에\s+").unwrap());
    static _HEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:가야\s*(?:하|되|할)|가고\s*싶은데|가려고)").unwrap());
    guarded_find_iter(&_CORE, text, |t, _, e| _HEAD.is_match(&t[e..]))
        .into_iter()
        .map(|(s, e)| {
            // 묶음 1(약국·병원)만 남기고 '에 '를 지운다: r"\1 " 자리.
            let kind_end = s + "약국".len();
            (kind_end, e)
        })
        .collect()
}

/// 종류 낱말 자리 (뒤 한글 가드 포함).
fn _kind_ranges(re: &Regex, text: &str) -> Vec<(usize, usize)> {
    guarded_find_iter(re, text, |t, _, e| guard_not_hangul_after(t, e))
}

/// 공백 아닌 글자 뭉치 끝 (`\S*` 자리).
fn _nonspace_end(text: &str, pos: usize) -> usize {
    let mut end = pos;
    while let Some(c) = char_after(text, end) {
        if c.is_whitespace() {
            break;
        }
        end += c.len_utf8();
    }
    end
}

/// 아프다는 말 시작점 → 끝점. 갈래 순서(가족·감기·아픔·증상 사전)는 파이썬과 같다.
fn _sick_at(text: &str, pos: usize) -> Option<usize> {
    static _FAMILY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:아이|아기|애|딸|아들|엄마|아빠|어머니|아버지|남편|아내|할머니|할아버지)(?:가|이)",
        )
        .unwrap()
    });
    static _COLD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:감기|몸살|독감|열이|열나)\S*(?:\s*(?:걸렸|걸려|나서|나는데|때문에)\S*)?")
            .unwrap()
    });
    static _ACHE_VERB: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:아프|아파|아픈|아플|다쳤|다쳐|다친)").unwrap());
    // 가족 + 가·이.
    if let Some(m) = _FAMILY.find_at(text, pos)
        && m.start() == pos
        && guard_not_hangul_before(text, pos)
        && guard_not_hangul_after(text, m.end())
    {
        return Some(m.end());
    }
    // 감기 뭉치 (뒤 가드 없음).
    if let Some(m) = _COLD.find_at(text, pos)
        && m.start() == pos
        && guard_not_hangul_before(text, pos)
    {
        return Some(m.end());
    }
    // 아픔: 앞말(4→1글자) × 정도(너무·좀·많이·없음) 순서로 훑는다.
    for prefix_len in [4, 3, 2, 1, 0] {
        let mut p = pos;
        if prefix_len > 0 {
            let mut chars = text[p..].chars();
            let mut ok = true;
            for _ in 0..prefix_len {
                match chars.next() {
                    Some(c) if is_hangul(c) => p += c.len_utf8(),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            // \s* 탐욕: 공백을 전부 먹는다.
            let mut ate = false;
            for c in chars.by_ref() {
                if !c.is_whitespace() {
                    break;
                }
                p += c.len_utf8();
                ate = true;
            }
            if !ate {
                continue;
            }
        }
        if !guard_not_hangul_before(text, p) {
            continue;
        }
        for degree in ["너무", "좀", "많이", ""] {
            let mut q = p;
            if !degree.is_empty() {
                if !text[q..].starts_with(degree) {
                    continue;
                }
                q += degree.len();
                while let Some(c) = char_after(text, q) {
                    if !c.is_whitespace() {
                        break;
                    }
                    q += c.len_utf8();
                }
            }
            if _ACHE_VERB.is_match(&text[q..]) {
                let verb_len = _ACHE_VERB.find(&text[q..]).map(|m| m.end()).unwrap_or(0);
                return Some(_nonspace_end(text, q + verb_len));
            }
        }
        if prefix_len == 0 {
            break;
        }
    }
    // 증상 사전: 패턴 + \S* (가드 없음).
    for (pat, _) in SYMPTOMS.iter() {
        if let Some(m) = pat.find_at(text, pos)
            && m.start() == pos
        {
            return Some(_nonspace_end(text, m.end()));
        }
    }
    None
}

/// 공백 뭉치를 먹는다 (`\s*` 탐욕 자리).
fn _eat_spaces(text: &str, mut pos: usize) -> usize {
    while let Some(c) = char_after(text, pos) {
        if !c.is_whitespace() {
            break;
        }
        pos += c.len_utf8();
    }
    pos
}

/// 내 위치를 가리키는 말 (`_ME`). 선택 셋을 파이썬 순서대로 훑는다.
fn _me_at(text: &str, pos: usize) -> Option<usize> {
    static _HEAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:(?:내|제|나의|나|우리|저희)\s*(?:집|동네|위치|근처|주변|주위)|(?:지금|현재)\s*위치|(?:이|요)\s*(?:근처|주변|근방|동네)|여기)",
        )
        .unwrap()
    });
    let m = _HEAD.find_at(text, pos)?;
    if m.start() != pos || !guard_not_hangul_before(text, pos) {
        return None;
    }
    // `\s*`도 백트래킹한다: 공백을 남겨야 뒤 가드(공백이면 통과)가 붙을 수 있어서
    // ('내주변 약국'의 '내주변' 뒤 공백). 파이썬 순서(바깥 공백부터 길게)로 훑는다.
    let head_end = m.end();
    for s1 in _space_splits(text, head_end) {
        for p1 in ["에서", "서", "에", "의", ""] {
            if !p1.is_empty() && !text[s1..].starts_with(p1) {
                continue;
            }
            let after_p1 = s1 + p1.len();
            for s2 in _space_splits(text, after_p1) {
                for near in [true, false] {
                    let mut r = s2;
                    if near {
                        static _NEAR_ONLY: LazyLock<Regex> =
                            LazyLock::new(|| Regex::new(&format!(r"^{_NEAR_WORD_SRC}")).unwrap());
                        let Some(nm) = _NEAR_ONLY.find(&text[r..]) else {
                            continue;
                        };
                        r += nm.end();
                    }
                    for p2 in ["에서", "에는", "에", "의", ""] {
                        if !p2.is_empty() && !text[r..].starts_with(p2) {
                            continue;
                        }
                        let s = r + p2.len();
                        if guard_not_hangul_after(text, s) {
                            return Some(s);
                        }
                    }
                }
            }
        }
    }
    None
}

/// `pos`에서 시작하는 공백 뭉치의 끝점들 (긴 것부터 — `\s*` 백트래킹 순서).
fn _space_splits(text: &str, pos: usize) -> Vec<usize> {
    let mut ends = vec![pos];
    let mut q = pos;
    while let Some(c) = char_after(text, q) {
        if !c.is_whitespace() {
            break;
        }
        q += c.len_utf8();
        ends.push(q);
    }
    ends.reverse();
    ends
}

/// 문을 열었는지 묻는 말 (`_OPEN`). 갈래 순서(동사형·문연형)는 파이썬과 같다.
fn _open_at(text: &str, pos: usize) -> Option<usize> {
    static _VERB: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^(?:연|여는|열린|열었\S{0,2}|열려\S{0,3}|영업\s*(?:중인|중|하는)|진료\s*(?:중인|중|하는)|하는|심야|야간|24시간?)",
        )
        .unwrap()
    });
    // 갈래 1: (문\s*)?(을\s*)? + 앞가드 + 동사 + 뒤가드.
    for with_mun in [true, false] {
        for with_eul in [true, false] {
            let mut q = pos;
            if with_mun {
                if !text[q..].starts_with("문") {
                    continue;
                }
                q = _eat_spaces(text, q + "문".len());
            }
            if with_eul {
                if !text[q..].starts_with("을") {
                    continue;
                }
                q = _eat_spaces(text, q + "을".len());
            }
            if !guard_not_hangul_before(text, q) {
                continue;
            }
            if let Some(vm) = _VERB.find(&text[q..])
                && guard_not_hangul_after(text, q + vm.end())
            {
                return Some(q + vm.end());
            }
        }
    }
    // 갈래 2: 문\s*(연|여는) (가드 없음). `^`는 `find_at`에서 안 먹어서 시작점 검사로 대신한다.
    static _MUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"문\s*(?:연|여는)").unwrap());
    _MUN.find_at(text, pos)
        .filter(|m| m.start() == pos)
        .map(|m| m.end())
}

/// 어디·찾아·지도·위치 (`_WHERE`). 갈래 순서대로 훑는다.
fn _where_at(text: &str, pos: usize) -> Option<usize> {
    // 갈래 1: 어디 + (에)? + 끝말? + 뒤가드. 공백 나누기 × 에 유무 × 끝말 순서로 훑는다.
    if text[pos..].starts_with("어디") && guard_not_hangul_before(text, pos) {
        static _IT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^있\S{0,3}").unwrap());
        for s1 in _space_splits(text, pos + "어디".len()) {
            for with_e in [true, false] {
                let mut e_end = vec![s1];
                if with_e {
                    if !text[s1..].starts_with("에") {
                        continue;
                    }
                    e_end = _space_splits(text, s1 + "에".len());
                }
                for r in e_end {
                    // 끝말: 있\S{0,3}|야|예요|에요|인지|인가요|지|없음.
                    let mut tails: Vec<usize> = Vec::new();
                    if let Some(m) = _IT.find(&text[r..]) {
                        tails.push(r + m.end());
                    }
                    for tail in ["야", "예요", "에요", "인지", "인가요", "지"] {
                        if text[r..].starts_with(tail) {
                            tails.push(r + tail.len());
                        }
                    }
                    tails.push(r);
                    for end in tails {
                        if guard_not_hangul_after(text, end) {
                            return Some(end);
                        }
                    }
                }
            }
        }
    }
    // 갈래 2~5: 가드 없음 (`^` 대신 시작점 검사).
    static _PLAIN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:찾아\S{0,4}|찾고|찾을래\S?|지도\S{0,2})").unwrap());
    if let Some(m) = _PLAIN.find_at(text, pos)
        && m.start() == pos
    {
        return Some(m.end());
    }
    // 갈래 6: 위치 + 조사? + 뒤가드.
    if text[pos..].starts_with("위치") && guard_not_hangul_before(text, pos) {
        for tail in ["가", "를", "는", "좀", ""] {
            if !tail.is_empty() && !text[pos + "위치".len()..].starts_with(tail) {
                continue;
            }
            let end = pos + "위치".len() + tail.len();
            if guard_not_hangul_after(text, end) {
                return Some(end);
            }
        }
    }
    None
}

/// 시작점 규칙 하나로 전부 찾아 공백으로 바꾼다. 바꾼 횟수도 돌려준다 (`subn` 자리).
fn _sub_all<F>(text: &str, mut at: F) -> (String, usize)
where
    F: FnMut(&str, usize) -> Option<usize>,
{
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    let mut count = 0;
    while pos < text.len() {
        if let Some(end) = at(text, pos) {
            out.push(' ');
            count += 1;
            pos = if end > pos {
                end
            } else {
                next_boundary(text, pos)
            };
        } else {
            let next = next_boundary(text, pos);
            out.push_str(&text[pos..next]);
            pos = next;
        }
    }
    (out, count)
}

/// '근처' 뭉치 시작점 → 끝점 (`_NEAR`). 갈래 순서대로 훑는다.
fn _near_at(text: &str, pos: usize) -> Option<usize> {
    // 갈래 1: \s*(에서\s*)?(가까운|근처말+꼬리?+가드)(\s*(에\s*)?있는)?
    let mut q = _eat_spaces(text, pos);
    if text[q..].starts_with("에서") {
        q = _eat_spaces(text, q + "에서".len());
    }
    // 가까운 (뒤 가드 없음).
    if text[q..].starts_with("가까운") {
        return Some(_near_tail(text, q + "가까운".len()));
    }
    // 근처말 + 꼬리(에서|에는|에|의|인데|으로|로|쪽)? + 가드.
    static _WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"^{_NEAR_WORD_SRC}")).unwrap());
    if let Some(wm) = _WORD.find(&text[q..]) {
        let wend = q + wm.end();
        for tail in ["에서", "에는", "에", "의", "인데", "으로", "로", "쪽", ""] {
            if !tail.is_empty() && !text[wend..].starts_with(tail) {
                continue;
            }
            let end = wend + tail.len();
            if guard_not_hangul_after(text, end) {
                return Some(_near_tail(text, end));
            }
        }
    }
    // 갈래 2: 에\s*있는 + 뒤가드 (`^` 대신 시작점 검사).
    static _PLAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"에\s*있는").unwrap());
    if let Some(m) = _PLAIN.find_at(text, pos)
        && m.start() == pos
        && guard_not_hangul_after(text, m.end())
    {
        return Some(m.end());
    }
    None
}

/// '근처' 뒤의 '있는' 꼬리 (`(?:\s*(?:에\s*)?있는)?` 탐욕).
fn _near_tail(text: &str, pos: usize) -> usize {
    let mut q = _eat_spaces(text, pos);
    if text[q..].starts_with("에") {
        q = _eat_spaces(text, q + "에".len());
    }
    if text[q..].starts_with("있는") {
        q + "있는".len()
    } else {
        pos
    }
}

/// '근처' 뭉치를 왼쪽부터 찾는다 (`search` 자리).
fn _near_search(text: &str) -> Option<(usize, usize)> {
    let mut pos = 0;
    while pos <= text.len() {
        if let Some(end) = _near_at(text, pos) {
            return Some((pos, end));
        }
        if pos == text.len() {
            break;
        }
        pos = next_boundary(text, pos);
    }
    None
}

/// 뜻이 없어 지워도 되는 말 (`fullmatch` 자리).
fn _filler_full(text: &str) -> bool {
    static _FILLER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^(?:좀|혹시|그럼|그러면|근데|지금|현재|오늘|이번|주말|주말에|일요일|일요일에|토요일|토요일에|공휴일|공휴일에|밤에|새벽에|저녁에|늦게까지|제일|가장|있는|있어|있어요|있나|있나요|있을까|있을까요|있니|있는지|알려|알려줘|알려줘요|알려주세요|알려줄래|보여|보여줘|보여줘요|보여주세요|보여줄래|줘|주세요|줄래|주라|추천|추천해|추천해줘|추천해주세요|해줘|해주세요|싶어|싶어요|싶은데|전화번호|수|그러는데|그런데|목록|리스트|몇|곳|군데|및|또는|다|다시|바로|빨리|쪽)$",
        )
        .unwrap()
    });
    _FILLER.is_match(text)
}

/// 장소 이름일 수 없는 말 (`fullmatch` 자리).
fn _not_place_full(text: &str) -> bool {
    static _NOT_PLACE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^(?:그|저|거기|저기|그곳|회사|학교|직장|집|숙소|호텔|역|친구\S*|엄마\S*|부모님\S*|어느|어떤|무슨|언제|왜|어제|그제|지난\S*|최근\S*|아까|약|처방\S*|봉투|\S*정보|\S+(?:는데|인데|려고|니까|말고|에서|해서|아서|어서|으면|하면|에게|한테|습니다|어요|아요))$",
        )
        .unwrap()
    });
    _NOT_PLACE.is_match(text)
}

const _REGION_SRC: &str = "(?:서울|부산|대구|인천|광주|대전|울산|세종|제주|경기|강원|충북|충남|전북|전남|경북|경남|수원|성남|용인|고양|창원|천안|청주|전주|포항|강남|홍대|신촌|잠실|판교|분당|일산|동탄|해운대|여의도)(?:특별시|광역시|특별자치시|특별자치도|도|시)?";

/// 가까이라는 말이 없어도 장소로 보는 낱말 (`fullmatch` 자리).
fn _area_full(text: &str) -> bool {
    static _AREA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"^(?:{_REGION_SRC}|[가-힣]{{1,8}}\d*(?:역|동|구|시|군|읍))$"
        ))
        .unwrap()
    });
    static _NOT_AREA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?:운|행|활|감|자|충|변|노)동|(?:도|친|입|출)구|즉시|임시|몇시|통역|면역|지역|구역|무역)$").unwrap()
    });
    _AREA.is_match(text) && !_NOT_AREA.is_match(text)
}

/// 낱말 끝 조사 떼기 (`_AREA_PARTICLE.sub` 자리). 순서(에서·에는·에·쪽에·쪽·의)는 파이썬과 같다.
fn _strip_area_particle(word: &str) -> &str {
    for tail in ["에서", "에는", "에", "쪽에", "쪽", "의"] {
        if let Some(head) = word.strip_suffix(tail) {
            // (?<=[가-힣0-9]): 앞이 한글이나 숫자여야 한다.
            if head
                .chars()
                .next_back()
                .is_some_and(|c| is_hangul(c) || c.is_ascii_digit())
            {
                return head;
            }
        }
    }
    word
}

const _MAX_PLACE: usize = 40;

/// 남은 말이 장소 이름이면 그 이름, 아니면 `None`. `near`: 바로 뒤에 '근처' 같은 말이 있었다.
fn _place_name(text: &str, near: bool) -> Option<String> {
    let mut words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !_filler_full(w))
        .collect();
    if words.is_empty() {
        return Some(String::new());
    }
    let last = words.pop().unwrap();
    let stripped = _strip_area_particle(last);
    words.push(if stripped.is_empty() { last } else { stripped });
    if words.len() > 3 || words.iter().any(|w| _not_place_full(w)) {
        return None;
    }
    let last = words[words.len() - 1];
    let front = &words[..words.len() - 1];
    // 도로명 주소 ('테헤란로 152').
    static _ADDR_NO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+(?:-\d+)?$").unwrap());
    static _ADDR_ROAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[가-힣0-9]+(?:로|길)$").unwrap());
    let address =
        !front.is_empty() && _ADDR_NO.is_match(last) && _ADDR_ROAD.is_match(front[front.len() - 1]);
    let check_front = if address {
        &front[..front.len() - 1]
    } else {
        front
    };
    // 앞말은 늘 지역 이름이어야 한다 ('서울 시청'은 되고 '타이레놀 강남역'은 안 됨).
    if !check_front.iter().all(|w| _area_full(w)) {
        return None;
    }
    if !(near || address || _area_full(last)) {
        return None;
    }
    let name = words.join(" ");
    if name.chars().count() > _MAX_PLACE {
        return None;
    }
    Some(name)
}

/// 질문이 약국·병원 찾기면 요청, 아니면 `None`.
pub fn find_place_request(question: &str) -> Option<PlaceRequest> {
    let mut text = format!(" {} ", _PUNCT.replace_all(question, " ").trim());
    // 자료에 없거나 지도로 답하면 안 되는 것 (약 이름·약 이야기가 질문에 있으면 찾기가 아님).
    if _OTHER_PLACE.is_match(&text) {
        return None;
    }
    // 붙여 쓴 '강남역근처약국'도 읽게 띄운다.
    text = _space_split(&text, |t, pos| {
        let m = _NEAR_SPLIT.find_at(t, pos)?;
        if m.start() != pos || !_kind_ahead(t, m.end()) {
            return None;
        }
        Some(m.end())
    });
    text = _space_split(&text, _glued_kinds_at);
    text = _space_split(&text, _glued_ask_at);
    text = _space_split(&text, _glued_please_at);
    // 이름 붙은 병원 둘레 ('서울대병원 근처 약국' → 약국 찾기에 '서울대병원'을 붙임).
    let mut landmark = String::new();
    {
        let mut pos = 0;
        while pos < text.len() {
            match _landmark_at(&text, pos) {
                Some((name, end)) => {
                    let after = &text[end..];
                    let pharmacy = _kind_ranges(&_PHARMACY_CORE, after);
                    let hospital = _kind_ranges(&_HOSPITAL_CORE, after);
                    if !pharmacy.is_empty() || !hospital.is_empty() {
                        landmark = name;
                        text = format!("{} {}", &text[..pos], &text[end..]);
                        break;
                    }
                    pos = next_boundary(&text, pos);
                }
                None => pos = next_boundary(&text, pos),
            }
        }
    }
    // 병원에 가려는 까닭 앞의 '에 '를 뗀다 ('병원에 가야 하는데' → '병원 가야 하는데').
    text = replace_ranges(&text, &_kind_going_ranges(&text), " ");
    // 약국·병원이 없으면 찾기가 아니다.
    let has_pharmacy = !_kind_ranges(&_PHARMACY_CORE, &text).is_empty();
    let has_hospital = !_kind_ranges(&_HOSPITAL_CORE, &text).is_empty();
    if !has_pharmacy && !has_hospital {
        return None;
    }
    let department = _DEPARTMENT.is_match(&text);
    // 종류·병원 이름을 ' | '로 바꾸고 앞뒤를 따로 본다.
    text = replace_ranges(&text, &_kind_ranges(&_PHARMACY_CORE, &text), " | ");
    text = replace_ranges(&text, &_kind_ranges(&_HOSPITAL_CORE, &text), " | ");
    // 아는 말을 지운다. 개수는 bool 자리다 (`going`은 쓰지 않음).
    let (text, _going) = _sub_all(&text, _going_at);
    let (text, sick) = _sub_all(&text, _sick_at);
    let (text, me) = _sub_all(&text, _me_at);
    let (text, opened) = _sub_all(&text, _open_at);
    let (text, where_) = _sub_all(&text, _where_at);
    let place = landmark;
    let near = _near_search(&text);
    let mut named: Option<String>;
    let rest: String;
    if let Some((near_start, near_end)) = near {
        // '근처' 바로 앞 덩어리만 장소로 보고, 나머지에는 지워도 되는 말만 남아야 한다.
        let head = &text[..near_start];
        let (head_rest, last_chunk) = match head.rsplit_once('|') {
            Some((h, t)) => (h, t),
            None => ("", head),
        };
        named = _place_name(last_chunk, true);
        let (tail, _) = _sub_all(&text[near_end..], _near_at);
        rest = format!("{head_rest} | {tail}");
    } else {
        named = Some(String::new());
        rest = text.clone();
    }
    named.as_ref()?;
    for chunk in rest.split('|') {
        let other = _place_name(chunk, false);
        match other {
            None => return None,
            Some(name) if !name.is_empty() => {
                if !named.as_deref().unwrap_or("").is_empty() {
                    // 장소가 둘이면 어느 쪽인지 모른다.
                    return None;
                }
                named = Some(name);
            }
            _ => {}
        }
    }
    let named = named.unwrap_or_default();
    if !named.is_empty() && (!place.is_empty() || me > 0) {
        return None;
    }
    // 이름 붙은 병원이 있으면 그 이름, 아니면 남은 말에서 찾은 이름.
    let place = if named.is_empty() { place } else { named };
    // 장소도 '내 주변'도 찾는 말도 없으면('병원', '병원에 가야 하는데') 찾기 질문이 아니다.
    let asked = text.contains("알려") || text.contains("보여") || text.contains("추천");
    if place.is_empty() && near.is_none() && me == 0 && where_ == 0 && opened == 0 && !asked {
        return None;
    }
    let mut kinds = Vec::new();
    if has_pharmacy {
        kinds.push("pharmacy".to_string());
    }
    if has_hospital {
        kinds.push("hospital".to_string());
    }
    Some(PlaceRequest {
        kinds,
        place,
        symptom: sick > 0,
        department,
    })
}

/// `_GOING.subn` 자리: 시작점 규칙을 `_sub_all`에 넘긴다.
fn _going_at(text: &str, pos: usize) -> Option<usize> {
    static _CORE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"에?\s*(?:가야\s*(?:하는데|되는데|할\s*것\s*같은데)|가고\s*싶은데|가려고\s*(?:하는데|해))").unwrap()
    });
    let m = _CORE.find_at(text, pos)?;
    if m.start() != pos {
        return None;
    }
    if !char_before(text, pos).is_some_and(|c| c.is_whitespace()) {
        return None;
    }
    if !guard_not_hangul_after(text, m.end()) {
        return None;
    }
    Some(m.end())
}

/// 찾기 요청을 지도 화면에 붙는 정해진 안내 글로 답한다. 실제 목록·거리는 화면이 불러와 보여 준다.
pub fn place_reply(req: &PlaceRequest) -> String {
    let names = req
        .kinds
        .iter()
        .map(|k| match k.as_str() {
            "pharmacy" => "약국",
            _ => "병원",
        })
        .collect::<Vec<_>>()
        .join("·");
    let place_word = if req.place.is_empty() {
        "내 위치"
    } else {
        req.place.as_str()
    };
    let first = format!(
        "{place_word} 주변 {names}을 지도로 보여 드릴게요. 핀을 누르면 운영 시간과 전화번호, 길찾기를 볼 수 있어요."
    );
    let mut rest = Vec::new();
    if req.department {
        rest.push(
            "진료과목으로 골라 보여 드리지는 못해요. 병원 핀을 눌러 진료과목을 확인해 주세요.",
        );
    }
    rest.push("운영 시간은 실제와 다를 수 있으니 가기 전에 전화로 확인해 주세요.");
    if req.symptom {
        rest.push("증상이 심하거나 갑자기 나빠지면 기다리지 말고 바로 119에 연락하세요.");
    }
    format!("{first}\n\n{}", rest.join(" "))
}

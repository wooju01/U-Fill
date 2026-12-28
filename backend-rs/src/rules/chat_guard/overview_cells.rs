// REGEX-NOTE: `regex` 크레이트는 전후방탐색을 지원하지 않는다. 원본의
// `_CUT_STOP`·`_SENTENCE_STOP`에 붙은 `(?!\d)` 경계는 `_cut_end`에서
// 숫자와 붙은 마침표를 직접 가려 동등하게 구현했고, `_INTERACTION_PART`의
// `(?=\n- |\Z)` 경계는 `_interaction_fallback`에서 다음 `^- ` 줄까지 직접
// 잘라 구현했으며, `_AVOID_PART`·`_CAUTION_PART`의 `(?=\n\d{1,2}\.\s|\Z)`
// 경계는 `_part`에서 다음 큰 번호 줄까지 직접 잘라 구현한다. 또
// `_person_pieces`의 괄호 밖 쉼표 나누기(`,(?![^()]*\))`)는
// `_split_outside_parens`에서 괄호 깊이를 직접 세어 나누고, `_usage`의
// `\.(?!\d)`는 `_split_first_sentence`에서 직접 가린다.

//! 항목별 정리의 칸 검사: 칸마다 근거 확인, 잘린 칸 잇기, 사람·용법·낱말 칸 다듬기.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::rules::chat_guard::audience::no_self_stop;
use crate::rules::chat_guard::lists::_NO_SPACE;
use crate::rules::chat_guard::patient::to_patient_voice;
use crate::rules::chat_guard::safety::{
    _DOSE_AMOUNT, has_overconfident_claim, is_dose_advice, ungrounded_numbers,
};
use crate::rules::chat_guard::tone::soften_endings;

// 약을 통째로 물은 답변: 항목별 정리
pub const OVERVIEW_LABELS: &[(&str, &str)] = &[
    ("efficacy", "효능"),
    ("usage", "용법"),
    ("avoid", "먹으면 안 되는 사람"),
    ("caution", "조심할 사람"),
    ("common_side_effects", "흔한 부작용"),
    ("serious_side_effects", "드물지만 심한 부작용"),
    ("key_points", "꼭 알아 둘 것"),
    ("interactions", "같이 먹을 때 주의"),
    ("special", "임부·어린이·고령자"),
];
// 줄 묶음 (묶음 사이는 빈 줄)
pub const _OVERVIEW_GROUPS: &[&[&str]] = &[
    &["efficacy", "usage"],
    &["avoid", "caution"],
    &["common_side_effects", "serious_side_effects"],
    &["key_points", "interactions", "special"],
];
// `- **효능**: …`(지금) 과 `효능: …`(예전에 저장된 답) 둘 다 읽는다
pub static OVERVIEW_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:- )?(?:\*\*)?(효능|용법|먹으면 안 되는 사람|조심할 사람|흔한 부작용|드물지만 심한 부작용|꼭 알아 둘 것|같이 먹을 때 주의|임부·어린이·고령자)(?:\*\*)?: (.+)$").unwrap()
});
// 심한 부작용 뒤 안내
pub const SERIOUS_NOTE: &str = "이런 증상이 나타나면 바로 의사나 약사에게 알리세요.";
pub const USAGE_NOTE: &str = "실제 복용량은 처방이나 의사·약사 안내를 따르세요.";
pub const OVERVIEW_MIN_LINES: usize = 2;

static _PHRASE_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[가-힣A-Za-z0-9]{2,}").unwrap());
static _WORD_ENDING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:에게는|에게|에서|으로|이나|하는|되는|있는|이|가|은|는|을|를|에|의|과|와|로|나|도|한|된|인)$").unwrap()
});
static _GENERIC_WORDS: &[&str] = &[
    "사람",
    "환자",
    "경우",
    "있어요",
    "있는",
    "있다",
    "있으니",
    "같은",
    "때문",
    "이약",
    "약을",
    "약이",
];
const _PHRASE_GROUNDED: f64 = 0.4;

pub fn _plain(text: &str) -> String {
    _NO_SPACE.replace_all(text, "").to_string()
}

pub fn _grounded_term(term: &str, plain_context: &str) -> bool {
    // 짧은 낱말(증상·효능 이름)은 근거에 글자 그대로 있어야 한다 (띄어쓰기는 무시).
    term.chars().count() >= 2 && plain_context.contains(&_plain(term))
}

pub fn _grounded_phrase(phrase: &str, plain_context: &str) -> bool {
    // AI가 쉽게 바꿔 쓴 문장은 낱말의 40% 이상이 근거에 있어야 한다.
    let mut words: Vec<String> = Vec::new();
    for m in _PHRASE_WORD.find_iter(phrase) {
        let w = _WORD_ENDING.replace_all(m.as_str(), "").to_string();
        if w.chars().count() >= 2 && !_GENERIC_WORDS.contains(&w.as_str()) {
            words.push(w);
        }
    }
    if words.is_empty() {
        return false;
    }
    let hit = words
        .iter()
        .filter(|w| plain_context.contains(w.as_str()))
        .count();
    hit >= std::cmp::max(
        1,
        ((words.len() as f64) * _PHRASE_GROUNDED + 0.49).round() as usize,
    )
}

// 설명서의 `~다` 끝맺음을 해요체로
static _PLAIN_ENDINGS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (Regex::new(r"않다$").unwrap(), "않아요"),
        (Regex::new(r"있다$").unwrap(), "있어요"),
        (Regex::new(r"없다$").unwrap(), "없어요"),
        (Regex::new(r"된다$").unwrap(), "돼요"),
        (Regex::new(r"한다$").unwrap(), "해요"),
        (Regex::new(r"([가-힣])이다$").unwrap(), "${1}이에요"),
    ]
});
// 문장 끝 괄호 덧말
static _TAIL_NOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\([^()]*\)\s*$").unwrap());

pub fn _to_haeyo(text: &str) -> String {
    let text = _TAIL_NOTE.replace_all(text.trim(), "").to_string();
    let text = text.trim_end_matches([' ', '.']);
    let mut text = text.to_string();
    for (pattern, repl) in _PLAIN_ENDINGS.iter() {
        text = pattern.replace_all(&text, *repl).to_string();
    }
    soften_endings(&format!("{text}."))
}

pub fn _safe_sentence(text: &str, context: &str, prescription: bool) -> Option<String> {
    // 사용자에게 보여도 되는 문장으로 바꾼다. 의사용·단정·복용량 권유·근거 없는 숫자, 끝맺지 못한 조각이면 None.
    let text = to_patient_voice(&_to_haeyo(text))?;
    if !text.ends_with("요.") {
        return None;
    }
    if has_overconfident_claim(&text)
        || is_dose_advice(&text)
        || !ungrounded_numbers(&text, context).is_empty()
    {
        return None;
    }
    Some(if prescription {
        no_self_stop(&text)
    } else {
        text
    })
}

// 잘린 칸을 이어 붙일 때 멈추는 곳을 찾는다. (찾은 위치, 마침표인지).
fn _cut_end(context: &str, from: usize, sentence_stop: bool) -> Option<(usize, bool)> {
    for (off, c) in context[from..].char_indices() {
        let abs = from + off;
        if c == '\n' || c == '…' {
            return Some((abs, false));
        }
        if (c == ',' || c == ';') && !sentence_stop {
            return Some((abs, false));
        }
        if c == '.' {
            let next_is_digit = context[abs + 1..]
                .chars()
                .next()
                .is_some_and(|d| d.is_ascii_digit());
            if !next_is_digit {
                return Some((abs, true));
            }
        }
    }
    None
}

pub fn _complete_cut(
    item: &str,
    context: &str,
    max_len: usize,
    limit: usize,
    sentence_stop: bool,
) -> (String, bool) {
    // 칸 길이를 다 채운 칸은 설명서에서 같은 글을 찾아 끊긴 곳부터 쉼표·마침표·줄바꿈까지 이어 붙인다.
    // 돌려주는 값: (글, 아직 잘린 채인지). 문장 끝(마침표)까지 이었으면 마침표도 붙인다.
    if item.chars().count() < max_len.saturating_sub(1) {
        return (item.to_string(), false);
    }
    let chars: Vec<String> = item
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| regex::escape(&c.to_string()))
        .collect();
    if chars.is_empty() {
        return (item.to_string(), true);
    }
    let Ok(pat) = Regex::new(&chars.join(r"\s*")) else {
        return (item.to_string(), true);
    };
    let Some(m) = pat.find(context) else {
        return (item.to_string(), true);
    };
    let (end, dot) = match _cut_end(context, m.end(), sentence_stop) {
        Some((end, dot)) => (end, dot),
        None => (context.len(), false),
    };
    static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    let mut full = WS
        .replace_all(&context[m.start()..end], " ")
        .trim()
        .to_string();
    if dot && !full.is_empty() {
        full.push('.');
    }
    if full.chars().count() <= limit {
        (full, false)
    } else {
        (item.to_string(), true)
    }
}

pub fn _join_split_items(items: &[String], context: &str) -> Vec<String> {
    // AI가 설명서 글을 낱말 중간에서 끊고 다음 항목에 이어 쓴 칸을 다시 붙인다.
    // 끊긴 곳만 본다: 앞 항목의 마지막 조각과 다음 항목의 첫 조각을 이은 글이
    // 설명서에 그대로 있고, 앞 항목이 쉼표·마침표로 끝나지 않았을 때만 붙인다.
    if context.is_empty() {
        return items.to_vec();
    }
    let plain_context = _plain(context);
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let mut joined = false;
        if let Some(last) = out.last() {
            let last_end = last.chars().last().unwrap_or(' ');
            if last_end != ',' && last_end != '.' && last_end != ';' && last_end != ')' {
                let tail = last.split([',', ';']).next_back().unwrap_or("").trim();
                let head = item.split([',', ';']).next().unwrap_or("").trim();
                if !tail.is_empty()
                    && !head.is_empty()
                    && plain_context.contains(&(_plain(tail) + &_plain(head)))
                {
                    let together: String = format!("{tail}{head}")
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .collect();
                    let escaped: Vec<String> = together
                        .chars()
                        .map(|c| regex::escape(&c.to_string()))
                        .collect();
                    if let Ok(pat) = Regex::new(&escaped.join(r"\s*"))
                        && let Some(m) = pat.find(context)
                    {
                        static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
                        let found = WS
                            .replace_all(&context[m.start()..m.end()], " ")
                            .to_string();
                        let gap = if _boundary_space(&found, tail) {
                            " "
                        } else {
                            ""
                        };
                        *out.last_mut().unwrap() =
                            format!("{}{}{}", last.trim_end(), gap, item.trim_start());
                        joined = true;
                    }
                }
            }
        }
        if !joined {
            out.push(item.clone());
        }
    }
    out
}

fn _boundary_space(joined: &str, tail: &str) -> bool {
    // 원문에서 이은 글의 tail 끝 바로 뒤가 띄어쓰기인지.
    let n = tail.chars().filter(|c| !c.is_whitespace()).count();
    let mut seen = 0;
    let mut chars = joined.chars();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        seen += 1;
        if seen == n {
            return chars.next() == Some(' ');
        }
    }
    false
}

pub fn _overview_items(
    fields: &serde_json::Value,
    key: &str,
    limit: usize,
    context: &str,
) -> Vec<String> {
    let value = fields.get(key);
    let mut items: Vec<String> = Vec::new();
    match value {
        Some(serde_json::Value::Array(arr)) => {
            for v in arr {
                match v {
                    serde_json::Value::String(s) => items.push(s.clone()),
                    other => items.push(other.to_string()),
                }
            }
        }
        Some(serde_json::Value::String(s)) => items.push(s.clone()),
        Some(other) => items.push(other.to_string()),
        None => {}
    }
    let raw: Vec<String> = items
        .iter()
        .map(|i| i.trim().trim_matches([' ', '·', '-', '*']).to_string())
        .filter(|i| !i.is_empty())
        .collect();
    let joined = _join_split_items(&raw, context);
    let mut out: Vec<String> = Vec::new();
    for item in joined {
        let item = item
            .trim()
            .trim_matches([' ', ',', '.', '·', '-', '*'])
            .to_string();
        if !item.is_empty() && !out.contains(&item) {
            out.push(item);
        }
    }
    out.truncate(limit);
    out
}

// 증상이 아닌 제목 낱말
static _NOT_SYMPTOM: &[&str] = &["이상반응", "부작용", "이상사례", "기타"];
// 부작용 칸에 들어온 설명서 구성 말 — 증상이 아니다
static _LABEL_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"시판\s*후|조사|임상|다음|아래|빈도|환자|보고|평가|결과|대상|투여|이상반응|^(?:소아|성인|어린이|고령자|노인|임부|수유부|영아|신생아|청소년)$").unwrap()
});
// 설명서의 `투여하지 말 것` / `신중히 투여할 것` 부분 머리 (다음 큰 번호 줄까지가 그 부분)
pub static _AVOID_PART: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:투여|복용|사용)하지\s*말\s*것").unwrap());
pub static _CAUTION_PART: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:신중히\s*투여|상의할\s*것)").unwrap());
// 사람 칸 다듬기: 괄호 속 영어, `~하고 있으므로,` 같은 앞 이유, 끝의 `환자`
static _ENGLISH_PAREN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\([A-Za-z0-9 ,.-]*\)").unwrap());
static _REASON_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^.*?(?:므로|때문에)\s*,?\s*").unwrap());
static _PATIENT_TAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*환자(?:에게는|에게|에는|는)?$").unwrap());

// 꾸밈말 끝
static _ADNOMINAL_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:는|은|중인|된|한|던)$").unwrap());

// 문장과 사이 글자를 번갈아 나눈다 (원본 `_SENTENCE_GAP.split`과 같은 순서).
fn split_gap(text: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut start = 0usize;
    let mut iter = text.char_indices().peekable();
    while let Some((bi, c)) = iter.next() {
        if c == '\n' {
            let mut end = bi + 1;
            while let Some(&(_, '\n')) = iter.peek() {
                let (bj, _) = iter.next().unwrap();
                end = bj + 1;
            }
            parts.push(text[start..bi].to_string());
            parts.push(text[bi..end].to_string());
            start = end;
        } else if c == '.' || c == '!' || c == '?' || c == '。' {
            let mut end = bi + c.len_utf8();
            let mut saw = false;
            while let Some(&(_, w)) = iter.peek() {
                if w == ' ' || w == '\t' {
                    end += w.len_utf8();
                    iter.next();
                    saw = true;
                } else {
                    break;
                }
            }
            if saw {
                parts.push(text[start..bi + c.len_utf8()].to_string());
                parts.push(text[bi + c.len_utf8()..end].to_string());
                start = end;
            }
        }
    }
    parts.push(text[start..].to_string());
    parts
}

pub fn _person(item: &str) -> String {
    // `이 약은 유당을 함유하고 있으므로, 갈락토오스 불내성 환자` → `갈락토오스 불내성이 있는 사람`.
    use crate::rules::chat_guard::text::_has_batchim;
    let item = _ENGLISH_PAREN.replace_all(item, "");
    let item = _REASON_HEAD.replace_all(&item, "");
    let item = item.trim().trim_matches([' ', ',', '.']).to_string();
    // `출혈 환자(예, 두개내 출혈)`처럼 `환자` 뒤에 괄호가 붙으면 괄호를 떼고 바꾼 뒤 다시 붙인다
    static TAIL_PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\([^()]*\)$").unwrap());
    if let Some(m) = TAIL_PAREN.find(&item)
        && _PATIENT_TAIL.is_match(&item[..m.start()])
    {
        return format!("{}{}", _person(&item[..m.start()]), &item[m.start()..]);
    }
    if _PATIENT_TAIL.is_match(&item) {
        let item = _PATIENT_TAIL.replace_all(&item, "").to_string();
        // `과민반응이 있는 환자`처럼 꾸밈말로 끝나면 `사람`만 붙인다
        if _ADNOMINAL_END.is_match(&item) {
            return format!("{item} 사람");
        }
        let last = item.chars().last().unwrap_or(' ');
        let josa = if ('가'..='힣').contains(&last) && _has_batchim(last) {
            "이"
        } else {
            "가"
        };
        return format!("{item}{josa} 있는 사람");
    }
    item
}

// 구분 제목이 없는 설명서는 문장으로 가른다
static _AVOID_SENTENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:복용|투여|사용)하지\s*(?:말|마)").unwrap());
static _CAUTION_SENTENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"상의|신중|알리|주의").unwrap());
// 사람 칸 끝이 이러면 문장이 잘렸거나 사람이 아닌 말
pub static _NOT_PERSON_END: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:할|하는|하고|하여|해서|을|를|에|은|는|의|및|또는|음|함|다|요|한|된)$").unwrap()
});
// 칸 길이를 다 채워 잘린 칸이 조각 하나뿐이면, 사람을 가리키는 말로 끝날 때만 쓴다
static _PERSON_WORD_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:사람|자|부|아|인|여성|남성|어린이)$").unwrap());
// 사람 칸 최대 글자 수
pub const PERSON_MAX: usize = 40;
// 잘린 사람 칸을 원문에서 이어 붙일 때 최대 글자 수
pub const PERSON_LIMIT: usize = 50;

pub fn _open_paren_cut(text: &str) -> (String, bool) {
    // 닫히지 않은 괄호가 있으면 그 앞에서 자른다.
    if let Some(i) = text.rfind('(')
        && !text[i..].contains(')')
    {
        return (text[..i].trim_end_matches([' ', ',']).to_string(), true);
    }
    (text.to_string(), false)
}

pub fn _person_pieces(item: &str, cut: Option<bool>) -> Vec<String> {
    // 사람 칸 하나를 사람 하나씩으로 나눈다.
    // 칸 길이를 다 채웠으면 마지막 조각은 잘렸다고 보고 뺀다.
    let cut = cut.unwrap_or(item.chars().count() >= PERSON_MAX - 1);
    let (text, paren_cut) = _open_paren_cut(item);
    let cut = if paren_cut { false } else { cut };
    // 괄호 밖 쉼표에서만 나눈다
    let mut pieces: Vec<String> = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (bi, c) in text.char_indices() {
        if c == '(' {
            depth += 1;
        } else if c == ')' && depth > 0 {
            depth -= 1;
        } else if c == ',' && depth == 0 {
            pieces.push(text[start..bi].to_string());
            start = bi + 1;
        }
    }
    pieces.push(text[start..].to_string());
    let mut pieces: Vec<String> = pieces
        .into_iter()
        .map(|p| p.trim().trim_matches([' ', ',', '.']).to_string())
        .filter(|p| !p.is_empty())
        .collect();
    if cut && pieces.len() > 1 {
        pieces.pop();
    } else if cut && !pieces.is_empty() && !_PERSON_WORD_END.is_match(&_person(&pieces[0])) {
        pieces.clear();
    }
    pieces
}

pub fn _part(head: &Regex, context: &str, key: &str) -> String {
    // 설명서의 해당 부분. 구분 제목이 없으면 해당하는 문장들, 그것도 없으면 빈 글.
    static SECTION_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\d{1,2}\.\s").unwrap());
    let mut sections: Vec<String> = Vec::new();
    for m in head.find_iter(context) {
        let rest = &context[m.end()..];
        let end = SECTION_END
            .find(rest)
            .map(|e| e.start())
            .unwrap_or(rest.len());
        sections.push(rest[..end].to_string());
    }
    if !sections.is_empty() {
        return sections.join(" ");
    }
    let (pat, avoid_pat) = (&_CAUTION_SENTENCE, &_AVOID_SENTENCE);
    let pat = if key == "avoid" { avoid_pat } else { pat };
    let mut sentences: Vec<String> = Vec::new();
    for s in split_gap(context).iter().step_by(2) {
        if pat.is_match(s) {
            sentences.push(s.clone());
        }
    }
    if key == "caution" {
        sentences.retain(|s| !_AVOID_SENTENCE.is_match(s));
    }
    sentences.join(" ")
}

pub fn _ungrounded_amounts(text: &str, context: &str) -> Vec<String> {
    // `2정`, `3회`처럼 숫자+단위가 근거에 같은 단위로 없는 것.
    static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    let plain: String = WS.replace_all(context, "").to_string();
    let mut out = Vec::new();
    for m in _DOSE_AMOUNT.find_iter(text) {
        let amount: String = WS.replace_all(m.as_str(), "").to_string();
        if !plain.contains(&amount) {
            out.push(m.as_str().to_string());
        }
    }
    out
}

// 용법 칸 최대 글자 수
pub const USAGE_MAX: usize = 70;
// 잘린 용법을 원문에서 이어 붙일 때 최대 글자 수
pub const USAGE_LIMIT: usize = 120;
// 끝맺지 못한 괄호 덧말
static _DANGLING_PAREN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\([^()]*(?:나|고|며|서|면|지만|는데)\)\s*$").unwrap());

pub fn _trim_cut_usage(text: &str) -> String {
    // 칸 길이에서 잘린 용법은 마지막 복용량(과 바로 뒤 닫힌 괄호)까지만 남긴다. 복용량이 없으면 빈 글.
    let (text, _) = _open_paren_cut(text);
    let mut last: Option<(usize, usize)> = None;
    for m in _DOSE_AMOUNT.find_iter(&text) {
        last = Some((m.start(), m.end()));
    }
    let Some((_, end)) = last else {
        return String::new();
    };
    static PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\([^()]*\)").unwrap());
    let end = match PAREN.find(&text[end..]) {
        Some(m) => end + m.end(),
        None => end,
    };
    text[..end].to_string()
}

// 숫자와 붙지 않은 첫 마침표에서 앞 문장만 나눈다.
fn _split_first_sentence(text: &str) -> (String, Option<String>) {
    let mut iter = text.char_indices().peekable();
    while let Some((bi, c)) = iter.next() {
        if c == '.' {
            let next_is_digit = text[bi + 1..]
                .chars()
                .next()
                .is_some_and(|d| d.is_ascii_digit());
            if next_is_digit {
                continue;
            }
            let mut end = bi + 1;
            while let Some(&(_, w)) = iter.peek() {
                if w.is_whitespace() {
                    end += w.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
            return (text[..bi].to_string(), Some(text[end..].to_string()));
        }
    }
    (text.to_string(), None)
}

pub fn _usage(text: &str, cut: Option<bool>) -> String {
    // 용법은 첫 문장에서 의사용 말을 뺀 앞부분만.
    // 첫 문장이 끝나지 않은 채 칸 길이를 다 채웠을 때만 잘렸다고 본다.
    let (first, rest) = _split_first_sentence(text);
    let cut = cut.unwrap_or(text.chars().count() >= USAGE_MAX - 1);
    let mut out = if rest.is_none() && cut {
        _trim_cut_usage(&first)
    } else {
        first
    };
    out = _DANGLING_PAREN.replace_all(&out, "").to_string();
    static ROSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\S+로서\s*").unwrap());
    out = ROSE.replace_all(&out, "").to_string();
    static COLON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*:\s*").unwrap());
    out = COLON.replace_all(&out, " ").to_string();
    static VERB: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\s*(?:경구)?(?:투여|복용)(?:한다|합니다|해요|하세요|하십시오)?$").unwrap()
    });
    if let Some(m) = VERB.find(&out) {
        out = out[..m.start()].to_string();
        static TAIL: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?:고|서|어|여|접|로|게|이|께|히)$").unwrap());
        let stripped = out.trim_end_matches([' ', ',', '(']);
        if TAIL.is_match(stripped) {
            out = format!("{stripped} 복용");
        }
    }
    out.trim_matches([' ', ',', '(']).to_string()
}

// 상호작용을 AI가 문장으로 쓰지 못하면 설명서 괄호 속 약 이름으로 만든다
static _DRUG_LIST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(([가-힣A-Za-z]+(?:,\s*[가-힣A-Za-z]+)+)(?:\s*등)?\)").unwrap());

pub fn _interaction_fallback(context: &str) -> Option<String> {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"상호작용:?").unwrap());
    static SEC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n- ").unwrap());
    let m = HEAD.find(context)?;
    let rest = &context[m.end()..];
    let end = SEC.find(rest).map(|e| e.start()).unwrap_or(rest.len());
    let body = &rest[..end];
    let names: Vec<String> = _DRUG_LIST
        .captures_iter(body)
        .map(|c| c[1].to_string())
        .collect();
    if names.is_empty() {
        return None;
    }
    // `(예, 케토코나졸, …)`의 `예`는 약 이름이 아니다
    let drugs: Vec<String> = names[0]
        .split(',')
        .map(|n| n.trim().to_string())
        .filter(|n| n != "예" && n != "등")
        .collect();
    if drugs.len() < 2 {
        return None;
    }
    let drugs = drugs[..drugs.len().min(4)].join(", ");
    Some(format!(
        "설명서에 {drugs} 등과 함께 쓸 때 주의하라고 적혀 있어요. 다른 약을 먹고 있다면 의사나 약사에게 알리세요."
    ))
}

// 낱말 칸의 최대 글자 수. 이 길이를 채운 칸은 잘렸을 수 있다
pub const TERM_MAX_EFFICACY: usize = 30;
pub const TERM_MAX_COMMON: usize = 15;
pub const TERM_MAX_SERIOUS: usize = 20;
// 설명서의 분류 제목
static _CATEGORY_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[가-힣A-Za-z]+\s*:\s*").unwrap());
// 조사로 끝난 조각 — 낱말이 아니라 문장이 잘린 것
static _PIECE_PARTICLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:이|가|을|를|의|에|은|는|과|와|및|또는|거나|이나|으로|부터|에서|하고|하며|하여|되어|되고|이며)$").unwrap()
});
// 심한 부작용으로만 보여 줄 말 (흔한 부작용에 넣지 않는다)
pub static _SERIOUS_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"쇼크|쇽|아나필락시스|혈소판|과립구|백혈구|폐렴|황달|간기능|간장애|간\s*손상|횡문근|스티븐스|독성표피|천식|호흡곤란|혈관부기|혈관부종|청색증|용혈|천공|위장출혈|저혈압|의식|경련|실신").unwrap()
});
// 쇼크·과민 반응 뒤 괄호 속 증상은 그 반응의 증상이지 흔한 부작용이 아니다
pub static _SERIOUS_PAREN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:쇼크|쇽|아나필락시스|과민증상|과민반응)[가-힣]{0,4}\(([^()]*)\)").unwrap()
});

// 낱말 칸을 이어 붙일 때 최대 글자 수
pub const TERM_LIMIT_EFFICACY: usize = 60;
pub const TERM_LIMIT_COMMON: usize = 25;
pub const TERM_LIMIT_SERIOUS: usize = 25;

pub fn cell_limits(
    key: &str,
    max_len: usize,
    limit: usize,
    limits: Option<&HashMap<String, usize>>,
) -> (usize, usize) {
    // `limits`를 주면 그 값을 쓰고, 이어 붙일 길이도 그만큼 넉넉하게 본다.
    match limits.and_then(|l| l.get(key)) {
        Some(&new_max) => (new_max, limit.max(new_max + 40)),
        None => (max_len, limit),
    }
}

fn term_max(key: &str) -> usize {
    match key {
        "efficacy" => TERM_MAX_EFFICACY,
        "serious_side_effects" => TERM_MAX_SERIOUS,
        _ => TERM_MAX_COMMON,
    }
}

fn term_limit(key: &str) -> usize {
    match key {
        "efficacy" => TERM_LIMIT_EFFICACY,
        "serious_side_effects" => TERM_LIMIT_SERIOUS,
        _ => TERM_LIMIT_COMMON,
    }
}

pub fn _terms(
    fields: &serde_json::Value,
    key: &str,
    plain_context: &str,
    context: &str,
    limits: Option<&HashMap<String, usize>>,
) -> Vec<String> {
    // 낱말 칸을 낱말 하나씩으로 다듬는다.
    static PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^()]*\)").unwrap());
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[,ㆍ·]").unwrap());
    static ASCII_ONLY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9 ]+$").unwrap());
    static TRAIL_ETC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*등$").unwrap());
    let unparen_context = PAREN.replace_all(plain_context, "").to_string();
    let mut out: Vec<String> = Vec::new();
    for item in _overview_items(fields, key, 6, context) {
        // 칸 길이를 다 채웠으면 끝이 잘렸다고 본다
        let (max_len, limit) = cell_limits(key, term_max(key), term_limit(key), limits);
        let (item, cut) = _complete_cut(&item, context, max_len, limit, false);
        // 괄호 덧말을 먼저 뺀다. 닫히지 않은 괄호는 그 앞에서 자른다
        let mut text = PAREN.replace_all(&item, "").to_string();
        let mut cut = cut;
        if let Some(i) = text.find('(') {
            text = text[..i].to_string();
            cut = false;
        }
        let mut pieces: Vec<String> = SPLIT.split(&text).map(|p| p.to_string()).collect();
        if cut && pieces.len() > 1 {
            pieces.pop();
        }
        for piece in pieces {
            let no_paren = piece.replace(')', "");
            let piece = TRAIL_ETC
                .replace_all(&_CATEGORY_HEAD.replace_all(no_paren.trim(), ""), "")
                .trim()
                .to_string();
            if (2..=term_limit(key)).contains(&piece.chars().count())
                && !ASCII_ONLY.is_match(&piece)
                && !(key != "efficacy" && _LABEL_WORDS.is_match(&piece))
                && !out.contains(&piece)
                && !_NOT_SYMPTOM.contains(&piece.as_str())
                && _PIECE_PARTICLE.find(&piece).is_none()
                && (_grounded_term(&piece, plain_context)
                    || _grounded_term(&piece, &unparen_context))
            {
                out.push(piece);
            }
        }
    }
    out
}

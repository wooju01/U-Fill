//! 요약과 긴 나열 줄이기 (요약 요청, 앞 답변 줄이기, 답의 긴 나열).
//!
//! `backend/app/rules/chat_guard/lists.py`를 그대로 옮긴다.
//
// REGEX-NOTE: `regex`는 게으른 수량자·후방탐색을 못 써서 아래 패턴은 뜻을 살려 바꿨다.
// - `_LIST_TAIL`: 게으른 `{0,2}?`·`\S+?`와 `(?<!또)는`을 못 써서 토큰을 앞에서부터 직접
//   맞추는 `_tail_of`로 대체했다 (앞 1~3토큰 + 조사 + 공백 차례, '또' 뒤 '는'은 조사로 안 봄).
//   이름 보존용 직역 패턴은 두지 않는다 (탐욕 수량자로 직역하면 다른 자리를 잘라 뜻이 달라진다).
// - `_CLAUSE_DONE`·`_PAREN_TEXT`·`_NO_SPACE`는 단순 패턴이라 직역했다.

use std::sync::LazyLock;

use regex::Regex;

use super::text::_sentence_parts;
use super::tone::{PARAGRAPH_GAP, sentence_topic};

// 앞 답변 요약: 4B는 요약을 시켜도 앞 답변을 거의 그대로 옮겨서(실측) 규칙으로 줄인다. 새 내용이 생길 수 없다.
pub const SUMMARY_TOPICS: &[&str] = &["효능", "부작용", "주의", "상호작용"];
pub const SUMMARY_LIST_ITEMS: usize = 3;
pub const SUMMARY_CONSULT: &str = "자세한 건 의사나 약사와 상담하세요.";

// 마지막 항목(세 낱말까지) + 조사 + 나머지. '신장애 분은'처럼 사람을 가리키면 줄이지 않는다 ('A, B, C 등은'이 어색해서)
const _TAIL_PARTICLES: &[&str] = &[
    "에", "을", "를", "이", "가", "은", "는", "과", "와", "으로", "로",
];

/// 나열 끝 조각을 찾는다 (머리말 최대 3토큰 + 조사 + 공백으로 시작하는 나머지).
fn _tail_of(part: &str) -> Option<(String, String, String)> {
    // 낱말 경계(바이트 위치)를 먼저 잰다.
    let tokens: Vec<(usize, usize)> = {
        let mut tokens = Vec::new();
        let mut start: Option<usize> = None;
        for (i, c) in part.char_indices() {
            if c.is_whitespace() {
                if let Some(s) = start.take() {
                    tokens.push((s, i));
                }
            } else if start.is_none() {
                start = Some(i);
            }
        }
        if let Some(s) = start {
            tokens.push((s, part.len()));
        }
        tokens
    };
    if tokens.is_empty() || tokens[0].0 != 0 {
        return None;
    }
    // 토큰을 앞에서부터 1~3개, 마지막 토큰은 앞에서부터 한 글자씩 늘리며 본다 (게으른 탐색과 같은 차례).
    for k in 1..=tokens.len().min(3) {
        let (tok_start, tok_end) = tokens[k - 1];
        for (i, c) in part[tok_start..tok_end].char_indices() {
            let head = &part[..tok_start + i + c.len_utf8()];
            let after = &part[tok_start + i + c.len_utf8()..];
            for particle in _TAIL_PARTICLES {
                if !after.starts_with(particle) {
                    continue;
                }
                // '(?<!또)는': 바로 앞 글자가 '또'면 '는'은 조사가 아니다.
                if *particle == "는" && head.ends_with('또') {
                    continue;
                }
                let rest = &after[particle.len()..];
                if rest
                    .chars()
                    .next()
                    .map(|c| c.is_whitespace())
                    .unwrap_or(false)
                {
                    return Some((head.to_string(), particle.to_string(), rest.to_string()));
                }
            }
        }
    }
    None
}

// '등'은 받침이 있어서 조사를 맞춘다 ('수유부는' → '등은')
pub const _AFTER_DEUNG: &[(&str, &str)] = &[
    ("는", "은"),
    ("가", "이"),
    ("를", "을"),
    ("와", "과"),
    ("로", "으로"),
];
pub const _PERSON_END: &[&str] = &["분", "환자", "사람"];
// 쉼표 앞 조각이 끝맺는 말로 끝남 (그 뒤 쉼표 조각은 나열이 아니다)
pub static _CLAUSE_DONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:요|다|고|며|면|서|지만|는데|니다|으나|어도|아도)[.!?]?\s*$").unwrap()
});

pub static _PAREN_TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^()]*\)").unwrap());

/// 괄호 바깥의 ', '에서만 나눈다.
pub fn _split_outside_parens(sentence: &str) -> Vec<String> {
    let bytes = sentence.as_bytes();
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = bytes[i];
        if ch == b'(' {
            depth += 1;
        } else if ch == b')' && depth > 0 {
            depth -= 1;
        }
        if depth == 0 && bytes[i..].starts_with(b", ") {
            parts.push(sentence[start..i].to_string());
            i += 2;
            start = i;
            continue;
        }
        i += 1;
    }
    parts.push(sentence[start..].to_string());
    parts
}

/// 'A, B, C, D, E 등의 부작용…'·'A, B, C, D에 사용돼요'처럼 긴 나열은 앞의 limit개만 남기고 '등'으로 줄인다.
///
/// 괄호 바깥 쉼표로 나눠 괄호 하나는 한 항목으로 본다 (실측: 메토트렉세이트 '쇽, 아나필락시스양 증상(냉감, 호흡곤란,
/// 혈압저하 등), 출혈성장염, …' 23개를 괄호 속 '등'에서 끝으로 보고 자르려다 괄호 짝이 깨져 줄이지 못함).
/// 바깥 항목이 모자라면 괄호 속 나열('(예, A, …, F)은')로 보고 예전처럼 쉼표마다 나눈다.
pub fn _shorten_list(sentence: &str, limit: usize) -> String {
    let mut parts = _split_outside_parens(sentence);
    let top = parts.len() > limit;
    if !top {
        parts = sentence.split(", ").map(|s| s.to_string()).collect();
    }
    if parts.len() <= limit {
        return sentence.to_string();
    }
    // 나열이 끝나는 조각: ' 등'이 있거나 조사로 다음 말에 이어지는 첫 조각. 그 뒤 쉼표 조각은 나열이 아니라 그대로 둔다
    // (실측: '…베라파밀, 퀴니딘 등 … 기대되지만, 그래도 의사나 약사와 상담하는 것이 좋아요'의 마지막 조각을 나열 끝으로 보고
    //  '…베라파밀 등과 상담하는 것이 좋아요'로 줄임)
    let opened = parts[0].chars().filter(|&c| c == '(').count()
        > parts[0].chars().filter(|&c| c == ')').count();

    // 괄호 속 말('오한(춥고 떨리는 증상)'의 '는')은 조사가 아니다. 괄호 속 나열이 닫히는 곳(')은')만 예외
    // (실측: 판콜에이내복액 효능 '…(콧물, …, 오한(춥고 떨리는 증상), …)의 완화'를 '…등은 증상), …'으로 줄임)
    let tail_of = |part: &str| -> Option<(String, String, String)> {
        let (head, particle, rest) = _tail_of(part)?;
        let opens = head.chars().filter(|&c| c == '(').count();
        let closes = head.chars().filter(|&c| c == ')').count();
        if opens == closes || (opened && opens == 0 && closes == 1 && head.ends_with(')')) {
            Some((head, particle, rest))
        } else {
            None
        }
    };

    let has_deung = |part: &str| -> bool {
        let target = if top {
            _PAREN_TEXT.replace_all(part, "").into_owned()
        } else {
            part.to_string()
        };
        target.contains(" 등")
    };

    let ends_list = |i: usize, part: &str| -> bool {
        if has_deung(part) {
            return true;
        }
        let m = match tail_of(part) {
            Some(m) => m,
            None => return false,
        };
        // 마지막 조각이 아니면 조사 뒤 말이 끝맺는 말('…사용되고', '…기대되지만')일 때만 나열 끝으로 본다
        // (실측: '…어지러움, 추위와 오한을 포함하는 한랭못견딤증, 마비, …'의 '추위와'를 나열 끝으로 보고
        //  '무력증 등과 오한을 포함하는 한랭못견딤증, …'으로 줄여 뒤의 20개가 그대로 남음)
        i == parts.len() - 1 || _CLAUSE_DONE.is_match(&m.2)
    };

    let mut end = parts.len() - 1;
    for (i, p) in parts.iter().enumerate().skip(1) {
        if ends_list(i, p) {
            end = i;
            break;
        }
    }
    if end < limit {
        return sentence.to_string();
    }
    let last = parts[end].clone();
    let tail = if has_deung(&last) {
        let start = if top {
            last.rfind(')').map(|i| i + 1).unwrap_or(0)
        } else {
            0
        };
        // 괄호 속 '등'이 아니라 바깥 '등'부터
        let idx = match last[start..].find(" 등") {
            Some(i) => i + start,
            None => return sentence.to_string(),
        };
        last[idx..].to_string()
    } else if let Some((head, particle, rest)) = tail_of(&last) {
        if _PERSON_END.iter().any(|e| head.ends_with(e)) {
            return sentence.to_string();
        }
        // 괄호 속 나열이면 닫는 괄호를 남긴다 ('(예, A, …, F)은' → '(예, A, …, E 등)은')
        let close = if head.ends_with(')') { ")" } else { "" };
        let fixed = _AFTER_DEUNG
            .iter()
            .find(|(k, _)| *k == particle)
            .map(|(_, v)| *v)
            .unwrap_or(particle.as_str());
        format!(" 등{close}{fixed}{rest}")
    } else {
        return sentence.to_string();
    };
    // '발치후 동통에 사용되는' → ' 등에 사용되는'
    let mut out = format!("{}{}", parts[..limit].join(", "), tail);
    for p in &parts[end + 1..] {
        out.push_str(", ");
        out.push_str(p);
    }
    // 괄호 속 나열을 잘라 괄호 짝이 깨지면 줄이지 않는다 (실측: 아나리바정 효능 '…근육통 등)에 사용해요')
    let balance = |s: &str| {
        s.chars().filter(|&c| c == '(').count() as i32
            - s.chars().filter(|&c| c == ')').count() as i32
    };
    if balance(&out) != balance(sentence) {
        return sentence.to_string();
    }
    out
}

/// 앞 답변을 주제(효능·부작용·주의·상호작용)마다 첫 문장 하나로 줄이고, 상담 안내로 끝낸다.
pub fn summarize(reply: &str) -> String {
    let sentences: Vec<String> = _sentence_parts(reply)
        .into_iter()
        .step_by(2)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let mut picked: Vec<(String, String)> = Vec::new();
    let mut consult: Option<String> = None;
    for sentence in &sentences {
        match sentence_topic(sentence) {
            Some("상담") => {
                if consult.is_none() {
                    consult = Some(sentence.clone());
                }
            }
            Some(topic)
                if SUMMARY_TOPICS.contains(&topic) && !picked.iter().any(|(t, _)| t == topic) =>
            {
                picked.push((topic.to_string(), sentence.clone()));
            }
            _ => {}
        }
    }
    let mut chosen: Vec<String> = SUMMARY_TOPICS
        .iter()
        .filter_map(|t| {
            picked
                .iter()
                .find(|(topic, _)| topic.as_str() == *t)
                .map(|(_, s)| _shorten_list(s, SUMMARY_LIST_ITEMS))
        })
        .collect();
    if chosen.is_empty() {
        chosen = sentences.iter().take(2).cloned().collect();
    }
    // 주제마다 문단을 나눈다 (한 덩어리로 보내면 읽기 힘듦)
    let mut out = chosen;
    match consult {
        Some(c) => out.push(_shorten_list(&c, SUMMARY_LIST_ITEMS)),
        None => out.push(SUMMARY_CONSULT.to_string()),
    }
    out.join(PARAGRAPH_GAP)
}

// 앞 답변 요약: 첫 문장(무슨 약인지)은 앞 답변 그대로, 부작용·조심할 사람은 AI가 고른 항목 중 앞 답변의
// 같은 주제 문장에 실제로 있는 것만 쓴다 (실측: AI가 부작용 '출혈'을 조심할 사람 칸에 넣음, 약 이름만 적어 '프라네어캡슐이에요.').
pub const SUMMARY_SIDE_EFFECTS: usize = 3;
pub const SUMMARY_AVOID: usize = 2;
pub static _NO_SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

pub fn _sentences(reply: &str) -> Vec<String> {
    _sentence_parts(reply)
        .into_iter()
        .step_by(2)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// AI가 고른 항목 중 text에 실제로 있는 것만 (띄어쓰기는 무시).
pub fn _clean_items(items: &[String], text: &str, limit: usize) -> Vec<String> {
    let plain: String = _NO_SPACE.replace_all(text, "").into_owned();
    let mut kept = Vec::new();
    for item in items {
        let item = item
            .trim_matches(|c| c == ' ' || c == '.' || c == ',' || c == '\'' || c == '"')
            .to_string();
        if item.chars().count() >= 2 {
            let flat: String = _NO_SPACE.replace_all(&item, "").into_owned();
            if plain.contains(&flat) && !kept.contains(&item) {
                kept.push(item);
            }
        }
        if kept.len() >= limit {
            break;
        }
    }
    kept
}

/// AI가 고른 항목과 앞 답변으로 만드는 요약에 쓰는 필드.
#[derive(Debug, Clone, Default)]
pub struct SummaryFields {
    pub side_effects: Vec<String>,
    pub avoid: Vec<String>,
}

/// AI가 고른 항목(side_effects, avoid)과 앞 답변의 첫 문장으로 요약을 만든다. 고른 항목이 하나도 없으면 None.
pub fn compose_summary(fields: Option<&SummaryFields>, previous: &str) -> Option<String> {
    let fields = fields?;
    let sentences = _sentences(previous);
    let by_topic = |topics: &[&str]| -> String {
        sentences
            .iter()
            .filter(|s| {
                sentence_topic(s)
                    .map(|t| topics.contains(&t))
                    .unwrap_or(false)
            })
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let side_effects = _clean_items(
        &fields.side_effects,
        &by_topic(&["부작용"]),
        SUMMARY_SIDE_EFFECTS,
    );
    let avoid = _clean_items(&fields.avoid, &by_topic(&["주의", "상담"]), SUMMARY_AVOID);
    if side_effects.is_empty() && avoid.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    if let Some(first) = sentences.iter().find(|s| sentence_topic(s) == Some("효능")) {
        out.push(_shorten_list(first, SUMMARY_LIST_ITEMS));
    }
    if !side_effects.is_empty() {
        out.push(format!(
            "대표적인 부작용은 {} 등이에요.",
            side_effects.join(", ")
        ));
    }
    if !avoid.is_empty() {
        out.push(format!(
            "{}에 해당하는 분은 먹기 전에 꼭 의사나 약사와 상의하세요.",
            avoid.join(", ")
        ));
    }
    // 앞 답변의 상호작용 문장도 하나 남긴다
    if let Some(interaction) = sentences
        .iter()
        .find(|s| sentence_topic(s) == Some("상호작용"))
    {
        out.push(_shorten_list(interaction, SUMMARY_LIST_ITEMS));
    }
    if avoid.is_empty() {
        out.push(SUMMARY_CONSULT.to_string());
    }
    // 주제마다 문단을 나눈다 (한 덩어리로 보내면 읽기 힘듦)
    Some(out.join(PARAGRAPH_GAP))
}

// 답변의 나열은 5개까지 (4B가 '중요한 것 3~5개' 지시를 어기고 설명서의 부작용 29개를 한 문장에 옮김 — 실측)
pub const ANSWER_LIST_ITEMS: usize = 5;

pub fn shorten_answer_list(sentence: &str) -> String {
    _shorten_list(sentence, ANSWER_LIST_ITEMS)
}

pub fn shorten_answer_lists(reply: &str) -> String {
    _sentence_parts(reply)
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            if i % 2 == 0 {
                shorten_answer_list(&p)
            } else {
                p
            }
        })
        .collect()
}

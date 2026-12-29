//! 항목별 정리: 칸을 줄로 만들고, 항목별 정리 답을 요약한다.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::rules::chat_guard::lists::SUMMARY_CONSULT;
use crate::rules::chat_guard::overview_cells::{
    _AVOID_PART, _CAUTION_PART, _NOT_PERSON_END, _OVERVIEW_GROUPS, _SERIOUS_PAREN, _SERIOUS_WORDS,
    _complete_cut, _grounded_phrase, _interaction_fallback, _overview_items, _part, _person,
    _person_pieces, _plain, _safe_sentence, _terms, _ungrounded_amounts, _usage, OVERVIEW_LABELS,
    OVERVIEW_LINE, OVERVIEW_MIN_LINES, PERSON_LIMIT, PERSON_MAX, SERIOUS_NOTE, USAGE_LIMIT,
    USAGE_MAX, USAGE_NOTE, cell_limits,
};
use crate::rules::chat_guard::patient::to_patient_voice;
use crate::rules::chat_guard::safety::ungrounded_numbers;
use crate::rules::chat_guard::text::_has_batchim;
use crate::rules::chat_guard::tone::PARAGRAPH_GAP;

fn overview_label(key: &str) -> &str {
    OVERVIEW_LABELS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| *v)
        .unwrap_or(key)
}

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

pub fn _overview_line(
    key: &str,
    fields: &serde_json::Value,
    context: &str,
    plain_context: &str,
    prescription: bool,
    limits: Option<&HashMap<String, usize>>,
) -> Option<String> {
    if key == "efficacy" || key == "common_side_effects" || key == "serious_side_effects" {
        let mut terms = _terms(fields, key, plain_context, context, limits);
        if key == "common_side_effects" {
            // 심한 부작용 칸에 있거나 심한 증상이면 흔한 부작용에서 뺀다
            let serious = _terms(
                fields,
                "serious_side_effects",
                plain_context,
                context,
                limits,
            );
            let serious_parens: String = _SERIOUS_PAREN
                .find_iter(plain_context)
                .map(|m| m.as_str().to_string())
                .collect::<Vec<_>>()
                .join(" ");
            terms.retain(|t| {
                !serious.contains(t)
                    && _SERIOUS_WORDS.find(t).is_none()
                    && !serious_parens.contains(&_plain(t))
            });
        }
        if terms.is_empty() {
            return None;
        }
        if key == "efficacy" {
            return Some(format!(
                "{}에 쓰는 약이에요.",
                terms[..terms.len().min(4)].join(", ")
            ));
        }
        if key == "common_side_effects" {
            return Some(format!("{} 등", terms[..terms.len().min(6)].join(", ")));
        }
        return Some(format!(
            "{} 등. {SERIOUS_NOTE}",
            terms[..terms.len().min(4)].join(", ")
        ));
    }
    if key == "usage" {
        let raw = _overview_items(fields, key, 1, "")
            .into_iter()
            .next()
            .unwrap_or_default();
        let (max_len, limit) = cell_limits(key, USAGE_MAX, USAGE_LIMIT, limits);
        let (text, cut) = _complete_cut(&raw, context, max_len, limit, true);
        let usage_text = _usage(&text, Some(cut));
        if usage_text.is_empty()
            || !usage_text.chars().any(|c| c.is_ascii_digit())
            || !ungrounded_numbers(&usage_text, context).is_empty()
        {
            return None;
        }
        // 설명서를 옮긴다고 말하므로 복용량은 설명서와 같아야 한다
        if !_ungrounded_amounts(&usage_text, context).is_empty() {
            return None;
        }
        if !_grounded_phrase(&usage_text, plain_context) {
            return None;
        }
        return Some(format!(
            "설명서에는 \"{usage_text}\"라고 적혀 있어요. {USAGE_NOTE}"
        ));
    }
    if key == "avoid" || key == "caution" {
        // 먹으면 안 되는 사람은 `투여하지 말 것` 부분에, 조심할 사람은 `신중히 투여` 부분에 있어야 한다
        let head = if key == "avoid" {
            &_AVOID_PART
        } else {
            &_CAUTION_PART
        };
        let part = _plain(&_part(head, context, key));
        if part.is_empty() {
            return None;
        }
        let mut people: Vec<String> = Vec::new();
        let (max_len, limit) = cell_limits(key, PERSON_MAX, PERSON_LIMIT, limits);
        let items: Vec<(String, bool)> = _overview_items(fields, key, 3, context)
            .into_iter()
            .map(|item| _complete_cut(&item, context, max_len, limit, false))
            .collect();
        for person in items
            .iter()
            .flat_map(|(item, cut)| _person_pieces(item, Some(*cut)))
            .map(|piece| _person(&piece))
        {
            if person.chars().count() >= 2
                && _NOT_PERSON_END.find(&person).is_none()
                && !people.contains(&person)
                && _grounded_phrase(&person, &part)
                && ungrounded_numbers(&person, context).is_empty()
                && to_patient_voice(&person).is_some()
            {
                people.push(person);
            }
        }
        if people.is_empty() {
            return None;
        }
        return Some(people[..people.len().min(6)].join(", "));
    }
    let limit = match key {
        "key_points" => 2,
        "interactions" => 2,
        "special" => 3,
        _ => 3,
    };
    let mut sentences: Vec<String> = Vec::new();
    for item in _overview_items(fields, key, limit, context) {
        if !_grounded_phrase(&item, plain_context) {
            continue;
        }
        if let Some(safe) = _safe_sentence(&item, context, prescription)
            && !sentences.contains(&safe)
        {
            sentences.push(safe);
        }
    }
    if sentences.is_empty() && key == "interactions" {
        return _interaction_fallback(context);
    }
    if sentences.is_empty() {
        return None;
    }
    Some(sentences.join(" "))
}

pub fn compose_overview(
    fields: Option<&serde_json::Value>,
    context: &str,
    prescription: bool,
    title: Option<&str>,
    consult: bool,
    limits: Option<&HashMap<String, usize>>,
) -> Option<String> {
    // AI가 채운 칸으로 `- **효능**: …` 목록 줄을 만든다. 근거로 확인된 줄이 2개 미만이면 None.
    // `limits`: 칸마다 실제로 건 글자 수 제한. 길이를 다 채운 칸은 잘렸다고 보고 원문에서 잇거나 끝 조각을 뺀다.
    let fields = fields?;
    let plain_context = _plain(context);
    let mut groups: Vec<String> = Vec::new();
    let mut count = 0;
    for group in _OVERVIEW_GROUPS {
        let mut lines: Vec<String> = Vec::new();
        for key in *group {
            if let Some(line) =
                _overview_line(key, fields, context, &plain_context, prescription, limits)
            {
                lines.push(format!("- **{}**: {line}", overview_label(key)));
            }
        }
        count += lines.len();
        if !lines.is_empty() {
            groups.push(lines.join("\n"));
        }
    }
    if count < OVERVIEW_MIN_LINES {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    if let Some(t) = title {
        parts.push(t.to_string());
    }
    parts.extend(groups);
    if consult {
        parts.push(SUMMARY_CONSULT.to_string());
    }
    Some(parts.join(PARAGRAPH_GAP))
}

pub fn is_overview_reply(reply: &str) -> bool {
    OVERVIEW_LINE.find_iter(reply).count() >= OVERVIEW_MIN_LINES
}

// ` 등` 앞에서 자른다.
fn _first_items(value: &str, n: usize) -> String {
    let mut cut = value.len();
    let mut from = 0;
    while let Some(pos) = value[from..].find(" 등") {
        let abs = from + pos;
        let after = &value[abs + 4..];
        let next = after.chars().next();
        if next.is_none() || next.is_some_and(|c| c == '.' || c.is_whitespace()) {
            cut = abs;
            break;
        }
        from = abs + 1;
    }
    value[..cut]
        .split(',')
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
        .take(n)
        .collect::<Vec<_>>()
        .join(", ")
}

fn _first_sentence(value: &str) -> String {
    split_gap(value)
        .first()
        .cloned()
        .unwrap_or_default()
        .trim()
        .to_string()
}

pub fn _topic_josa(word: &str) -> &'static str {
    let last = word.chars().last().unwrap_or(' ');
    if ('가'..='힣').contains(&last) && _has_batchim(last) {
        "은"
    } else {
        "는"
    }
}

// 여러 약 답변에서 약마다 붙인 머리줄
static _DRUG_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\[(.+?)\]$").unwrap());
pub const SUMMARY_MULTI_LINES: usize = 3;

fn _summary_sentences(block: &str) -> Vec<String> {
    let mut lines: HashMap<String, String> = HashMap::new();
    for caps in OVERVIEW_LINE.captures_iter(block) {
        lines.insert(caps[1].to_string(), caps[2].to_string());
    }
    let mut out = Vec::new();
    if let Some(v) = lines.get("효능") {
        out.push(v.clone());
    }
    if let Some(v) = lines.get("흔한 부작용") {
        out.push(format!("흔한 부작용은 {} 등이에요.", _first_items(v, 3)));
    }
    if let Some(v) = lines.get("드물지만 심한 부작용") {
        out.push(format!(
            "드물게 {} 같은 심한 부작용이 있을 수 있어요.",
            _first_items(v, 2)
        ));
    }
    if let Some(v) = lines.get("먹으면 안 되는 사람") {
        let first = _first_items(v, 1);
        let josa = _topic_josa(&first);
        out.push(format!("{first}{josa} 먹으면 안 돼요."));
    }
    if let Some(v) = lines.get("꼭 알아 둘 것") {
        out.push(_first_sentence(v));
    }
    if let Some(v) = lines.get("같이 먹을 때 주의") {
        out.push(_first_sentence(v));
    }
    out
}

pub fn summarize_overview(reply: &str) -> Option<String> {
    // 항목별 정리 답변을 줄마다 한 문장으로 줄인다. 문단마다 한 문장, 2~8문단.
    // 여러 약 답변이면 약마다 한 문단(핵심 3문장).
    let heads: Vec<(usize, usize, String)> = _DRUG_HEAD
        .captures_iter(reply)
        .map(|c| {
            let m = c.get(0).unwrap();
            (m.start(), m.end(), c[1].to_string())
        })
        .collect();
    let mut out: Vec<String> = Vec::new();
    if !heads.is_empty() {
        for (i, (_, end, name)) in heads.iter().enumerate() {
            let next_start = heads.get(i + 1).map(|(s, _, _)| *s).unwrap_or(reply.len());
            let block = &reply[*end..next_start];
            let sentences: Vec<String> = _summary_sentences(block)
                .into_iter()
                .take(SUMMARY_MULTI_LINES)
                .collect();
            if !sentences.is_empty() {
                out.push(format!("[{name}]\n{}", sentences.join(" ")));
            }
        }
    } else {
        out = _summary_sentences(reply).into_iter().take(7).collect();
    }
    if out.is_empty() {
        return None;
    }
    out.push(SUMMARY_CONSULT.to_string());
    Some(out.join(PARAGRAPH_GAP))
}

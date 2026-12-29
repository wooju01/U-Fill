// REGEX-NOTE: `regex` 크레이트는 전후방탐색을 지원하지 않는다. 원본의
// `_ALCOHOL_IN_LABEL`·`_ALCOHOL_IN_REPLY`에 붙은 `(?<![가-힣])술(?=...)`
// 경계와 `_food_in`의 `(?=...)` 경계는 `food_in`·`alcohol_in_label`에서
// 앞뒤 글자를 직접 확인해 동등하게 구현한다.

//! 질문한 음식이 찾은 자료에 없을 때 (음식 데이터는 넣지 않기로 함).

use std::sync::LazyLock;

use regex::Regex;

use crate::rules::chat_guard::safety::{_LEADING_JOIN, _drop_sentences, SAFETY_NOTE};
use crate::rules::chat_guard::text::_has_batchim;

// 약이 아닌 음식 낱말 (식약처 약 이름 검색에서도 뺀다)
pub const FOOD_WORDS: &[&str] = &[
    "자몽", "우유", "커피", "콜라", "주스", "녹차", "맥주", "소주", "술", "음식",
];
static _ALCOHOL_FOODS: &[&str] = &["술", "맥주", "소주"];
static _CAFFEINE_FOODS: &[&str] = &["커피", "콜라", "녹차"];

// 낱말 뒤에 올 수 있는 조사·문장 기호 (`이랑` 포함).
fn _boundary_after(rest: &str) -> bool {
    if rest.is_empty() || rest.starts_with("이랑") {
        return true;
    }
    let c = rest.chars().next().unwrap();
    matches!(
        c,
        '을' | '를'
            | '이'
            | '가'
            | '은'
            | '는'
            | '과'
            | '와'
            | '랑'
            | '도'
            | '의'
            | '에'
            | '·'
            | ','
            | '.'
            | ')'
    ) || c.is_whitespace()
}

fn _food_in(word: &str, text: &str) -> bool {
    let mut from = 0;
    while let Some(pos) = text[from..].find(word) {
        if _boundary_after(&text[from + pos + word.len()..]) {
            return true;
        }
        from += pos + word.len();
    }
    false
}

// `알코올|알콜|음주|(?<![가-힣])술(?=[을이은과와에도\s·,)]|$)`과 동등하게 찾는다.
fn alcohol_in_label(context: &str) -> bool {
    if context.contains("알코올") || context.contains("알콜") || context.contains("음주") {
        return true;
    }
    let chars: Vec<(usize, char)> = context.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].1 == '술'
            && (i == 0 || !('가'..='힣').contains(&chars[i - 1].1))
            && (i + 1 >= chars.len()
                || matches!(
                    chars[i + 1].1,
                    '을' | '이' | '은' | '과' | '와' | '에' | '도' | '·' | ',' | ')' | ']'
                )
                || chars[i + 1].1.is_whitespace())
        {
            return true;
        }
        i += 1;
    }
    false
}

pub fn missing_foods(question: &str, context: &str) -> Vec<String> {
    // 질문에 나온 음식 중 찾은 자료에 없는 것.
    // 술 종류는 자료에 알코올·음주가, 커피·콜라·녹차는 카페인이 있으면 있는 것으로 본다.
    let mut words: Vec<&str> = FOOD_WORDS
        .iter()
        .filter(|w| **w != "음식")
        .copied()
        .collect();
    words.sort();
    let mut out = Vec::new();
    for word in words {
        if !_food_in(word, question) || context.contains(word) {
            continue;
        }
        if _ALCOHOL_FOODS.contains(&word) && alcohol_in_label(context) {
            continue;
        }
        // 설명서는 커피·콜라·녹차 대신 `카페인`으로 적는 경우가 많다
        if _CAFFEINE_FOODS.contains(&word) && context.contains("카페인") {
            continue;
        }
        out.push(word.to_string());
    }
    out
}

pub fn label_mentions_alcohol(context: &str) -> bool {
    // 찾은 자료에 술(알코올·음주) 주의가 있는지.
    alcohol_in_label(context)
}

// AI가 음식을 말해도 남겨 두는 문장: `자료에 없다`는 말, 약사에게 확인하라는 말
static _FOOD_NO_INFO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:내용|정보|이야기|언급)[이은가는]?\s*(?:없|나와\s*있지|적혀\s*있지)|(?:나와|적혀)\s*있지\s*않").unwrap()
});
static _FOOD_ASK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:약사|의사).*(?:확인|상의|상담|물어)").unwrap());
static _ALCOHOL_IN_REPLY_WORDS: &[&str] = &["알코올", "알콜", "음주"];

fn alcohol_in_reply(reply: &str) -> bool {
    if _ALCOHOL_IN_REPLY_WORDS.iter().any(|w| reply.contains(w)) {
        return true;
    }
    alcohol_in_label(reply)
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

pub fn _josa_wa(word: &str) -> &'static str {
    let last = word.chars().last().unwrap_or(' ');
    if ('가'..='힣').contains(&last) && _has_batchim(last) {
        "과"
    } else {
        "와"
    }
}

pub fn drop_missing_food_claims(reply: &str, question: &str, context: &str) -> String {
    // 자료에 없는 음식(콜라 등)을 말한 문장은 빼고, 맨 앞에 `자료에 그 음식 이야기가 없다`를 둔다.
    let foods = missing_foods(question, context);
    if foods.is_empty() {
        return reply.to_string();
    }
    let (mut reply, _) = _drop_sentences(reply, |sentence| {
        if !foods.iter().any(|f| _food_in(f, sentence)) {
            return false;
        }
        !(_FOOD_NO_INFO.is_match(sentence) || _FOOD_ASK.is_match(sentence))
    });
    let joined = foods.join("·");
    let sentences = split_gap(&reply);
    let said_none = sentences
        .iter()
        .step_by(2)
        .any(|x| _FOOD_NO_INFO.is_match(x) && foods.iter().any(|f| _food_in(f, x)));
    let said_ask = sentences
        .iter()
        .step_by(2)
        .any(|x| _FOOD_ASK.is_match(x) && foods.iter().any(|f| _food_in(f, x)));
    let mut head = String::new();
    if !said_none {
        head = format!("찾은 약 설명서에는 {joined}에 대한 내용이 없어요.");
        if alcohol_in_label(context)
            && alcohol_in_reply(&reply)
            && !foods.iter().any(|f| _ALCOHOL_FOODS.contains(&f.as_str()))
        {
            head.push_str(" 대신 설명서에는 술(알코올)에 대한 주의가 있어요.");
        }
    }
    let tail = if said_ask {
        String::new()
    } else {
        format!(
            "{joined}{} 같이 먹어도 되는지는 약사에게 확인해 주세요.",
            _josa_wa(&joined)
        )
    };
    if !head.is_empty() {
        // 앞 문장이 빠져 남은 이음말(`하지만 알코올은…`)을 뗀다
        reply = _LEADING_JOIN.replace(&reply, "").to_string();
    }
    // `괜찮다` 단정을 빼며 붙은 안내는 음식 안내(약사 확인)와 겹치므로 뺀다
    reply = reply.replace(SAFETY_NOTE, "").trim().to_string();
    [head, reply, tail]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

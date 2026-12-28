// REGEX-NOTE: `regex` 크레이트는 전후방탐색을 지원하지 않는다. 원본의
// `_SIDE_EFFECT_LINE`에 붙은 `(?=^- |\Z)` 경계는 `_side_effect_bodies`에서
// 다음 `^- ` 줄까지 직접 잘라 동등하게 구현했고, `_CLAUSE_SPLIT`의
// `(?<=다)\.`는 `_split_clauses`에서 앞 글자가 `다`인 마침표로 직접 나눈다.
// 나머지 패턴은 원본 문자열 그대로 컴파일한다.

//! 근거 확인: 근거에 없는 나열 항목 떼기, 심한 부작용 원문 붙이기, 물은 항목이 자료에 없을 때.

use std::sync::LazyLock;

use regex::Regex;

use crate::rules::chat_guard::safety::_drop_sentences;
use crate::rules::chat_guard::text::{_has_batchim, _plain_name};

// 나열 항목 근거 검사: `A, B, C 등`처럼 3개 이상 나열한 문장은 항목마다 근거에 있어야 한다.
pub const UNVERIFIED_NOTE: &str =
    "찾은 자료에서 확인되지 않은 내용은 뺐어요. 약 설명서를 보시거나 의사·약사에게 확인해 주세요.";
pub const _LIST_MIN_ITEMS: usize = 3;
// 항목 끝의 조사·`이에요/입니다`
static _ITEM_END: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:\s*등.*|이에요|예요|에요|입니다|이고|이며|이나|나|과|와|이|가|을|를|은|는|의|도)$",
    )
    .unwrap()
});
// 쉼표 앞이 나열 항목이 아니라 이어지는 말로 끝남
static _CLAUSE_END: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:면|는데|은데|ㄴ데|지만|니까|라서|어서|아서|해서|하고|이고|으며|에는|때는)$")
        .unwrap()
});
// 내 약·내 기록 도구가 약 이름 뒤에 붙이는 효능 괄호 — 나열 항목이 아니다
static _EFFICACY_NOTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\(효능\s*:[^()]*\)").unwrap());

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

pub fn _list_items(sentence: &str) -> Vec<String> {
    let sentence = _EFFICACY_NOTE.replace_all(sentence, "");
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[,(]|\)").unwrap());
    let parts: Vec<String> = SPLIT
        .split(&sentence)
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() < _LIST_MIN_ITEMS {
        return Vec::new();
    }
    let first = parts[0].split_whitespace().last().unwrap_or("").to_string();
    let mut items: Vec<String> = Vec::new();
    if _CLAUSE_END.find(&first).is_none() {
        items.push(first);
    }
    // 마지막 항목은 ` 등` 앞까지, 없으면 첫 낱말
    let last = &parts[parts.len() - 1];
    let tail = match last.find(" 등") {
        Some(pos) if last[..pos].split_whitespace().count() <= 5 => last[..pos].to_string(),
        _ => last.split_whitespace().next().unwrap_or("").to_string(),
    };
    items.extend(parts[1..parts.len() - 1].iter().cloned());
    items.push(tail);
    let mut cleaned: Vec<String> = Vec::new();
    for item in items {
        let mut item = item;
        for _ in 0..2 {
            item = _ITEM_END.replace_all(&item, "").to_string();
            item = item.trim().trim_matches([' ', '.']).to_string();
        }
        if item.chars().count() >= 2 {
            cleaned.push(item);
        }
    }
    if cleaned.len() >= _LIST_MIN_ITEMS {
        cleaned
    } else {
        Vec::new()
    }
}

pub fn _grounded_item(item: &str, plain: &str) -> bool {
    // 띄어쓰기와 `의`는 무시하고, 3글자 이상이면 끝 글자 하나는 달라도 같은 말로 본다.
    let word = _plain_name(item);
    if word.is_empty() {
        return false;
    }
    if plain.contains(&word) {
        return true;
    }
    let no_ui_word = word.replace('의', "");
    let no_ui_plain = plain.replace('의', "");
    if no_ui_plain.contains(&no_ui_word) {
        return true;
    }
    if word.chars().count() < 3 {
        return false;
    }
    let chars: Vec<char> = word.chars().collect();
    let front: String = chars[..chars.len() - 1].iter().collect();
    let back: String = chars[1..].iter().collect();
    plain.contains(&front) || plain.contains(&back)
}

pub fn ungrounded_list_items(sentence: &str, context: &str) -> Vec<String> {
    // 나열한 항목 중 근거에 없는 것.
    let plain = _plain_name(context);
    _list_items(sentence)
        .into_iter()
        .filter(|item| !_grounded_item(item, &plain))
        .collect()
}

// 나열 맨 앞 항목 앞의 말이 주어·부사로 끝남 — 그때만 맨 앞 항목을 뗄 수 있다
static _BEFORE_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|(?:은|는|이|가|도|로는|에는|에서는|게|으로)\s+)$").unwrap());

pub fn _item_pattern(item: &str) -> Regex {
    let escaped: Vec<String> = _plain_name(item)
        .chars()
        .map(|c| regex::escape(&c.to_string()))
        .collect();
    Regex::new(&escaped.join(r"\s*")).unwrap()
}

pub fn trim_ungrounded_list(sentence: &str, context: &str) -> Option<String> {
    // 나열에서 근거에 없는 항목만 뗀다. 고칠 게 없으면 그대로, 떼기 어렵거나
    // 모두 근거에 없으면 None(문장째 뺌).
    let items = _list_items(sentence);
    let bad = ungrounded_list_items(sentence, context);
    if bad.is_empty() {
        return Some(sentence.to_string());
    }
    if bad.len() >= items.len() {
        return None;
    }
    let out = _remove_items(sentence, &bad)?;
    if out.is_empty() || !ungrounded_list_items(&out, context).is_empty() {
        return None;
    }
    Some(out)
}

pub fn _remove_items(sentence: &str, items: &[String]) -> Option<String> {
    // 나열에서 항목들을 쉼표와 함께 뗀다. 떼기 어려우면 None.
    static AFTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*,\s*").unwrap());
    static BEFORE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r",\s*$").unwrap());
    let mut out = sentence.to_string();
    for item in items {
        let m = _item_pattern(item).find(&out)?;
        let m_start = m.start();
        let m_end = m.end();
        let after = AFTER.find(&out[m_end..]).map(|a| a.end());
        let before = BEFORE.find(&out[..m_start]).map(|b| (b.start(), b.end()));
        if let Some(after_len) = after
            && (before.is_some() || _BEFORE_HEAD.is_match(&out[..m_start]))
        {
            out = format!("{}{}", &out[..m_start], &out[m_end + after_len..]);
        } else if let Some((b_start, _)) = before {
            out = format!("{}{}", &out[..b_start], &out[m_end..]);
        } else {
            return None;
        }
    }
    Some(out)
}

pub fn drop_ungrounded_lists(reply: &str, context: &str) -> (String, bool) {
    // 근거에 없는 항목은 나열에서 떼고, 떼기 어려우면 문장을 뺀다.
    let parts = split_gap(reply);
    let mut kept: Vec<String> = Vec::new();
    let mut changed = false;
    let mut i = 0;
    while i < parts.len() {
        let sentence = &parts[i];
        let gap = parts.get(i + 1).cloned().unwrap_or_default();
        let fixed = trim_ungrounded_list(sentence, context);
        if fixed.as_deref() != Some(sentence.as_str()) {
            changed = true;
        }
        if let Some(f) = fixed {
            kept.push(format!("{f}{gap}"));
        }
        i += 2;
    }
    (kept.concat().trim().to_string(), changed)
}

// 부작용을 물었는데 설명서에 `치명·쇼크` 같은 말이 붙은 심한 부작용이 있고
// AI가 그걸 말하지 않으면 원문을 붙인다
static _SEVERITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"치명|쇼크|쇽|아나필락시스|중대한|사망").unwrap());
pub const _SERIOUS_QUOTE_MAX: usize = 45;
static _DENIED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:않|없)[가-힣]*다$|보고되지|드물지\s*않").unwrap());

// 설명서 부작용 항목들의 본문 (`- 부작용:` 뒤에서 다음 `^- ` 줄까지).
fn _side_effect_bodies(context: &str) -> Vec<String> {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^- 부작용:").unwrap());
    static NEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^- ").unwrap());
    let mut bodies = Vec::new();
    for m in HEAD.find_iter(context) {
        let rest = &context[m.end()..];
        let end = NEXT.find(rest).map(|e| e.start()).unwrap_or(rest.len());
        bodies.push(rest[..end].to_string());
    }
    bodies
}

// `,`·`:`·`;`·줄바꿈·`(1)`·`3)`·`다.`에서 나눈다.
fn _split_clauses(s: &str) -> Vec<String> {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let (bi, c) = chars[i];
        let mut end: Option<usize> = None;
        if c == ',' || c == ':' || c == ';' || c == '\n' {
            end = Some(bi + c.len_utf8());
        } else if c == '(' {
            let mut j = i + 1;
            while j < chars.len() && chars[j].1.is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && j < chars.len() && chars[j].1 == ')' {
                end = Some(chars[j].0 + 1);
            }
        } else if c.is_ascii_digit() {
            let mut j = i;
            while j < chars.len() && chars[j].1.is_ascii_digit() {
                j += 1;
            }
            if j < chars.len() && chars[j].1 == ')' {
                end = Some(chars[j].0 + 1);
            }
        } else if c == '.' && i > 0 && chars[i - 1].1 == '다' {
            end = Some(bi + 1);
        }
        if let Some(e) = end {
            out.push(s[start..bi].to_string());
            start = e;
            // 소비한 구분자만큼 건너뛴다
            while i < chars.len() && chars[i].0 < e {
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    out.push(s[start..].to_string());
    out
}

pub fn serious_side_effect_quote(context: &str) -> Option<String> {
    // 설명서 부작용 항목에서 심각도 말이 붙은 첫 구절.
    // REGEX-NOTE: 원본 `\((?!\d+\))([^()]*)\)`의 전방탐색은 Rust에서 못 쓰므로
    // 괄호를 전부 매치한 뒤 숫자만 든 괄호는 코드에서 되살린다.
    static PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([^()]*)\)").unwrap());
    static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+$").unwrap());
    static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new("\x00(\\d+)\x00").unwrap());
    static STRIP: LazyLock<Regex> = LazyLock::new(|| Regex::new("\x00\\d+\x00|\\(.*").unwrap());
    static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    static TRAIL_ETC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*등$").unwrap());
    for body in _side_effect_bodies(context) {
        // 괄호 속 쉼표에서 나누지 않도록 괄호를 먼저 꺼내 둔다
        let mut parens: Vec<String> = Vec::new();
        let flat = PAREN
            .replace_all(&body, |caps: &regex::Captures| {
                if DIGITS.is_match(&caps[1]) {
                    return caps[0].to_string();
                }
                parens.push(caps[1].to_string());
                format!("\x00{}\x00", parens.len() - 1)
            })
            .to_string();
        for clause in _split_clauses(&flat) {
            let mut inside: Vec<String> = Vec::new();
            for caps in MARK.captures_iter(&clause) {
                if let Ok(idx) = caps[1].parse::<usize>()
                    && let Some(p) = parens.get(idx)
                {
                    inside.push(p.clone());
                }
            }
            let clause = WS
                .replace_all(&STRIP.replace_all(&clause, ""), " ")
                .trim()
                .trim_matches([' ', '.', '·', '-'])
                .to_string();
            // 심한 부작용이 없다는 구절은 뺀다
            if _SEVERITY.find(&clause).is_some()
                && (2..=_SERIOUS_QUOTE_MAX).contains(&clause.chars().count())
                && _DENIED.find(&clause).is_none()
            {
                let items: Vec<String> = inside
                    .first()
                    .map(|first| {
                        first
                            .split(',')
                            .take(2)
                            .map(|x| TRAIL_ETC.replace_all(x.trim(), "").to_string())
                            .filter(|x| !x.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                if items.is_empty() {
                    return Some(clause);
                }
                return Some(format!("{}({} 등)", clause, items.join(", ")));
            }
        }
    }
    None
}

pub fn ensure_serious_side_effect(reply: &str, context: &str) -> String {
    // 심한 부작용 구절의 핵심 낱말이 답에 없으면 원문 한 줄을 붙인다.
    let Some(quote) = serious_side_effect_quote(context) else {
        return reply.to_string();
    };
    static PAREN_TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(.*").unwrap());
    let no_paren = PAREN_TAIL.replace_all(&quote, "");
    let last = no_paren.split_whitespace().last().unwrap_or("").to_string();
    let key = if last == "증상" || last == "반응" {
        _SEVERITY
            .find(&quote)
            .map(|m| m.as_str().to_string())
            .unwrap_or(last)
    } else {
        last
    };
    let covered = if key == "쇼크" || key == "쇽" {
        static SHOCK: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"쇼크|쇽|아나필락시스").unwrap());
        SHOCK.find(reply).is_some()
    } else {
        reply.contains(&key)
    };
    if covered {
        return reply.to_string();
    }
    let tail_char = quote.trim_end_matches(')').chars().last().unwrap_or(' ');
    let particle = if ('가'..='힣').contains(&tail_char) && _has_batchim(tail_char) {
        "이"
    } else {
        "가"
    };
    let note = format!(
        "설명서에는 '{quote}'{particle} 적혀 있어요. 이런 증상이 생기면 바로 의사나 약사에게 알리세요."
    );
    if reply.is_empty() {
        note
    } else {
        format!("{note}\n\n{reply}")
    }
}

// 질문한 항목이 찾은 자료에 아예 없을 때의 답 (AI를 부르지 않는다)
pub fn topics_not_found_reply(topics: &[&str], name: Option<&str>) -> String {
    let words: Vec<String> = topics
        .iter()
        .map(|t| match *t {
            "주의사항" => "주의할 내용".to_string(),
            "효능" => "효능".to_string(),
            "사용법" => "먹는 법".to_string(),
            "보관법" => "보관 방법".to_string(),
            other => other.to_string(),
        })
        .collect();
    let joined = words.join("·");
    let last_char = words.last().and_then(|w| w.chars().last()).unwrap_or(' ');
    let particle = if ('가'..='힣').contains(&last_char) && _has_batchim(last_char) {
        "은"
    } else {
        "는"
    };
    let subject = match name {
        Some(n) => format!("{n}의 {joined}"),
        None => joined,
    };
    format!(
        "{subject}{particle} 찾은 자료에 없어요. 약 포장의 설명서를 보시거나 의사·약사에게 확인해 주세요."
    )
}

// 내 정보만으로 답할 때, 자료에 없는 주제를 말한 문장인지
static _RECORD_CONTEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[(?:지금 먹는 약|지난 약|내 기록 날짜)|\[\d{4}년 \d{1,2}월 \d{1,2}일 \(\d{8}\)\]|날짜를 말하지 않아").unwrap()
});
static _RECORD_TOPICS: LazyLock<Vec<(Regex, Regex)>> = LazyLock::new(|| {
    vec![
        (
            Regex::new(r"부작용|이상\s*반응").unwrap(),
            Regex::new(r"부작용|이상반응").unwrap(),
        ),
        (
            Regex::new(r"임신|임부|수유").unwrap(),
            Regex::new(r"임신|임부|수유").unwrap(),
        ),
        (
            Regex::new(r"상호\s*작용|병용").unwrap(),
            Regex::new(r"상호작용|병용").unwrap(),
        ),
        (
            Regex::new(r"설명서").unwrap(),
            Regex::new(r"설명서|식약처").unwrap(),
        ),
    ]
});

pub fn record_topic_claim(sentence: &str, context: &str) -> bool {
    if !_RECORD_CONTEXT.is_match(context) {
        return false;
    }
    _RECORD_TOPICS
        .iter()
        .any(|(said, grounded)| said.is_match(sentence) && !grounded.is_match(context))
}

pub fn drop_record_topic_claims(reply: &str, context: &str) -> (String, bool) {
    if !_RECORD_CONTEXT.is_match(context) {
        return (reply.to_string(), false);
    }
    _drop_sentences(reply, |sentence| record_topic_claim(sentence, context))
}

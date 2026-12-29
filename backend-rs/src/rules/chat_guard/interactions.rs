// REGEX-NOTE: `regex` 크레이트는 전후방탐색을 지원하지 않는다. 원본의
// `_LABEL_SENTENCE_END`(`(?<=[.!?])\s*|\n+`)는 `_split_label_sentences`에서
// 끝맺음 뒤 공백 묶음과 개행 묶음으로 직접 나누고, `_ITEM_SPLIT`의
// `(?<=[가-힣])(?:과|와|이랑|랑)\s`는 `_split_ban_head`에서 앞 글자가
// 한글인지 직접 확인해 동등하게 구현한다.

//! 병용 경고는 규칙이 직접 전하고, 설명서의 `상의`를 `금지`로 바꿔 말한 문장을 되돌린다.

use std::sync::LazyLock;

use regex::Regex;

use crate::rules::chat_guard::overview::_topic_josa;
use crate::rules::chat_guard::safety::_drop_sentences;
use crate::rules::chat_guard::text::_has_batchim;
use crate::rules::chat_guard::tone::{PARAGRAPH_GAP, soften_endings};

// 병용 경고는 규칙이 직접 전한다
static _NO_WARNING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"경고가\s*없|확인된\s*경고(?:가|는)\s*없|함께\s*(?:먹어도|드셔도)\s*(?:돼|괜찮)")
        .unwrap()
});

pub fn interaction_warning(names: &[&str], description: &str, kind: &str) -> String {
    // `와파린과 아스피린은 함께 먹으면 안 되는 조합(병용금기)으로 등록돼 있어요. …`
    let subject = match names {
        [] => String::new(),
        [last] => last.to_string(),
        _ => {
            let joined = names[..names.len() - 1].join(", ");
            let tail = joined.chars().last().unwrap_or(' ');
            let josa = if ('가'..='힣').contains(&tail) && _has_batchim(tail) {
                "과"
            } else {
                "와"
            };
            format!("{joined}{josa} {}", names[names.len() - 1])
        }
    };
    let what = if kind == "병용금기" {
        "함께 먹으면 안 되는 조합(병용금기)"
    } else {
        "같은 효능군이라 함께 먹으면 과량이 될 수 있는 조합(효능군 중복)"
    };
    format!(
        "{subject}{} {what}으로 등록돼 있어요. {}",
        _topic_josa(&subject),
        soften_endings(description)
    )
}

pub fn ensure_warnings(reply: &str, warnings: &[(Vec<Vec<String>>, String)]) -> String {
    // 규칙이 찾은 병용 경고가 답에 없으면 앞에 넣고, `경고가 없어요` 문장은 뺀다.
    if warnings.is_empty() {
        return reply.to_string();
    }
    let (reply, _) = _drop_sentences(reply, |x| _NO_WARNING.is_match(x));
    let missing: Vec<String> = warnings
        .iter()
        .filter(|(names, _)| {
            !names
                .iter()
                .all(|alts| alts.iter().any(|n| reply.contains(n)))
        })
        .map(|(_, sentence)| sentence.clone())
        .collect();
    if missing.is_empty() {
        return reply;
    }
    if reply.trim().is_empty() {
        missing.join(" ")
    } else {
        format!("{}{}{}", missing.join(" "), PARAGRAPH_GAP, reply)
    }
}

// 설명서의 `상의`를 `금지`로 바꿔 말한 문장 되돌리기
static _REPLY_BAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:함께|같이)\s*(?:복용|먹|드시|드|사용)\S*\s*안\s*(?:돼|되)\S*|(?:함께|같이)\s*(?:복용하|먹|드시)지\s*마\S*").unwrap()
});
static _LABEL_BAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:복용|투여|사용|병용)하지\s*(?:마|말)|먹지\s*마|병용\s*금기|금기").unwrap()
});
static _LABEL_CONSULT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"상의|상담|주의|신중|알리|모니터").unwrap());
static _ITEM_JOSA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:이랑|랑|과|와|도|을|를|이|가|은|는|의)$").unwrap());

// 문장 끝(`.!?` 뒤 공백 묶음, 개행 묶음)에서 나눈다.
fn _split_label_sentences(context: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut start = 0usize;
    let mut iter = context.char_indices().peekable();
    while let Some((bi, c)) = iter.next() {
        if c == '\n' {
            let mut end = bi + 1;
            while let Some(&(_, '\n')) = iter.peek() {
                let (bj, _) = iter.next().unwrap();
                end = bj + 1;
            }
            parts.push(context[start..bi].to_string());
            parts.push(context[bi..end].to_string());
            start = end;
        } else if c == '.' || c == '!' || c == '?' {
            let mut end = bi + 1;
            let mut saw = false;
            while let Some(&(_, w)) = iter.peek() {
                if w.is_whitespace() {
                    end += w.len_utf8();
                    iter.next();
                    saw = true;
                } else {
                    break;
                }
            }
            if saw {
                parts.push(context[start..bi + 1].to_string());
                parts.push(context[bi + 1..end].to_string());
                start = end;
            }
        }
    }
    parts.push(context[start..].to_string());
    parts
}

// `,`·` 및 `·한글 뒤 `과/와/이랑/랑 + 공백`에서 나눈다.
fn _split_ban_head(head: &str) -> Vec<String> {
    let chars: Vec<(usize, char)> = head.char_indices().collect();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0;
    let particles = ["이랑", "랑", "과", "와"];
    while i < chars.len() {
        let (bi, c) = chars[i];
        if c == ',' {
            out.push(head[start..bi].to_string());
            start = bi + 1;
            i += 1;
            continue;
        }
        if c == '및'
            && i > 0
            && i + 1 < chars.len()
            && chars[i - 1].1.is_whitespace()
            && chars[i + 1].1.is_whitespace()
        {
            out.push(head[start..chars[i - 1].0].to_string());
            start = chars[i + 1].0 + chars[i + 1].1.len_utf8();
            i += 2;
            continue;
        }
        let mut matched: Option<usize> = None;
        for p in particles {
            if head[bi..].starts_with(p) {
                let after = bi + p.len();
                if after < head.len()
                    && head[after..]
                        .chars()
                        .next()
                        .is_some_and(|w| w.is_whitespace())
                    && i > 0
                    && ('가'..='힣').contains(&chars[i - 1].1)
                {
                    matched = Some(after + head[after..].chars().next().unwrap().len_utf8());
                }
                break;
            }
        }
        if let Some(end) = matched {
            out.push(head[start..bi].to_string());
            start = end;
            while i < chars.len() && chars[i].0 < end {
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    out.push(head[start..].to_string());
    out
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

pub fn _ban_items(sentence: &str) -> Vec<String> {
    // `X은 A, B, C와 함께 복용하면 안 돼요`의 A·B·C (앞의 `X은`은 그 약 자신이라 뺀다).
    let Some(m) = _REPLY_BAN.find(sentence) else {
        return Vec::new();
    };
    static SUBJECT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\S+(?:은|는)\s+").unwrap());
    let head = SUBJECT
        .replace(sentence[..m.start()].trim(), "")
        .to_string();
    _split_ban_head(&head)
        .into_iter()
        .map(|part| _ITEM_JOSA.replace_all(part.trim(), "").trim().to_string())
        .filter(|item| item.chars().count() >= 2)
        .collect()
}

pub fn _label_says(item: &str, sentences: &[String]) -> Option<&'static str> {
    // 설명서에서 그 약(성분)이 나온 문장이 금지(`ban`)인지 상의(`consult`)인지. 설명서에 없으면 None.
    static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s").unwrap());
    let key: String = WS.replace_all(item, "").to_string();
    let hits: Vec<&String> = sentences
        .iter()
        .filter(|s| WS.replace_all(s, "").contains(key.as_str()))
        .collect();
    if hits.is_empty() {
        return None;
    }
    if hits.iter().any(|s| _LABEL_BAN.is_match(s)) {
        return Some("ban");
    }
    if hits.iter().any(|s| _LABEL_CONSULT.is_match(s)) {
        return Some("consult");
    }
    None
}

pub fn _join_items(items: &[String], josa_pair: (&str, &str)) -> String {
    let joined = items.join(", ");
    let last = joined.chars().last().unwrap_or(' ');
    let (with_batchim, without) = josa_pair;
    let josa = if ('가'..='힣').contains(&last) && _has_batchim(last) {
        with_batchim
    } else {
        without
    };
    format!("{joined}{josa}")
}

pub fn soften_ungrounded_bans(reply: &str, context: &str) -> String {
    // 설명서가 `상의하라`고만 한 약을 `함께 먹으면 안 된다`고 말한 문장을 설명서대로 `상의` 문장으로 바꾼다.
    // 설명서에 금지로 적힌 약은 그대로 금지로 두고, 설명서에서 못 찾은 약이 섞이면 건드리지 않는다.
    let sentences: Vec<String> = _split_label_sentences(context)
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect();
    let parts = split_gap(reply);
    let mut out: Vec<String> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    // 클로저로 두면 `pending`을 함께 빌려 차용 오류가 나므로 함수로 뺀다.
    fn flush(gap: &str, out: &mut Vec<String>, pending: &mut Vec<String>) {
        if !pending.is_empty() {
            out.push(format!(
                "{} 복용 중이라면 이 약을 먹기 전에 의사나 약사와 상의해야 해요.{gap}",
                _join_items(pending, ("을", "를"))
            ));
            pending.clear();
        }
    }
    let mut i = 0;
    while i < parts.len() {
        let sentence = parts[i].clone();
        let gap = parts.get(i + 1).cloned().unwrap_or_default();
        let items = _ban_items(&sentence);
        let says: Vec<(String, Option<&str>)> = items
            .iter()
            .map(|item| (item.clone(), _label_says(item, &sentences)))
            .collect();
        let consult: Vec<String> = says
            .iter()
            .filter(|(_, v)| *v == Some("consult"))
            .map(|(item, _)| item.clone())
            .collect();
        if !items.is_empty() && !consult.is_empty() && says.iter().all(|(_, v)| v.is_some()) {
            let ban: Vec<String> = says
                .iter()
                .filter(|(_, v)| *v == Some("ban"))
                .map(|(item, _)| item.clone())
                .collect();
            if !ban.is_empty() {
                flush(" ", &mut out, &mut pending);
                out.push(format!(
                    "{} 함께 복용하면 안 돼요. ",
                    _join_items(&ban, ("과", "와"))
                ));
            }
            let fresh: Vec<String> = consult
                .iter()
                .filter(|x| !pending.contains(*x))
                .cloned()
                .collect();
            pending.extend(fresh);
            if gap.contains('\n') {
                flush(&gap, &mut out, &mut pending);
            }
            i += 2;
            continue;
        }
        if gap.contains('\n') {
            flush(&gap, &mut out, &mut pending);
        } else {
            flush(" ", &mut out, &mut pending);
        }
        out.push(format!("{sentence}{gap}"));
        i += 2;
    }
    flush("", &mut out, &mut pending);
    out.concat().trim().to_string()
}

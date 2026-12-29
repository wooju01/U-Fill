//! 여러 규칙이 같이 쓰는 글자 도구: 받침 확인, 답에 약 이름이 나왔는지.
//!
//! `backend/app/rules/chat_guard/text.py`를 그대로 옮긴다.
//! 정규식은 단순 패턴이라 `regex`로 직역했다 (`REGEX-NOTE` 없음).
//! 파이썬 `difflib.SequenceMatcher`는 표준 라이브러리에 없어서
//! 짧은 문자열용으로 같은 비율 계산을 직접 구현했다 (`_sequence_ratio`).

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

/// 한글 낱자 하나에 받침이 있는지. 한글이 아닌 글자도 파이썬과 같이
/// `((ord - 0xAC00) % 28 != 0)`으로 판단한다 (음수 나머지는 파이썬식으로 맞춘다).
pub fn _has_batchim(c: char) -> bool {
    (c as i32 - 0xAC00).rem_euclid(28) != 0
}

// 여러 약 질문: 약마다 문단을 나누고, 자료를 못 찾은 약은 AI에게 묻지 않고 안내만 한다.
pub static _NAME_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[가-힣A-Za-z0-9]+").unwrap());
pub const _NAME_SIMILAR: f64 = 0.7;

/// 띄어쓰기를 뗀 이름 (비교용).
pub fn _plain_name(name: &str) -> String {
    name.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 파이썬 `difflib.SequenceMatcher(None, a, b).ratio()`와 같은 값.
/// 짧은 약 이름 비교에만 쓰므로 정크·자동정크 처리는 뺐다
/// (200자 미만에서는 파이썬도 정크를 두지 않아 결과가 같다).
fn _sequence_ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut b2j: HashMap<char, Vec<usize>> = HashMap::new();
    for (j, &ch) in b.iter().enumerate() {
        b2j.entry(ch).or_default().push(j);
    }
    // 겹치지 않는 가장 긴 일치를 재귀로 모아 매칭 블록을 만든다.
    let mut matching = 0usize;
    let mut queue = vec![(0, a.len(), 0, b.len())];
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = _longest_match(&a, &b, &b2j, alo, ahi, blo, bhi);
        if k > 0 {
            matching += k;
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    2.0 * matching as f64 / (a.len() + b.len()) as f64
}

/// 구간 안에서 가장 길게 겹치는 부분 (정크 없음).
/// difflib 이식이라 인덱스로 돈다.
#[allow(clippy::needless_range_loop)]
fn _longest_match(
    a: &[char],
    b: &[char],
    b2j: &HashMap<char, Vec<usize>>,
    alo: usize,
    ahi: usize,
    blo: usize,
    bhi: usize,
) -> (usize, usize, usize) {
    let (mut besti, mut bestj, mut bestsize) = (alo, blo, 0);
    let mut j2len: HashMap<usize, usize> = HashMap::new();
    for i in alo..ahi {
        let mut newj2len: HashMap<usize, usize> = HashMap::new();
        if let Some(js) = b2j.get(&a[i]) {
            for &j in js {
                if j < blo {
                    continue;
                }
                if j >= bhi {
                    break;
                }
                // 파이썬 `j2len.get(j - 1, 0) + 1`와 같다 (j가 0이면 앞이 없으니 1).
                let k = if j == 0 {
                    1
                } else {
                    j2len.get(&(j - 1)).copied().unwrap_or(0) + 1
                };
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
    // 같은 글자면 양쪽으로 늘린다.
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

/// 문장이 그 약을 말하는지. AI가 오타를 고쳐 적은 이름도 같은 약으로 본다.
pub fn mentions_name(sentence: &str, name: &str) -> bool {
    let target = _plain_name(name);
    if target.is_empty() {
        return false;
    }
    if _plain_name(sentence).contains(&target) {
        return true;
    }
    let target_len = target.chars().count();
    let target_head = target.chars().next().unwrap();
    for m in _NAME_WORD.find_iter(sentence) {
        let head: String = m.as_str().chars().take(target_len).collect();
        let head_chars: Vec<char> = head.chars().collect();
        if head_chars.len() >= 3
            && head_chars[0] == target_head
            && _sequence_ratio(&head, &target) >= _NAME_SIMILAR
        {
            return true;
        }
    }
    false
}

// 코드가 만든 목록의 약 이름 링크 '[타론캡슐](drug:12)' — 화면이 누르면 약 상세 창을 띄운다 (사람 약 번호만).
// AI 글에는 쓰지 않고, AI에게 넘기는 대화 기록에서는 지운다 (번호를 숫자로 옮겨 적으면 숫자 검사에 걸림).
static _DRUG_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([^\[\]\n]+)\]\(drug:\d+\)").unwrap());

/// 약 번호를 알면 링크로, 모르면 이름 그대로.
pub fn drug_link(name: &str, drug_id: Option<i64>) -> String {
    match drug_id {
        Some(id) => format!("[{name}](drug:{id})"),
        None => name.to_string(),
    }
}

pub fn strip_drug_links(text: &str) -> String {
    _DRUG_LINK.replace_all(text, "$1").into_owned()
}

// 코드가 답 아래에 붙인 목록 — 증상 근거('**근거** … - **약** — 효능 원문: …', 고른 기준, 상담 안내)와
// 내 기록('**2026년 12월 11일에 받은 약**' + '- **약** · 마약류(…) — 효능')
static _EVIDENCE_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\*\*근거\*\*").unwrap());
static _EVIDENCE_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^- \*\*(.+?)\*\* — ").unwrap());
static _EVIDENCE_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)\A\*\*근거\*\*[^\n]*?이에요: (.+)$").unwrap());
static _BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*(.+?)\*\*").unwrap());
static _RECORD_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\*\*(\d{4}년 \d{1,2}월 \d{1,2}일)에 받은 약\*\*\s*$").unwrap()
});
static _RECORD_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^- \*\*(.+?)\*\*( · 마약류)?").unwrap());

/// AI에게 넘기는 대화 기록에서 코드가 붙인 목록을 한 줄로 줄인다 (화면·DB의 답은 그대로).
///
/// 목록을 그대로 넘기면 다음 답에서 AI가 그 모양을 흉내 내 근거 목록을 또 쓰거나 앞 답을 되풀이했다.
/// 통째로 빼면 '그중에 마약류는?'·'그중 위에 부담이 덜한 건?'에서 어느 약인지 모르므로 약 이름은 남긴다 —
/// 내 기록 답은 AI 글에 약 이름이 없고 목록에만 있다.
pub fn compact_code_lists(text: &str) -> String {
    let mut text = text.to_string();
    if let Some(head) = _EVIDENCE_HEAD.find(&text).map(|m| m.start()) {
        let rest = text[head..].to_string();
        let line_names: Vec<String> = _EVIDENCE_LINE
            .captures(&rest)
            .map(|caps| {
                _BOLD
                    .captures_iter(&caps[1])
                    .map(|c| c[1].to_string())
                    .collect()
            })
            .unwrap_or_default();
        let item_names: Vec<String> = _EVIDENCE_ITEM
            .captures_iter(&rest)
            .map(|caps| caps[1].to_string())
            .collect();
        // 앞에서 본 이름이 먼저 (원본 `dict.fromkeys`의 넣은 순서와 같게).
        let mut names: Vec<String> = Vec::new();
        for name in line_names.into_iter().chain(item_names) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let tail = if names.is_empty() {
            String::new()
        } else {
            format!("[앞 답에서 보여 준 약: {}]", names.join(", "))
        };
        text = format!("{}\n\n{tail}", text[..head].trim_end())
            .trim()
            .to_string();
    }
    if let Some(first) = _RECORD_HEAD.find(&text).map(|m| m.start()) {
        let heads: Vec<regex::Captures<'_>> = _RECORD_HEAD.captures_iter(&text).collect();
        let mut days: Vec<String> = Vec::new();
        for (i, caps) in heads.iter().enumerate() {
            let block_start = caps.get(0).unwrap().end();
            let block_end = heads
                .get(i + 1)
                .map(|next| next.get(0).unwrap().start())
                .unwrap_or(text.len());
            let items: Vec<String> = _RECORD_ITEM
                .captures_iter(&text[block_start..block_end])
                .map(|item| {
                    let name = item[1].to_string();
                    if item.get(2).is_some() {
                        format!("{name}(마약류)")
                    } else {
                        name
                    }
                })
                .collect();
            if !items.is_empty() {
                days.push(format!("{}: {}", &caps[1], items.join(", ")));
            }
        }
        let tail = if days.is_empty() {
            String::new()
        } else {
            format!("[앞 답에서 보여 준 내 약 — {}]", days.join(" / "))
        };
        text = format!("{}\n\n{tail}", text[..first].trim_end())
            .trim()
            .to_string();
    }
    text
}

/// 문장 사이 글자(마침표 등 뒤 공백, 줄바꿈)로 나누되 사이 글자도 함께 돌려준다.
///
/// 파이썬 `re.split(r"((?<=[.!?。])[ \t]+|\n+)", ...)`와 같은 차례를 돌려준다:
/// [문장, 사이글자, 문장, …, 문장]. `regex`는 후방탐색을 못 써서 직접 훑는다.
/// `safety`·`tone`·`lists`가 같이 쓰는 나눗셈이라 여기에 두고 `pub(crate)`로 공유한다.
pub(crate) fn _sentence_parts(text: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'\n' {
                i += 1;
            }
            parts.push(text[start..i].to_string());
            parts.push(String::new());
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        parts.last_mut().unwrap().push(ch);
        i += ch.len_utf8();
        // 마침표 등 바로 뒤에 공백·탭이 오면 그 사이 글자에서 끊는다.
        if matches!(ch, '.' | '!' | '?' | '。') {
            let start = i;
            while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
                i += 1;
            }
            if i > start {
                parts.push(text[start..i].to_string());
                parts.push(String::new());
            }
        }
    }
    parts
}

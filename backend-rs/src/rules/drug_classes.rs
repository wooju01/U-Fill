// REGEX-NOTE: Rust regex 크레이트는 전후방탐색을 지원하지 않아, 원본 _SENTENCE의
// `(?<=[.。])`(마침표·고리점 뒤 자리)를 직접 문자 검사로 대체했다. 나눔 자리는
// '문장부호(. 또는 。) 바로 뒤 공백' 또는 '줄바꿈'으로 같게 잡는다.
// 동등성은 backend-rs/tests/rules_misc.rs의 sentence_split_동등성 테스트로 확인한다.
//! 약 분류 사전과 병용 질문 안전망.
//!
//! 식약처 설명서는 같이 조심할 약을 이름 대신 분류로 적는 경우가 많다
//! (아스피린 설명서: '항응고제, 혈전용해제, 다른 혈소판응집억제제, …를 복용하는 사람은 상의').
//! 그래서 '와파린이랑 아스피린 같이 먹어도 돼?'에서 AI가 와파린 이야기를 빠뜨리면
//! 규칙이 설명서의 그 대목을 찾아 붙인다.
//! 분류는 의료 판단이라 AI가 아니라 이 사전이 정한다. 사전에 없는 약은 아무것도 붙이지 않는다.

use std::sync::LazyLock;

use regex::Regex;

/// 설명서에 쓰는 분류 낱말 → 그 분류의 성분·대표 제품명 (질문에 이 이름이 있으면 그 분류로 본다).
pub static DRUG_CLASSES: &[(&str, &[&str])] = &[
    (
        "항응고제",
        &[
            "와파린",
            "쿠마딘",
            "리바록사반",
            "자렐토",
            "아픽사반",
            "엘리퀴스",
            "에독사반",
            "릭시아나",
            "다비가트란",
            "프라닥사",
            "헤파린",
        ],
    ),
    (
        "혈소판응집억제제",
        &[
            "아스피린",
            "클로피도그렐",
            "플라빅스",
            "티클로피딘",
            "실로스타졸",
            "프레탈",
            "프라수그렐",
            "에피언트",
            "티카그렐러",
            "브릴린타",
        ],
    ),
    (
        "비스테로이드성 소염진통제",
        &[
            "이부프로펜",
            "부루펜",
            "덱시부프로펜",
            "나프록센",
            "탁센",
            "록소프로펜",
            "록소닌",
            "디클로페낙",
            "멜록시캄",
            "셀레콕시브",
            "쎄레브렉스",
            "아세클로페낙",
            "에어탈",
            "아스피린",
        ],
    ),
];

/// 설명서가 같은 분류를 달리 적는 말.
static _CLASS_WORDS: &[(&str, &[&str])] = &[
    (
        "항응고제",
        &["항응고제", "항응고약", "혈액응고저지제", "쿠마린계"],
    ),
    (
        "혈소판응집억제제",
        &["혈소판응집억제제", "항혈소판제", "혈소판 응집 억제제"],
    ),
    (
        "비스테로이드성 소염진통제",
        &[
            "비스테로이드성 소염진통제",
            "비스테로이드성 항염증",
            "NSAID",
        ],
    ),
];

/// 같이 먹는 것을 묻는 말.
static _TOGETHER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"같이|함께|병용|랑\s|하고\s|이랑").expect("정규식 오류"));
/// 설명서 항목 줄 ('- 상호작용: …'). 같이 조심할 약은 상호작용·주의사항에 적힌다.
static _SECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-\s*([^:\n]{1,12})\s*:\s*").expect("정규식 오류"));
static _LABEL_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[[^\]]+\]\s*(.+?)\s*\(").expect("정규식 오류"));
static _BLEEDING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"출혈").expect("정규식 오류"));

/// 안내 끝에 붙는 상의 문장.
pub const CAUTION_NOTE: &str = "같이 드시기 전에 꼭 의사나 약사와 상의하세요.";

/// 받침이 있는지 (한글 한 글자 기준).
fn _has_batchim(ch: char) -> bool {
    ('가'..='힣').contains(&ch) && !(ch as u32 - 0xAC00).is_multiple_of(28)
}

/// ''항응고제예요', '소염진통제예요'' / 받침 있으면 '이에요'.
fn _ida(word: &str) -> String {
    let last = word.chars().last().unwrap_or(' ');
    format!(
        "{word}{}",
        if _has_batchim(last) {
            "이에요"
        } else {
            "예요"
        }
    )
}

/// 질문에 나온 (약 이름, 분류). 사전에 있는 이름만, 질문에 나온 순서대로.
pub fn asked_drugs(question: &str) -> Vec<(String, String)> {
    let mut found: Vec<(usize, String, String)> = Vec::new();
    for (cls, names) in DRUG_CLASSES {
        for name in *names {
            if let Some(pos) = question.find(name) {
                found.push((pos, (*name).to_string(), (*cls).to_string()));
            }
        }
    }
    found.sort();
    found.into_iter().map(|(_, n, c)| (n, c)).collect()
}

/// 설명서 문장을 나누는 자리인지: 직전 글자가 마침표·고리점이고 지금이 공백, 또는 줄바꿈.
/// 원본 `(?<=[.。])\s+|\n+` 의 후방탐색을 직접 검사로 바꾼 것이다.
fn _sentence_at(prev: Option<char>, ch: char) -> bool {
    ch == '\n' || (ch.is_whitespace() && matches!(prev, Some('.' | '。')))
}

/// 문장을 나누되 빈 조각은 버린다 (원본의 split + strip + 빈 문장 걸러내기와 같다).
fn _split_sentences(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev: Option<char> = None;
    let mut it = line.char_indices().peekable();
    while let Some((i, ch)) = it.next() {
        if _sentence_at(prev, ch) {
            // 줄바꿈은 한 글자씩, 공백은 연속으로 묶어 자른다.
            let mut end = i + ch.len_utf8();
            if ch != '\n' {
                while let Some(&(_, nch)) = it.peek() {
                    if _sentence_at(Some(ch), nch) && nch != '\n' {
                        end += nch.len_utf8();
                        it.next();
                    } else {
                        break;
                    }
                }
            }
            let piece = line[start..i].trim();
            if !piece.is_empty() {
                out.push(piece.to_string());
            }
            start = end;
            prev = None;
            continue;
        }
        prev = Some(ch);
    }
    let piece = line[start..].trim();
    if !piece.is_empty() {
        out.push(piece.to_string());
    }
    out
}

/// (설명서 제품명, 항목 이름, 문장)을 차례로 낸다. 상호작용·주의사항 항목만.
fn _label_lines(context: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut product = String::new();
    let mut section = String::new();
    for line in context.split('\n') {
        if let Some(cap) = _LABEL_HEAD.captures(line) {
            product = cap[1].to_string();
            section = String::new();
            continue;
        }
        let mut rest = line;
        if let Some(cap) = _SECTION.captures(line) {
            section = cap[1].replace(' ', "");
            rest = &line[cap[0].len()..];
        }
        if section != "상호작용" && section != "주의사항" {
            continue;
        }
        for sentence in _split_sentences(rest) {
            out.push((product.clone(), sentence));
        }
    }
    out
}

/// 긴 나열 문장에서 그 낱말 앞뒤만 남긴다 (설명서 원문 그대로, 앞뒤는 '…').
fn _excerpt(sentence: &str, word: &str) -> String {
    let i = sentence.find(word).unwrap_or(0);
    let mut start = i.saturating_sub(30);
    let mut end = (i + word.len() + 40).min(sentence.len());
    while !sentence.is_char_boundary(start) {
        start += 1;
    }
    while !sentence.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        sentence[start..end].trim(),
        if end < sentence.len() { "…" } else { "" }
    )
}

/// 병용 질문인데 AI 답에 상대 약 이야기가 없으면, 설명서에서 그 약(또는 그 분류)이 적힌 대목을 원문으로 앞에 붙인다.
///
/// '출혈' 같은 결과는 그 대목에 적혀 있을 때만 말한다. 사전에 없는 약이거나 설명서에서 못 찾으면 그대로. (답, 붙였는지).
pub fn ensure_interaction_caution(reply: &str, question: &str, context: &str) -> (String, bool) {
    let drugs = asked_drugs(question);
    let names: std::collections::HashSet<&str> = drugs.iter().map(|(n, _)| n.as_str()).collect();
    if names.len() < 2 || !_TOGETHER.is_match(question) {
        return (reply.to_string(), false);
    }
    let mut notes: Vec<String> = Vec::new();
    let mut done: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (name, cls) in &drugs {
        if reply.contains(name.as_str()) || done.contains(name.as_str()) {
            continue;
        }
        let class_words: Vec<&str> = _CLASS_WORDS
            .iter()
            .find(|(c, _)| **c == **cls)
            .map(|(_, w)| w.to_vec())
            .unwrap_or_default();
        let mut words = vec![name.as_str()];
        words.extend(class_words);
        let class_names: &[&str] = DRUG_CLASSES
            .iter()
            .find(|(c, _)| **c == **cls)
            .map(|(_, n)| *n)
            .unwrap_or(&[]);
        for (product, sentence) in _label_lines(context) {
            // 이 약 자신의 설명서는 건너뛴다 (아스피린 설명서의 '다른 혈소판응집억제제'를 아스피린 이야기로 읽지 않게)
            if product.contains(name.as_str())
                || class_names
                    .iter()
                    .any(|n| question.contains(n) && product.contains(n))
            {
                continue;
            }
            let word = words.iter().find(|w| sentence.contains(*w));
            let Some(word) = word else { continue };
            let mut note = format!(
                "{product} 설명서의 같이 먹을 때 주의에 '{}'라고 적혀 있어요.",
                _excerpt(&sentence, word)
            );
            if *word != name.as_str() {
                let last = name.chars().last().unwrap_or(' ');
                let particle = if _has_batchim(last) { "은" } else { "는" };
                note += &format!(" {name}{particle} {}.", _ida(cls));
            }
            if _BLEEDING.is_match(&sentence) {
                note += " 설명서에는 함께 쓰면 출혈이 늘 수 있다고 적혀 있어요.";
            }
            notes.push(note);
            done.insert(name.clone());
            break;
        }
    }
    if notes.is_empty() {
        return (reply.to_string(), false);
    }
    let mut out = notes.join("\n\n");
    out += "\n\n";
    out += CAUTION_NOTE;
    if !reply.is_empty() {
        out += "\n\n";
        out += reply;
    }
    (out, true)
}

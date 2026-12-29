// REGEX-NOTE: `regex` 크레이트는 전후방탐색을 지원하지 않는다. 원본의
// `_VET_SINGLE`(`(?<!수)의사(?!용|결정|소통|표현)`)은 `_vet_single`에서
// 앞 글자와 뒤 낱말을 직접 확인해 동등하게 구현한다.

//! 누구에게 하는 말인지: 동물이면 수의사, 전문의약품은 임의로 끊지 않기, 답에 나온 약 이름 확인.

use std::sync::LazyLock;

use regex::Regex;

use crate::rules::chat_guard::text::_has_batchim;

// 동물용 약 답변: 상담 대상은 의사·약사가 아니라 수의사다
static _VET_PAIRS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"의사\s*(?:나|또는|와|·|,)\s*약사").unwrap());
pub static ANIMAL_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"강아지|고양이|반려|동물|애완|가축|수의사|댕댕이|멍멍이|냥이").unwrap()
});

pub fn plain_shock(text: &str) -> String {
    // 설명서 표기 `쇽`을 `쇼크`로 (사용자 지적: `쇽`은 쇼크인지 속쓰림인지 헷갈린다).
    text.replace('쇽', "쇼크")
}

// `(?<!수)의사(?!용|결정|소통|표현)`와 동등하게 바꾼다.
fn _vet_single(text: &str) -> String {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::new();
    let mut pos = 0usize;
    let mut i = 0;
    let tails = ["용", "결정", "소통", "표현"];
    while i < chars.len() {
        let is_doctor = chars[i].1 == '의' && chars.get(i + 1).is_some_and(|&(_, c)| c == '사');
        if !is_doctor {
            i += 1;
            continue;
        }
        let prev_is_su = i > 0 && chars[i - 1].1 == '수';
        let rest: String = chars[i + 2..].iter().map(|&(_, c)| c).collect();
        let next_is_word = tails.iter().any(|t| rest.starts_with(t));
        if prev_is_su || next_is_word {
            i += 2;
            continue;
        }
        let (bi, _) = chars[i];
        let end = chars.get(i + 2).map(|&(b, _)| b).unwrap_or(text.len());
        out.push_str(&text[pos..bi]);
        out.push_str("수의사");
        pos = end;
        i += 2;
    }
    out.push_str(&text[pos..]);
    out
}

pub fn to_vet_voice(text: &str) -> String {
    // `의사나 약사와 상담하세요` → `수의사와 상담하세요`.
    _vet_single(&_VET_PAIRS.replace_all(text, "의사"))
}

// 전문의약품: `복용을 중단하세요`를 처방 의사에게 연락하라는 말로 바꾼다.
pub const RX_STOP: &str = "약을 임의로 끊지 말고 처방한 의사에게 바로 연락하세요.";
// `복용을 중단하세요`, `와파린을 끊으세요`, `그만 드세요`
static _SELF_STOP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(중단|중지)\s*(하|해)|끊(으세요|어야|고|으시|는\s*것|어요)|그만\s*(드세요|드시|복용|먹)",
    )
    .unwrap()
});
// 앞의 조건 부분 (`두드러기가 나타났다면 `, `속쓰림이 심해지면 `)
static _CONDITION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.*?(?:면|경우에는|경우|때는|때))[\s,]").unwrap());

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

pub fn no_self_stop(sentence: &str) -> String {
    // 전문의약품 답변의 `복용을 중단하세요` 문장을 `임의로 끊지 말고 처방한 의사에게 연락하세요`로 바꾼다.
    if !_SELF_STOP.is_match(sentence) {
        return sentence.to_string();
    }
    if let Some(caps) = _CONDITION.captures(sentence) {
        let head = caps[1].to_string();
        if !_SELF_STOP.is_match(&head) {
            return format!("{head} {RX_STOP}");
        }
    }
    RX_STOP.to_string()
}

pub fn no_self_stop_all(reply: &str) -> String {
    let parts = split_gap(reply);
    let mut out: Vec<String> = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if i % 2 == 0 {
            out.push(no_self_stop(part));
        } else {
            out.push(part.clone());
        }
    }
    out.concat()
}

pub fn _topic_particle(name: &str) -> &'static str {
    let last = name.trim_end().chars().last().unwrap_or(' ');
    if ('가'..='힣').contains(&last) && _has_batchim(last) {
        "은"
    } else {
        "는"
    }
}

// 식약처가 제때 답하지 않아 공식 설명서·허가 상태를 보지 못했을 때
pub const LOOKUP_FAILED_NOTE: &str =
    "식약처에서 약 정보를 확인하지 못했어요. 잠시 뒤 다시 물어봐 주세요.";

pub fn cancelled_note(name: &str, state: &str, date: Option<&str>) -> String {
    // 허가가 끝난 약이라는 안내 (약 봉투 화면과 같은 문구). 사실이라 AI가 아니라 규칙이 답 맨 앞에 붙인다.
    static PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(.*?\)").unwrap());
    let stripped = PAREN.replace_all(name, "").trim().to_string();
    let base = if stripped.is_empty() {
        name
    } else {
        stripped.as_str()
    };
    let what = match state {
        "취하" => "허가가 취하된".to_string(),
        "취소" => "허가가 취소된".to_string(),
        "유효기간만료" => "허가 유효기간이 끝난".to_string(),
        other => format!("허가 상태가 '{other}'인"),
    };
    let day = match date {
        Some(d) => {
            let year = d.get(..4).unwrap_or("");
            if year.is_empty() {
                String::new()
            } else {
                let month: u32 = d.get(4..6).unwrap_or("").parse().unwrap_or(0);
                let day: u32 = d.get(6..).unwrap_or("").parse().unwrap_or(0);
                format!(" ({year}년 {month}월 {day}일)")
            }
        }
        None => String::new(),
    };
    let particle = _topic_particle(base);
    format!(
        "{base}{particle} 식약처 {what} 약이에요{day}. 지금 드시고 있다면 약사에게 확인해 주세요."
    )
}

pub fn missing_drug_note(name: &str) -> String {
    format!(
        "{name}{} 찾은 자료가 없어요. 약 이름이 맞는지 확인해 주세요.",
        _topic_particle(name)
    )
}

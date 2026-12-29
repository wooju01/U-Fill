//! 의사용 설명서 문장을 환자에게 하는 말로 바꾼다 (투여 → 복용, 바꿀 수 없는 문장은 뺌).

use std::sync::LazyLock;

use regex::Regex;

use crate::rules::chat_guard::grounding::{_list_items, _remove_items};

// 의사용 문장 → 환자에게 하는 말. 식약처 허가정보는 의사·약사가 읽는 글이라
// AI가 의사가 할 일을 사용자에게 그대로 옮긴다. 뜻이 분명한 표현은 바꾸고,
// 바꿀 수 없는 의사용 문장은 뺀다.
pub const CLINICIAN_NOTE: &str = "이 약을 쓰는 방법은 처방한 의사나 약사의 안내를 따르세요.";
static _PATIENT_REWRITES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        // `~나타나면 투여를 중지하고 적절한 처치를 해요` → 스스로 끊으라고 하지 않고 알리라고 한다
        (
            Regex::new(r"(나타나면|생기면|있으면)\s*,?\s*(?:바로\s*)?투여를\s*중[지단][^.!?]*").unwrap(),
            "${1} 바로 의사나 약사에게 알리세요",
        ),
        // `~ 환자에게는 투여하면 안 돼요` → `~ 분은 이 약을 복용하면 안 돼요`
        (
            Regex::new(r"\s*환자(?:에게는|에게|는|의\s*경우에는)?\s*투여하(?:면\s*안\s*(?:돼요|됩니다|된다)|지\s*(?:말아야|않아야)\s*(?:해요|합니다|한다)|지\s*마세요)").unwrap(),
            " 분은 이 약을 복용하면 안 돼요",
        ),
        // `~ 환자에게는 신중히 투여해야 해요` → `~ 분은 복용 전에 의사나 약사에게 꼭 알리세요`
        (
            Regex::new(r"\s*환자(?:에게는|에게|는|의\s*경우에는)?\s*신중(?:히|하게)\s*투여(?:해야\s*(?:해요|합니다|한다)|한다|하세요|해요)").unwrap(),
            " 분은 복용 전에 의사나 약사에게 꼭 알리세요",
        ),
        // 병용 표현: `~와 병용투여를 권고하지 않아요` → `~와 함께 복용하지 않는 것이 좋아요`
        (
            Regex::new(r"병용\s*투여(?:를|는)?\s*권(?:고|장)하지\s*않(?:아요|습니다|는다|음)").unwrap(),
            "함께 복용하지 않는 것이 좋아요",
        ),
        (
            Regex::new(r"병용\s*투여하(?:지\s*(?:않아야|말아야)\s*(?:해요|합니다|한다)|지\s*말\s*것|면\s*안\s*(?:돼요|됩니다|된다))").unwrap(),
            "함께 복용하면 안 돼요",
        ),
        (
            Regex::new(r"병용\s*투여\s*(?:시|할\s*때|하면)").unwrap(),
            "함께 복용하면",
        ),
        (Regex::new(r"병용\s*투여").unwrap(), "함께 복용"),
        // `경구투여` = 먹는다
        (Regex::new(r"경구\s*투여").unwrap(), "복용"),
        // `~있으므로 주의깊게 관찰해야 해요` → 앞부분만 남긴다
        (
            Regex::new(r"있(?:으므로|으니까?|기\s*때문에)\s*,?\s*[^.!?]*?(?:관찰|처치|설명해야|설명한다|설명해요|설명할\s*필요)[^.!?]*").unwrap(),
            "있어요",
        ),
        (
            Regex::new(r"아니(?:므로|니까?|기\s*때문에)\s*,?\s*[^.!?]*?(?:관찰|처치|설명해야|설명한다|설명해요|설명할\s*필요)[^.!?]*").unwrap(),
            "아니에요",
        ),
    ]
});
// 바꾸고 나서도 남아 있으면 의사가 할 일을 말하는 문장이다
static _CLINICIAN_ONLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"투여|처치|관찰해|관찰한다|설명해야|설명할\s*필요|감량|관리\s*하에|용량을\s*조절")
        .unwrap()
});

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

pub fn to_patient_voice(sentence: &str) -> Option<String> {
    // 의사용 문장을 환자에게 하는 말로 바꾼다. 바꿀 수 없는 의사용 문장이면 None (빼야 함).
    // 의사용 말이 나열 항목 안에만 있으면 그 항목만 뗀다.
    let mut out = sentence.to_string();
    for (pattern, repl) in _PATIENT_REWRITES.iter() {
        out = pattern.replace_all(&out, *repl).to_string();
    }
    if !_CLINICIAN_ONLY.is_match(&out) {
        return Some(out);
    }
    let items = _list_items(&out);
    let bad: Vec<String> = items
        .iter()
        .filter(|item| _CLINICIAN_ONLY.is_match(item))
        .cloned()
        .collect();
    if !bad.is_empty()
        && bad.len() * 2 <= items.len()
        && let Some(fixed) = _remove_items(&out, &bad)
        && !_CLINICIAN_ONLY.is_match(&fixed)
    {
        return Some(fixed);
    }
    None
}

pub fn patient_voice(reply: &str) -> (String, bool) {
    // 답변 전체의 의사용 문장을 바꾸거나 뺀다. (바뀐 답변, 뺀 문장이 있는지).
    let parts = split_gap(reply);
    let mut kept: Vec<String> = Vec::new();
    let mut dropped = false;
    let mut i = 0;
    while i < parts.len() {
        let sentence = &parts[i];
        let gap = parts.get(i + 1).cloned().unwrap_or_default();
        match to_patient_voice(sentence) {
            Some(changed) => kept.push(format!("{changed}{gap}")),
            None => dropped = true,
        }
        i += 2;
    }
    (kept.concat().trim().to_string(), dropped)
}

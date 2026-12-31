//! AI 답을 받아 문장 단위로 검사해 흘려 보내고(스트리밍), 최종 답을 다듬고 안전 검사한다.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::{
    errors::AppError,
    providers::llm::ChatTurn,
    rules::chat_guard::{
        DOSE_NOTE, SAFETY_NOTE, cut_fabricated_turns, drop_leading_join, has_overconfident_claim,
        is_fabricated_turn, is_thought_leak, paragraphize, soften_endings, ungrounded_numbers,
    },
    rules::chat_guard::{
        audience::{LOOKUP_FAILED_NOTE, no_self_stop},
        grounding::{UNVERIFIED_NOTE, trim_ungrounded_list},
        patient::{CLINICIAN_NOTE, to_patient_voice},
    },
    schemas::chat::{ChatEvent, ChatResponse, NameSuggestion},
    services::chat::{ChatLlm, plan::_Step, symptom_answer::NUMBER_DROPPED_NOTE},
    services::chat_tools::{TOOLS, loose_rules},
};

/// 완성된 답변을 문단마다 delta로 보낸다 (화면은 받은 글을 타자 효과로 보여 줌).
pub fn _deltas(text: &str) -> Vec<ChatEvent> {
    text.split("\n\n")
        .enumerate()
        .map(|(i, paragraph)| ChatEvent {
            event_type: "delta".to_string(),
            message: String::new(),
            step: None,
            text: Some(if i == 0 {
                paragraph.to_string()
            } else {
                format!("\n\n{paragraph}")
            }),
            response: None,
            error: None,
        })
        .collect()
}

/// AI에게 넘긴 도구 결과 글 ([도구 이름] + 관찰).
pub fn _answer_context(done: &[_Step]) -> String {
    done.iter()
        .filter(|s| !s.result.observation.is_empty())
        .map(|s| {
            let label = TOOLS
                .get(s.action.as_str())
                .map(|t| t.label)
                .unwrap_or(s.action.as_str());
            format!("[{label}]\n{}", s.result.observation)
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 답 맨 앞에 규칙이 붙일 안내: 허가가 끝난 약, 또는 식약처가 답하지 않아 공식 자료를 하나도 못 본 경우.
pub fn permit_notice(done: &[_Step]) -> String {
    let mut notes: Vec<String> = vec![];
    for s in done {
        for n in &s.result.notices {
            if !notes.contains(n) {
                notes.push(n.clone());
            }
        }
    }
    if notes.is_empty()
        && done.iter().any(|s| s.result.lookup_failed)
        && !done
            .iter()
            .any(|s| !s.result.sources.is_empty() || !s.result.label_sources.is_empty())
    {
        notes = vec![LOOKUP_FAILED_NOTE.to_string()];
    }
    notes.join("\n\n")
}

/// 질문한 이름과 비슷하지만 단정할 수 없는 약을 '혹시 이 약?' 버튼으로 (3개까지).
pub fn unsure_suggestions(unsure: &[(String, String)]) -> Vec<NameSuggestion> {
    unsure
        .iter()
        .take(3)
        .map(|(original, name)| NameSuggestion {
            original: original.clone(),
            name: name.clone(),
        })
        .collect()
}

pub fn with_notice(notice: &str, reply: &str) -> String {
    [notice, reply]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 문장 경계 (내용 끝, 다음 시작) 바이트 오프셋. Python `re.compile(r"(?<=[.!?。])[ \t]+|\n+")`와 같다.
/// `regex`는 후방탐색을 못 써서 직접 본다: 마침표·물음표·느낌표·고리점 뒤 공백·탭, 또는 줄바꿈 뭉치.
fn _sentence_bounds(text: &str) -> Vec<(usize, usize)> {
    let mut bounds = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (bi, c) = chars[i];
        if c == '\n' {
            let mut j = i;
            while j < chars.len() && chars[j].1 == '\n' {
                j += 1;
            }
            bounds.push((
                bi,
                if j < chars.len() {
                    chars[j].0
                } else {
                    text.len()
                },
            ));
            i = j;
        } else if c == ' ' || c == '\t' {
            let mut j = i;
            while j < chars.len() && (chars[j].1 == ' ' || chars[j].1 == '\t') {
                j += 1;
            }
            if i > 0 && matches!(chars[i - 1].1, '.' | '!' | '?' | '。') {
                bounds.push((
                    bi,
                    if j < chars.len() {
                        chars[j].0
                    } else {
                        text.len()
                    },
                ));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    bounds
}

/// 문장 끝 기준으로 나눈다 (`str::split`과 같이 앞뒤 빈 조각도 둔다 — 호출 쪽이 거른다).
pub fn _split_sentences(text: &str) -> Vec<&str> {
    let bounds = _sentence_bounds(text);
    let mut out = Vec::new();
    let mut start = 0;
    for (end, next) in bounds {
        out.push(&text[start..end]);
        start = next;
    }
    out.push(&text[start..]);
    out
}

/// 버퍼 맨 앞 문장 경계 하나. (내용 끝, 다음 시작, 줄바꿈이 들었는지).
pub fn _find_sentence_end(buf: &str) -> Option<(usize, usize, bool)> {
    _sentence_bounds(buf)
        .into_iter()
        .next()
        .map(|(end, next)| (end, next, buf[end..next].contains('\n')))
}

pub static _BARE_MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[*\-•]|\d+[.)])?\s*$").unwrap());
/// 목록 기호만 남은 조각 ('1.', '*').
/// AI가 같은 문장을 이만큼 되풀이하면 출력을 그만 받는다.
static _REPEAT_STOP: usize = 2;
pub static _FINISHED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[.!?。)）"'”’]\s*$|[요다]\s*$"#).unwrap());
/// 끝맺은 문장 끝.
pub static _LIST_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[*\-•]|\d+[.)])\s").unwrap());
/// 목록 항목('- 두통', '1. 출혈')은 마침표 없이 끝나도 잘린 조각이 아니다.
/// 약 이름 없이 프롬프트 문구만 베낀 문장 — 어느 약 이야기인지 없고 앞의 경고와 모순된다.
static _BARE_NO_WARNING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^확인된\s*경고가\s*없(?:다|어요|습니다)[.!]?$").unwrap());

fn _plain_keys(names: &[String]) -> Vec<String> {
    names
        .iter()
        .map(|n| n.replace(char::is_whitespace, ""))
        .filter(|n| n.chars().count() >= 2)
        .collect()
}

/// 규칙이 붙이는 안내 문장을 AI가 옮겨 적은 것 (대화 기록의 앞 답에서 베낌).
fn _own_note(part: &str) -> bool {
    let scrub: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s※]+").unwrap());
    let text = scrub.replace_all(part, " ").trim().to_string();
    let notes = [SAFETY_NOTE, DOSE_NOTE, CLINICIAN_NOTE, UNVERIFIED_NOTE];
    text.chars().count() >= 12
        && notes.iter().any(|n| {
            let plain = scrub.replace_all(n, " ");
            text.contains(plain.as_ref())
        })
}

static _ITEM_MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[*\-•]|\d+[.)])\s+").unwrap());

/// 목록 항목 기호 ('- ', '* ', '• ', '1. ', '2) ') — 기호를 떼고 항목인지 알려 준다.
/// Python `(?=\S)` 자리(기호 뒤에 내용이 있을 때만)는 직접 확인한다.
fn _list_item(sentence: &str) -> (String, bool) {
    match _ITEM_MARK.find(sentence) {
        Some(m) if !sentence[m.end()..].is_empty() => (sentence[m.end()..].to_string(), true),
        _ => (sentence.to_string(), false),
    }
}

/// Python `re.compile(r"(?<=[.?!])\s+")`와 같은 나누기 (`regex`는 후방탐색을 못 써서 직접 본다).
/// `plan`·`multi`의 생각·문장 나누기가 함께 쓴다.
pub fn _split_ws_sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].1.is_whitespace() {
            let (bi, _) = chars[i];
            let mut j = i;
            while j < chars.len() && chars[j].1.is_whitespace() {
                j += 1;
            }
            if i > 0 && matches!(chars[i - 1].1, '.' | '?' | '!') {
                out.push(&text[start..bi]);
                start = if j < chars.len() {
                    chars[j].0
                } else {
                    text.len()
                };
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out.push(&text[start..]);
    out
}

/// 프롬프트 예시 문구만 남은 문장, 규칙 안내를 베낀 문장 (스트리밍·최종 답 모두 뺀다).
fn _filler(part: &str) -> bool {
    _BARE_NO_WARNING.is_match(part.trim()) || _own_note(part)
}

pub fn _unfinished(part: &str) -> bool {
    !_FINISHED.is_match(part) && !_LIST_ITEM.is_match(part)
}

/// AI 답 원문에서 지어낸 사용자 말 이후, 되풀이된 문장, 출력 한도에서 잘린 마지막 조각을 뺀다.
pub fn tidy_reply(raw: &str) -> String {
    let cut = if loose_rules() {
        raw.to_string()
    } else {
        cut_fabricated_turns(raw)
    };
    let parts: Vec<String> = _split_sentences(&cut)
        .iter()
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    let mut out: Vec<String> = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    for (i, part) in parts.iter().enumerate() {
        let key: String = part.replace(char::is_whitespace, "");
        if part.is_empty() || seen.contains(&key) || _filler(part) {
            continue;
        }
        if i == parts.len() - 1 && !out.is_empty() && _unfinished(part) {
            continue; // 끝맺지 못한 마지막 조각
        }
        seen.insert(key);
        out.push(part.clone());
    }
    out.join("\n")
}

/// 내 약 목록 효능에서 옮겨 적었는지 볼 조각.
fn _efficacy_keys(efficacies: &[String]) -> Vec<String> {
    let mut keys = vec![];
    for eff in efficacies {
        for part in eff
            .split([',', ':', '·', 'ㆍ', '-', '-'])
            .flat_map(|p| p.split("및"))
        {
            let part: String = part.replace(char::is_whitespace, "").replace('…', "");
            if part.chars().count() >= 4 {
                let key: String = part.chars().take(6).collect();
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
    }
    keys
}

/// AI 답변을 만들어지는 대로 받아 문장 단위로 검사하고, 통과한 문장만 delta로 내보낸다.
///
/// 돌려주는 값: (보낸 생각·답변 이벤트들, 화면에 보낸 글, 숫자 검사로 막혔는지, 보내지 않은 문장의 이유).
/// 보낸 글이 그대로 최종 답이 된다. `check_numbers=false`면 숫자 검사를 하지 않는다(잡담 답).
#[allow(clippy::too_many_arguments)]
pub async fn _stream_reply(
    llm: &impl ChatLlm,
    system: &str,
    turns: &[ChatTurn],
    context: &str,
    prescription: bool,
    names: &[String],
    _records: bool,
    record_names: &[String],
    record_efficacies: &[String],
    think: bool,
    check_numbers: bool,
) -> Result<(Vec<ChatEvent>, (String, bool, HashSet<String>)), AppError> {
    let efficacy_keys = _efficacy_keys(record_efficacies);
    let first_name = names.first().cloned().unwrap_or_default();
    let stage = if names.len() == 1 {
        format!("'{first_name}' 답변 쓰기")
    } else {
        "답변 쓰기".to_string()
    };
    let _ = stage;
    let parts = llm.chat_stream_parts(system, turns, think).await?;
    let mut events = vec![];
    let mut raw = String::new();
    let mut buffer = String::new();
    let mut sent: Vec<String> = vec![];
    let mut flags: HashSet<String> = HashSet::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut repeats = 0usize;
    let mut pending_item = false;
    let mut prev_item = false;
    let mut skipped = false;
    let mut breaker = crate::rules::chat_guard::ParagraphBreaker::new(
        &names.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
    );
    let mut new_line = true;

    // 문장 단위로 검사한다. 마지막 조각 뒤에 남은 글도 문장으로 본다.
    let mut chunks: Vec<(String, bool, bool)> = vec![]; // (조각, 생각인지, 마지막인지)
    for (kind, piece) in &parts {
        if kind == "reasoning" {
            chunks.push((piece.clone(), true, false));
        } else {
            raw.push_str(piece);
            buffer.push_str(piece);
            let mut start = 0;
            while let Some((end, next, has_newline)) = _find_sentence_end(&buffer[start..]) {
                let sentence = buffer[start..start + end].to_string();
                let before = new_line;
                new_line = has_newline;
                chunks.push((sentence, false, false));
                let _ = before;
                start += next;
            }
            buffer = buffer[start..].to_string();
        }
    }
    if !buffer.trim().is_empty() {
        chunks.push((buffer.clone(), false, true));
        buffer.clear();
    }

    let plain_record_names: Vec<String> = _plain_keys(record_names);

    for (sentence, is_reasoning, is_final) in chunks {
        if is_reasoning {
            events.push(ChatEvent {
                event_type: "reasoning".to_string(),
                message: String::new(),
                step: None,
                text: Some(sentence),
                response: None,
                error: None,
            });
            continue;
        }
        let on_new_line = new_line;
        if !loose_rules() && is_fabricated_turn(&sentence) {
            return Ok((events, (raw, false, flags)));
        }
        if !sent.is_empty() && is_thought_leak(&sentence) {
            // 한국어 답 뒤에 영어 생각이 새어 나옴 — 그 뒤는 받지 않는다 (안전망, 두 모드 모두).
            return Ok((events, (sent.join(""), false, flags)));
        }
        let key: String = sentence.replace(char::is_whitespace, "");
        if !loose_rules() && seen.contains(&key) {
            repeats += 1;
            if repeats >= _REPEAT_STOP {
                return Ok((events, (sent.join(""), false, flags)));
            }
            continue;
        }
        seen.insert(key);
        if !loose_rules()
            && !record_names.is_empty()
            && plain_record_names
                .iter()
                .any(|n| sentence.replace(char::is_whitespace, "").contains(n))
        {
            continue;
        }
        if !loose_rules()
            && !efficacy_keys.is_empty()
            && efficacy_keys
                .iter()
                .any(|k| sentence.replace(char::is_whitespace, "").contains(k))
        {
            continue;
        }
        if sentence.is_empty()
            || _filler(&sentence)
            || (is_final && seen.len() > 1 && _unfinished(&sentence))
        {
            skipped = true;
            continue;
        }
        let softened = if loose_rules() {
            sentence.trim().to_string()
        } else {
            soften_endings(sentence.trim())
        };
        let (plain, item) = _list_item(&softened);
        let mut text = to_patient_voice(&plain).unwrap_or(plain);
        if prescription && !loose_rules() {
            text = no_self_stop(&text);
        }
        if text.is_empty() || _BARE_MARK.is_match(&text) {
            pending_item = !text.is_empty() && {
                let mark_only: LazyLock<Regex> =
                    LazyLock::new(|| Regex::new(r"^\s*\d+[.)]\s*$").unwrap());
                mark_only.is_match(&text)
            };
            skipped = true;
            continue;
        }
        let (item, pending_item_now) = (item || pending_item, false);
        let _ = pending_item_now;
        pending_item = false;
        // 근거에 없는 숫자가 있으면 그 문장부터 멈추고 답 전체를 막는다.
        // (정식 방식) 정식이 아니면 그 문장만 빼고 이어 간다 — 끝에 안내 한 줄.
        if check_numbers && !ungrounded_numbers(&text, context).is_empty() {
            if !loose_rules() {
                return Ok((events, (raw, true, flags)));
            }
            flags.insert("number".to_string());
            skipped = true;
            continue;
        }
        if has_overconfident_claim(&text) {
            flags.insert("safety".to_string());
            skipped = true;
            continue;
        }
        if !context.is_empty() && !loose_rules() {
            match trim_ungrounded_list(&text, context) {
                Some(trimmed) => {
                    if trimmed != text {
                        flags.insert("list".to_string());
                    }
                    text = trimmed;
                    if text.is_empty() {
                        skipped = true;
                        continue;
                    }
                }
                None => {
                    flags.insert("list".to_string());
                    skipped = true;
                    continue;
                }
            }
        }
        if skipped {
            text = drop_leading_join(&text);
            skipped = false;
        }
        // 목록 항목은 줄을 바꿔 '- '로, 제목('## ')과 목록 다음 문장은 문단을 띄운다
        let delta = if item {
            (if sent.is_empty() { "" } else { "\n" }.to_string() + "- ") + &text
        } else if loose_rules() && !sent.is_empty() && prev_item && !on_new_line {
            " ".to_string() + &text
        } else if !sent.is_empty() && (prev_item || text.starts_with('#')) {
            "\n\n".to_string() + &text
        } else if loose_rules() {
            ((if sent.is_empty() {
                ""
            } else if on_new_line {
                "\n\n"
            } else {
                " "
            })
            .to_string())
                + &text
        } else {
            breaker.gap_before(&text).to_string() + &text
        };
        prev_item = item
            || (loose_rules()
                && !sent.is_empty()
                && prev_item
                && !on_new_line
                && delta.starts_with(' '));
        sent.push(delta.clone());
        events.push(ChatEvent {
            event_type: "delta".to_string(),
            message: String::new(),
            step: None,
            text: Some(delta),
            response: None,
            error: None,
        });
    }
    if flags.contains("number") {
        if sent.is_empty() {
            // 보낸 문장이 하나도 없으면 예전처럼 막는다 (호출하는 쪽이 정해진 안내로 바꾼다)
            return Ok((events, (raw, true, flags)));
        }
        let note = format!("\n\n{NUMBER_DROPPED_NOTE}");
        sent.push(note.clone());
        events.push(ChatEvent {
            event_type: "delta".to_string(),
            message: String::new(),
            step: None,
            text: Some(note),
            response: None,
            error: None,
        });
    }
    Ok((events, (sent.join(""), false, flags)))
}

/// 스트리밍에서 보낸 글로 최종 답을 확정한다. 문장은 빼지 않고 안내 문장만 덧붙인다.
pub fn _guard_reply(
    text: &str,
    blocked: bool,
    context: &str,
    number_reply: &str,
    prescription: bool,
    names: &[String],
    flags: &HashSet<String>,
) -> String {
    let _ = (context, prescription, names);
    if blocked {
        return paragraphize(number_reply, &[]);
    }
    if loose_rules() {
        return text.trim().to_string();
    }
    let mut notes: Vec<&str> = vec![];
    if flags.contains("safety") {
        notes.push(SAFETY_NOTE);
    }
    if flags.contains("list") {
        notes.push(UNVERIFIED_NOTE);
    }
    if flags.contains("dose") {
        notes.push(DOSE_NOTE);
    }
    if flags.contains("clinician")
        && notes.is_empty()
        && !text.contains("의사")
        && !text.contains("약사")
    {
        notes.push(CLINICIAN_NOTE);
    }
    [text.trim().to_string()]
        .into_iter()
        .chain(notes.into_iter().map(|s| s.to_string()))
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 최종 답변 이벤트.
pub fn _done(response: ChatResponse) -> ChatEvent {
    ChatEvent {
        event_type: "done".to_string(),
        message: "완료".to_string(),
        step: None,
        text: None,
        response: Some(response),
        error: None,
    }
}

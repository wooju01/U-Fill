//! 증상(효능) 질문의 답을 약마다 따로 쓴다.
//!
//! Python `services/chat/symptom_answer.py`의 대응이다.
//!
//! 카드 3장을 한 번에 주면 작은 모델이 약끼리 견주다 지시를 놓치고, 옆 약의
//! 부작용·주의를 다른 약에 붙였음. 그래서 ① 첫머리·끝맺음은 AI가 증상만 보고
//! 한 번 쓰고(약 카드는 주지 않음) ② 약마다 그 약 카드 한 장만 주고 목록
//! 줄·주의 줄을 한 번에 받고 ③ 코드는 순서대로 붙이기만 한다.
//! 무엇을 말할지(맞는 약인지 포함)는 AI가 정한다. 코드가 하는 검사는 다른 답과
//! 같은 최소한(근거 없는 숫자·단정).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::{
    errors::AppError,
    prompts::base::ChatPrompts,
    providers::llm::ChatTurn,
    rules::chat_guard::{_drop_sentences, has_overconfident_claim, ungrounded_numbers},
    schemas::chat::ChatEvent,
    services::chat::ChatLlm,
};

// 약마다·첫머리 JSON 전에 생각할 토큰 (질문 정리와 같은 128부터, 시험값).
pub const SYMPTOM_ANSWER_THINK: u32 = 128;
pub const SYMPTOM_ANSWER_TOKENS: u32 = 320;

fn intro_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"opening": {"type": "string"}, "closing": {"type": "string"}},
        "required": ["opening", "closing"],
    })
}

fn drug_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "fits": {"type": "boolean"},
            "line": {"type": "string"},
            "caution": {"type": "string"},
        },
        "required": ["fits", "line", "caution"],
    })
}

pub const CAUTION_TITLE: &str = "**주의사항 및 부작용**";
// 목록 줄('언제 먹는 약')에 임신·수유를 쓰면 임부에게 권하는 말이 된다 —
// 이 낱말이 있으면 그 약만 한 번 다시 묻고, 그래도 있으면 그 약은 뺀다.
static PREGNANCY_WORDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("임신|임부|임산부|수유").expect("고정 정규식"));
const PREGNANCY_RETRY: &str =
    "\n[Again] Your line mentioned pregnancy or breastfeeding. Write the line again without them.";
// 약을 하나도 정리하지 못했을 때 (AI 형식 오류·시간 초과).
const NO_DRUG_LINES: &str =
    "찾은 약을 정리하지 못했어요. 아래 근거 카드를 누르면 약 정보를 볼 수 있어요.";
// 근거 없는 숫자가 든 문장을 뺐을 때 답 끝에 붙이는 안내.
// 파이썬 `services/chat/reply.py::NUMBER_DROPPED_NOTE`와 같다 (규칙 쪽에 없어 여기서 둔다).
pub const NUMBER_DROPPED_NOTE: &str =
    "확인되지 않은 숫자가 든 문장은 뺐어요. 복용량은 설명서나 약사에게 확인하세요.";

/// AI가 덧붙인 목록 기호·약 이름 머리를 뗀다 (이름은 코드가 붙인다).
fn _clean(text: &str, name: &str) -> String {
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new("\\s+").expect("고정 정규식"));
    static BULLET: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^(?:[-*•]\\s+)+").expect("고정 정규식"));
    let mut text = SPACES.replace_all(text.trim(), " ").to_string();
    text = BULLET.replace(&text, "").to_string();
    for head in [format!("**{name}**"), name.to_string()] {
        if text.starts_with(&head) {
            let rest = &text[head.len()..];
            static HEAD_TAIL: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new("^\\s*(?:은|는|이|가)?\\s*[—:\\-]?\\s*").expect("고정 정규식")
            });
            text = HEAD_TAIL.replace(rest, "").trim().to_string();
            break;
        }
    }
    text
}

/// 근거 없는 숫자·'괜찮다' 단정이 든 문장만 뺀다 (스트리밍 답의 정식 방식 검사와 같다).
fn _checked(text: String, context: &str, flags: &mut HashSet<String>) -> String {
    let (text, dropped) = _drop_sentences(&text, |s| !ungrounded_numbers(s, context).is_empty());
    if dropped {
        flags.insert("number".to_string());
    }
    let (text, _) = _drop_sentences(&text, has_overconfident_claim);
    text
}

fn _answering(message: &str) -> ChatEvent {
    ChatEvent {
        event_type: "answering".to_string(),
        message: message.to_string(),
        step: None,
        text: None,
        response: None,
        error: None,
    }
}

fn _delta(text: String) -> ChatEvent {
    ChatEvent {
        event_type: "delta".to_string(),
        message: String::new(),
        step: None,
        text: Some(text),
        response: None,
        error: None,
    }
}

/// 약마다 따로 쓴 증상 답. (보낸 이벤트들, 최종 답).
///
/// 첫머리를 받지 못하면(형식 오류·지원 안 함) `None` — 예전처럼 한 번에 쓴다.
pub async fn symptom_card_reply(
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    question: &str,
    turns: &[ChatTurn],
    cards: &[(String, String)],
    focus: &str,
) -> Result<(Vec<ChatEvent>, Option<String>), AppError> {
    if prompts.symptom_intro.is_empty() || prompts.symptom_drug.is_empty() || cards.is_empty() {
        return Ok((vec![], None));
    }
    // 약 종류의 부작용·주의 질문이면 두 지시에 같은 한 줄을 붙인다 (증상 질문용
    // 첫머리·끝맺음이 맞지 않음). `focus`는 '종류:낱말'.
    let (kind, word) = focus.split_once(':').unwrap_or(("", ""));
    let template = if kind == "caution" {
        &prompts.symptom_caution_note
    } else {
        &prompts.symptom_type_note
    };
    let note = if focus.is_empty() || template.is_empty() {
        String::new()
    } else {
        template.replace("{drug_type}", word)
    };
    let drug_prompt = if note.is_empty() {
        prompts.symptom_drug.clone()
    } else {
        prompts
            .symptom_drug
            .replace("[Label card]", &format!("{note}\n[Label card]"))
    };
    let context = cards
        .iter()
        .map(|(_, card)| card.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let names = cards
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mut events = vec![_answering("답변 첫머리를 쓰는 중")];
    let system = format!(
        "{}{}",
        prompts.symptom_intro.replace("{names}", &names),
        note
    );
    let intro = llm.chat_json_think(&system, turns, &intro_schema()).await?;
    let Some(intro) = intro else {
        return Ok((events, None));
    };
    let mut flags: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    let opening = _checked(
        intro
            .get("opening")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        &context,
        &mut flags,
    );
    if !opening.is_empty() {
        out.push(opening.clone());
        events.push(_delta(opening));
    }

    let mut cautions: Vec<String> = Vec::new();
    let mut listed = 0usize;
    for (i, (name, card)) in cards.iter().enumerate() {
        events.push(_answering(&format!(
            "'{name}' 정리하는 중 ({}/{})",
            i + 1,
            cards.len()
        )));
        // 목록 줄에 임신·수유를 쓰면 한 번 다시 묻고, 그래도 있으면 그 약은 뺀다.
        let mut got: Option<Value> = None;
        let mut extra = "";
        for _ in 0..2 {
            let system = format!("{}{}", drug_prompt.replace("{card}", card), extra);
            let attempt = llm
                .chat_json_think(
                    &system,
                    std::slice::from_ref(&ChatTurn::user(question)),
                    &drug_schema(),
                )
                .await?;
            let Some(attempt) = attempt else {
                got = None;
                break;
            };
            let line = attempt.get("line").and_then(|v| v.as_str()).unwrap_or("");
            if !PREGNANCY_WORDS.is_match(line) {
                got = Some(attempt);
                break;
            }
            extra = PREGNANCY_RETRY;
        }
        let Some(got) = got else { continue };
        if got.get("fits").and_then(Value::as_bool) == Some(false) {
            continue; // AI가 질문에 맞지 않는 약이라고 봄.
        }
        let line = _checked(
            _clean(got.get("line").and_then(|v| v.as_str()).unwrap_or(""), name),
            card,
            &mut flags,
        );
        if line.is_empty() {
            continue;
        }
        // 코드는 순서대로 붙이기만 한다: 첫머리 → 목록 줄 → 주의 줄 → 끝맺음.
        let delta = if out.is_empty() {
            format!("- **{name}** — {line}")
        } else {
            format!("\n- **{name}** — {line}")
        };
        listed += 1;
        out.push(delta.clone());
        events.push(_delta(delta));
        let caution = _checked(
            _clean(
                got.get("caution").and_then(|v| v.as_str()).unwrap_or(""),
                name,
            ),
            card,
            &mut flags,
        );
        if !caution.is_empty() {
            cautions.push(format!("- **{name}** — {caution}"));
        }
    }

    let mut tail: Vec<String> = Vec::new();
    if listed == 0 {
        tail.push(NO_DRUG_LINES.to_string());
    }
    if !cautions.is_empty() {
        tail.push(format!("{CAUTION_TITLE}\n{}", cautions.join("\n")));
    }
    let closing = _checked(
        intro
            .get("closing")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        &context,
        &mut flags,
    );
    if !closing.is_empty() {
        tail.push(closing);
    }
    if flags.contains("number") {
        tail.push(NUMBER_DROPPED_NOTE.to_string());
    }
    for part in tail {
        let delta = if out.is_empty() {
            part.clone()
        } else {
            format!("\n\n{part}")
        };
        out.push(delta.clone());
        events.push(_delta(delta));
    }
    Ok((events, Some(out.join("").trim().to_string())))
}

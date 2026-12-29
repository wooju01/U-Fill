//! 약을 통째로 물을 때 항목별 정리, 자료가 없을 때 MedGemma 일반 건강 정보 답.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::{
    errors::AppError,
    prompts::base::ChatPrompts,
    providers::llm::ChatTurn,
    rules::chat_guard::overview::compose_overview,
    rules::chat_guard::{
        GENERAL_HEALTH_NOTE, PARAGRAPH_GAP, drop_dose_advice, drop_number_sentences,
        drop_overconfident, drug_link, flatten_markdown, paragraphize, soften_endings,
    },
    rules::symptoms::drop_unlisted_drugs,
    schemas::chat::ChatEvent,
    services::chat::{ChatLlm, reply::tidy_reply},
};

/// 칸마다 글자 수 제한.
#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn OVERVIEW_MAX() -> HashMap<String, usize> {
    [
        ("efficacy", 60),
        ("usage", 150),
        ("avoid", 80),
        ("caution", 80),
        ("common_side_effects", 40),
        ("serious_side_effects", 40),
        ("key_points", 120),
        ("interactions", 120),
        ("special", 100),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn _OVERVIEW_SCHEMA() -> Value {
    let max = OVERVIEW_MAX();
    let str_item = |key: &str, count: u32| json!({"type": "array", "items": {"type": "string", "maxLength": max[key]}, "maxItems": count});
    json!({
        "type": "object",
        "properties": {
            "efficacy": str_item("efficacy", 4),
            "usage": {"type": "string", "maxLength": max["usage"]},
            "avoid": str_item("avoid", 3),
            "caution": str_item("caution", 2),
            "common_side_effects": str_item("common_side_effects", 6),
            "serious_side_effects": str_item("serious_side_effects", 4),
            "key_points": str_item("key_points", 2),
            "interactions": str_item("interactions", 2),
            "special": str_item("special", 3),
        },
        "required": [
            "efficacy", "usage", "avoid", "caution", "common_side_effects",
            "serious_side_effects", "key_points", "interactions", "special",
        ],
    })
}

/// 칸 JSON 한도.
pub const _OVERVIEW_TOKENS: u32 = 800;

/// 식약처 결과 첫 줄 '[식약처 의약품 제품 허가정보] 프라네어캡슐(프란루카스트수화물) (에스케이케미칼(주))'.
static _LABEL_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\[(식약처[^\]]*)\] (.+?) \(.*\)$").unwrap());

/// 항목별 정리 머리줄. 우리 약 데이터의 약이면 이름을 링크로.
pub fn _overview_title(context: &str, ids: &HashMap<String, i64>) -> Option<String> {
    let caps = _LABEL_HEAD.captures(context)?;
    let source = caps.get(1)?.as_str();
    let name = caps.get(2)?.as_str();
    Some(format!(
        "**{}** — {source}에 적힌 내용을 정리했어요.",
        drug_link(name, ids.get(name).copied())
    ))
}

/// 항목별 정리 중 화면에 보여 줄 칸 이름.
#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn _OVERVIEW_LABELS() -> Vec<(&'static str, &'static str)> {
    vec![
        ("efficacy", "효능"),
        ("usage", "용법"),
        ("avoid", "먹으면 안 되는 사람"),
        ("caution", "조심할 사람"),
        ("common_side_effects", "흔한 부작용"),
        ("serious_side_effects", "심한 부작용"),
        ("key_points", "꼭 알아 둘 것"),
        ("interactions", "같이 먹을 때 주의"),
        ("special", "임부·어린이·고령자"),
    ]
}

static _JSON_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""(\w+)"\s*:"#).unwrap());

fn _label_names() -> HashMap<String, String> {
    _OVERVIEW_LABELS()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// 항목별 정리 답변. 근거로 확인된 줄이 모자라면 `None` (글로 답하는 방식으로 돌아간다).
///
/// 칸 JSON을 스트리밍으로 받으며 지금 채우는 칸 이름만 알린다.
#[allow(clippy::too_many_arguments)]
pub async fn _overview_reply(
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    context: &str,
    prescription: bool,
    title: Option<String>,
    consult: bool,
    prefix: &str,
) -> Result<(Vec<ChatEvent>, Option<String>), AppError> {
    let turn = ChatTurn::user("[도구 결과]의 약 설명서로 칸을 채워 줘.");
    let mut raw = String::new();
    let mut seen = 0usize;
    let mut events = vec![];
    let labels = _label_names();
    let system = prompts.overview.replace("{context}", context);
    let parts = llm
        .chat_json_stream_parts(&system, &[turn], &_OVERVIEW_SCHEMA(), _OVERVIEW_TOKENS)
        .await?;
    for (kind, piece) in &parts {
        if kind == "reasoning" {
            events.push(ChatEvent {
                event_type: "reasoning".to_string(),
                message: String::new(),
                step: None,
                text: Some(piece.clone()),
                response: None,
                error: None,
            });
            continue;
        }
        raw.push_str(piece);
        let keys: Vec<&str> = _JSON_KEY
            .captures_iter(&raw)
            .filter_map(|c| c.get(1).map(|m| m.as_str()))
            .filter(|k| labels.contains_key(*k))
            .collect::<Vec<_>>();
        if keys.len() > seen {
            seen = keys.len();
            if let Some(last) = keys.last() {
                events.push(ChatEvent {
                    event_type: "answering".to_string(),
                    message: format!(
                        "{prefix}{} 정리하는 중 ({seen}/{})",
                        labels[*last],
                        labels.len()
                    ),
                    step: None,
                    text: None,
                    response: None,
                    error: None,
                });
            }
        }
    }
    let parsed: Option<Value> = serde_json::from_str(&raw)
        .ok()
        .filter(|v: &Value| v.is_object());
    let (fields, partial) = match parsed {
        Some(v) => (Some(v), false),
        None => match _finished_fields(&raw) {
            Some(v) => (Some(v), true),
            None => (None, false),
        },
    };
    let limits = OVERVIEW_MAX();
    let reply = compose_overview(
        fields.as_ref(),
        context,
        prescription,
        title.as_deref(),
        consult,
        Some(&limits),
    );
    let reply = match (reply, partial) {
        (Some(r), true) => Some(if consult {
            format!("{r}{PARAGRAPH_GAP}{PARTIAL_OVERVIEW_NOTE}")
        } else {
            _note_before_consult(&r)
        }),
        (r, _) => r,
    };
    Ok((events, reply))
}

/// 칸 채우기가 출력 한도에서 끊겨 앞 칸만 정리했을 때 붙이는 안내.
pub const PARTIAL_OVERVIEW_NOTE: &str = "설명서가 길어 일부 항목만 정리했어요. 나머지는 약 설명서를 보시거나 의사·약사에게 확인해 주세요.";

fn _note_before_consult(reply: &str) -> String {
    match reply.rfind(PARAGRAPH_GAP) {
        Some(i) => format!(
            "{}{}{PARTIAL_OVERVIEW_NOTE}{PARAGRAPH_GAP}{}",
            &reply[..i],
            PARAGRAPH_GAP,
            &reply[i + PARAGRAPH_GAP.len()..]
        ),
        None => format!("{reply}{PARAGRAPH_GAP}{PARTIAL_OVERVIEW_NOTE}"),
    }
}

/// 끊긴 칸 JSON에서 끝까지 다 쓴 칸(최상위 "키": 값 짝)만 읽는다. 하나도 없으면 `None`.
pub fn _finished_fields(raw: &str) -> Option<Value> {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    let mut last_end: Option<usize> = None;
    for (i, ch) in raw.char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            ',' if depth == 1 => last_end = Some(i),
            _ => {}
        }
    }
    let end = last_end?;
    let parsed: Value = serde_json::from_str(&format!("{}}}", &raw[..end])).ok()?;
    if parsed.as_object().is_some_and(|m| !m.is_empty()) {
        Some(parsed)
    } else {
        None
    }
}

static _SHOWN_LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^- \*\*(.+?)\*\*:").unwrap());

/// 자료 없이 MedGemma 자신의 지식으로 쓴 일반 건강 정보. 남는 문장이 없으면 `None`.
pub async fn _general_health_reply(
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    turns: &[ChatTurn],
) -> Result<Option<String>, AppError> {
    let raw = llm.chat(&prompts.general_health, turns).await?;
    let reply = soften_endings(&flatten_markdown(&raw));
    let (reply, _) = drop_number_sentences(&reply);
    let reply = drop_unlisted_drugs(&reply, &[]);
    let (reply, _) = drop_overconfident(&reply);
    let (reply, _) = drop_dose_advice(&reply);
    let reply = tidy_reply(&reply);
    if reply.chars().count() < 20 {
        return Ok(None);
    }
    Ok(Some(format!(
        "{}{PARAGRAPH_GAP}{GENERAL_HEALTH_NOTE}",
        paragraphize(&reply, &[])
    )))
}

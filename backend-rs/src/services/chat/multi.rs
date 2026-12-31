//! 여러 약 질문: 질문에서 약 이름 뽑기, 약마다 따로 찾고 따로 쓰기.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::{
    errors::AppError,
    prompts::base::ChatPrompts,
    providers::llm::ChatTurn,
    rules::chat_guard::{
        DOSE_NOTE, SAFETY_NOTE,
        audience::missing_drug_note,
        grounding::{UNVERIFIED_NOTE, topics_not_found_reply},
        patient::CLINICIAN_NOTE,
        safety::{NO_SOURCE_REPLY, SUGGEST_REPLY, UNGROUNDED_REPLY, WEB_NUMBER_REPLY},
    },
    schemas::chat::{
        AgentStep, ChatEvent, ChatResponse, ChatSource, LabelSource, NameSuggestion, WebSource,
    },
    services::chat::{
        ChatEmbedder, ChatLlm,
        overview::{_overview_reply, _overview_title},
        plan::{_Step, _answer_length, OFF_TOPIC, decide, is_overview},
        reply::{
            _deltas, _guard_reply, _split_ws_sentences, _stream_reply, permit_notice,
            unsure_suggestions, with_notice,
        },
    },
    services::chat_tools::labels::NARCOTIC_MARK,
    services::chat_tools::{ANSWER, TOOLS, ToolContext, loose_rules, missing_topics, run_tool},
};

#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn _EXTRACT_SCHEMA() -> Value {
    json!({
        "type": "object",
        "properties": {"drugs": {"type": "array", "items": {"type": "string", "maxLength": 40}, "maxItems": 6}},
        "required": ["drugs"],
    })
}

/// 병용·음식·내 약·날짜별 기록 질문은 여러 약이 나와도 그 도구가 맡는다.
static _SEVERAL_SKIP_HINTS: &[&str] = &[
    "check_interactions",
    "get_my_records",
    "find_drugs_by_symptom",
];
static _JOINER_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(이랑|랑|하고|이나)$").unwrap());

/// 여러 약을 물었을 수 있는 질문인지 (AI에게 약 이름을 뽑게 할지). 약 이름 같은 낱말이 하나면 묻지 않는다.
pub fn _may_ask_several(own_words: &[String], hints: &[String]) -> bool {
    own_words.len() >= 2
        && !_SEVERAL_SKIP_HINTS
            .iter()
            .any(|h| hints.iter().any(|x| x == h))
}

/// AI가 질문에서 뽑은 약 이름 중 질문에 실제로 적힌 것만 (AI가 지어낸 이름은 버린다).
pub async fn extract_drug_names(
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    question: &str,
) -> Result<Vec<String>, AppError> {
    let fields = llm
        .chat_json(
            &prompts.extract,
            &[ChatTurn::user(question)],
            &_EXTRACT_SCHEMA(),
        )
        .await?
        .unwrap_or(Value::Null);
    let drugs = fields
        .get("drugs")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let plain_question: String = question.replace(char::is_whitespace, "");
    let mut names: Vec<String> = vec![];
    for drug in drugs {
        let raw = drug
            .as_str()
            .unwrap_or("")
            .trim()
            .trim_matches([',', '.', '\'', '"', ' ']);
        let name = _JOINER_END.replace_all(raw, "").to_string();
        if name.chars().count() >= 2
            && plain_question.contains(&name.replace(char::is_whitespace, ""))
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    // '타이레놀'과 '타이레놀정'처럼 겹치면 긴 이름만 남긴다
    Ok(names
        .iter()
        .filter(|n| {
            !names
                .iter()
                .any(|m| m.as_str() != n.as_str() && m.contains(n.as_str()))
        })
        .cloned()
        .collect())
}

/// 여러 약 질문 (사진에서 고른 약 이름들).
pub const MULTI_CONSULT: &str = "자세한 건 의사나 약사와 상담하세요.";

/// 상담 권유 문장. Python `^(?=[^.]*?(의사|약사))(?=[^.]*?(상담|상의|문의))...`와 같다.
/// `regex`는 전방탐색을 못 써서 직접 본다: 마침표 앞부분에 의사·약사와 상담·상의·문의가 있고 권유 말로 끝난다.
fn _is_consult_only(sentence: &str) -> bool {
    let head = sentence.split('.').next().unwrap_or(sentence);
    let has_who = head.contains("의사") || head.contains("약사");
    let has_what = ["상담", "상의", "문의"].iter().any(|w| head.contains(w));
    let tail = sentence.trim_end();
    let tail = tail.strip_suffix('.').unwrap_or(tail);
    has_who
        && has_what
        && ["주세요", "하세요", "드립니다", "바랍니다", "따르세요"]
            .iter()
            .any(|e| tail.ends_with(e))
}

pub fn _without_consult(part: &str) -> String {
    let mut out = vec![];
    for p in part.split("\n\n") {
        let p = p.trim();
        if p.is_empty() || p == CLINICIAN_NOTE {
            continue;
        }
        let sentences: Vec<&str> = _split_ws_sentences(p)
            .into_iter()
            .filter(|x| !_is_consult_only(x))
            .collect();
        if !sentences.is_empty() {
            out.push(sentences.join(" "));
        }
    }
    out.join("\n\n")
}

/// 약마다 _guard_reply가 붙이는 안내. 약마다 붙이면 되풀이되니 빼 두었다가 맨 끝에 한 번만 붙인다.
#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn _PART_NOTES() -> Vec<&'static str> {
    vec![SAFETY_NOTE, UNVERIFIED_NOTE, DOSE_NOTE]
}

/// 안내 문구를 뺀 본문과 뺀 안내 목록. 안내가 문단 전체가 아니어도 지운다.
pub fn _without_part_notes(part: &str) -> (String, Vec<String>) {
    let mut found = vec![];
    let mut text = part.to_string();
    for note in _PART_NOTES() {
        if text.contains(note) {
            text = text.replace(note, "");
            found.push(note.to_string());
        }
    }
    text = text
        .split("\n\n")
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    (text, found)
}

/// 약 하나를 찾을 때 AI가 내는 최대 계획 수.
static _DRUG_MAX_STEPS: usize = 3;

fn _drug_turns(turns: &[ChatTurn], question: &str, name: &str) -> Vec<ChatTurn> {
    let mut out = turns[..turns.len().saturating_sub(1)].to_vec();
    out.push(ChatTurn::user(format!(
        "{question}\n(이 중 '{name}'에 대해서만 답해 줘)"
    )));
    out
}

/// 약 하나 찾기: AI가 매 단계 다음 행동을 정한다 (찾으면 바로 답해도 되고, 더 찾아도 된다).
#[allow(clippy::too_many_arguments)]
pub async fn _search_one_drug(
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    base_ctx: &ToolContext,
    turns: &[ChatTurn],
    question: &str,
    name: &str,
    vector: &[f64],
    hints: &[String],
) -> Result<(Vec<ChatEvent>, Vec<_Step>), AppError> {
    let ctx = ToolContext {
        search_text: name.to_string(),
        query_vector: vector.to_vec(),
        question: name.to_string(),
        last_question: question.to_string(),
        ..base_ctx.clone()
    };
    let drug_turns = _drug_turns(turns, question, name);
    let mut done: Vec<_Step> = vec![];
    let mut events = vec![];
    for _ in 0.._DRUG_MAX_STEPS {
        events.push(ChatEvent {
            event_type: "thinking".to_string(),
            message: "다음에 할 일을 생각하는 중".to_string(),
            step: None,
            text: None,
            response: None,
            error: None,
        });
        let (mut thought_events, (action, query, thought, by_rule)) =
            decide(llm, prompts, &drug_turns, &done, hints, name, None, "").await?;
        events.append(&mut thought_events);
        if action == ANSWER || action == OFF_TOPIC {
            break;
        }
        let label = TOOLS
            .get(action.as_str())
            .map(|t| t.label.to_string())
            .unwrap_or_else(|| action.to_string());
        let step = AgentStep {
            thought: thought.clone(),
            tool: label.clone(),
            query: query.clone(),
            found: false,
            by_rule,
            failed: false,
            anchor: Some(name.to_string()),
        };
        events.push(ChatEvent {
            event_type: "tool".to_string(),
            message: format!("{label} 찾는 중"),
            step: Some(step.clone()),
            text: None,
            response: None,
            error: None,
        });
        let replaced = ToolContext {
            search_text: query.clone(),
            ..ctx.clone()
        };
        let result = run_tool(&action, &replaced);
        done.push(_Step {
            action: action.clone(),
            query: query.clone(),
            ai_query: query.clone(),
            thought,
            by_rule,
            result: result.clone(),
        });
        let found = !result.observation.is_empty();
        events.push(ChatEvent {
            event_type: "tool_done".to_string(),
            message: format!("{label}: {}", if found { "찾음" } else { "결과 없음" }),
            step: Some(AgentStep {
                query,
                found,
                ..step
            }),
            text: None,
            response: None,
            error: None,
        });
    }
    Ok((events, done))
}

/// 약마다 하나씩 찾고 바로 그 약 답을 쓴다.
#[allow(clippy::too_many_arguments)]
pub async fn _multi_drug_events(
    embedder: &impl ChatEmbedder,
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    base_ctx: &ToolContext,
    turns: &[ChatTurn],
    question: &str,
    names: &[String],
    hints: &[String],
) -> Result<(Vec<ChatEvent>, ChatResponse), AppError> {
    let mut events = vec![ChatEvent {
        event_type: "status".to_string(),
        message: format!("약 {}개를 하나씩 찾는 중", names.len()),
        step: None,
        text: None,
        response: None,
        error: None,
    }];
    let vectors = embedder
        .embed(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        .await?;
    let mut steps: Vec<AgentStep> = vec![];
    let mut tools_used: Vec<String> = vec![];
    let mut sources: Vec<ChatSource> = vec![];
    let mut label_sources: Vec<LabelSource> = vec![];
    let mut web_sources: Vec<WebSource> = vec![];
    let mut parts: Vec<String> = vec![];
    let mut shared_notes: Vec<String> = vec![];
    let mut any_found = false;
    let mut unsure: Vec<(String, String)> = vec![];
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            events.push(ChatEvent {
                event_type: "delta".to_string(),
                message: String::new(),
                step: None,
                text: Some("\n\n".to_string()),
                response: None,
                error: None,
            });
        }
        events.push(ChatEvent {
            event_type: "status".to_string(),
            message: format!("'{name}' 찾는 중 ({}/{})", i + 1, names.len()),
            step: None,
            text: None,
            response: None,
            error: None,
        });
        let seen = base_ctx.unsure.lock().map(|v| v.len()).unwrap_or(0);
        let vector = vectors.get(i).cloned().unwrap_or_default();
        let (mut found_events, done) = _search_one_drug(
            llm, prompts, base_ctx, turns, question, name, &vector, hints,
        )
        .await?;
        events.append(&mut found_events);
        for s in &done {
            steps.push(AgentStep {
                thought: s.thought.clone(),
                tool: TOOLS
                    .get(s.action.as_str())
                    .map(|t| t.label.to_string())
                    .unwrap_or_else(|| s.action.to_string()),
                query: s.query.clone(),
                found: !s.result.observation.is_empty(),
                by_rule: s.by_rule,
                failed: false,
                anchor: Some(name.clone()),
            });
            if let Some(label) = TOOLS.get(s.action.as_str()) {
                tools_used.push(label.label.to_string());
            }
            sources.extend(s.result.sources.clone());
            label_sources.extend(s.result.label_sources.clone());
            web_sources.extend(s.result.web_sources.clone());
        }
        let steps_n: Vec<&_Step> = done
            .iter()
            .filter(|s| !s.result.observation.is_empty())
            .collect();
        let notice = permit_notice(&done);
        if !notice.is_empty() {
            events.push(ChatEvent {
                event_type: "delta".to_string(),
                message: String::new(),
                step: None,
                text: Some(notice.clone() + "\n\n"),
                response: None,
                error: None,
            });
        }
        if !steps_n.is_empty() {
            any_found = true;
        } else {
            if let Ok(guard) = base_ctx.unsure.lock() {
                unsure.extend(guard.iter().skip(seen).cloned());
            }
            let note = missing_drug_note(name);
            events.push(ChatEvent {
                event_type: "delta".to_string(),
                message: String::new(),
                step: None,
                text: Some(note.clone()),
                response: None,
                error: None,
            });
            parts.push(with_notice(&notice, &note));
            continue;
        }
        let context = steps_n
            .iter()
            .map(|s| {
                let label = TOOLS
                    .get(s.action.as_str())
                    .map(|t| t.label)
                    .unwrap_or(s.action.as_str());
                format!("[{label}]\n{}", s.result.observation)
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let lacking: Vec<String> = if loose_rules() {
            vec![]
        } else {
            missing_topics(question, &context)
        };
        if !lacking.is_empty() {
            let name_owned = Some(name.clone());
            let name_ref: Vec<&str> = name_owned.iter().map(|s| s.as_str()).collect();
            let note = topics_not_found_reply(
                &lacking.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
                name_ref.first().copied(),
            );
            events.push(ChatEvent {
                event_type: "delta".to_string(),
                message: String::new(),
                step: None,
                text: Some(note.clone()),
                response: None,
                error: None,
            });
            parts.push(with_notice(&notice, &note));
            continue;
        }
        events.push(ChatEvent {
            event_type: "answering".to_string(),
            message: format!("'{name}' 답변을 쓰는 중 ({}/{})", i + 1, names.len()),
            step: None,
            text: None,
            response: None,
            error: None,
        });
        let from_web = steps_n.iter().any(|s| s.result.from_web());
        let prescription = steps_n.iter().any(|s| s.result.prescription);
        if !loose_rules() && is_overview(question) && !from_web {
            let ids: HashMap<String, i64> = steps_n
                .iter()
                .flat_map(|s| s.result.sources.iter())
                .filter(|src| src.kind == "human")
                .map(|src| (src.product_name.clone(), src.drug_id))
                .collect();
            let title = _overview_title(&context, &ids)
                .unwrap_or_else(|| format!("**{name}** — 찾은 자료에 적힌 내용을 정리했어요."));
            let (mut overview_events, overview) = _overview_reply(
                llm,
                prompts,
                &context,
                prescription,
                Some(title),
                false,
                &format!("'{name}' "),
            )
            .await?;
            events.append(&mut overview_events);
            if let Some(overview) = overview {
                events.extend(_deltas(&overview));
                parts.push(with_notice(&notice, &overview));
                continue;
            }
        }
        {
            let _record_steps: Vec<&&_Step> = steps_n
                .iter()
                .filter(|s| super::plan::_RECORD_TOOLS.contains(&s.action.as_str()))
                .collect();
            let system = prompts.answer(
                &context,
                &_answer_length(prompts, question, true),
                from_web,
                steps_n
                    .iter()
                    .any(|s| s.result.drug_names.is_some() && !s.result.observation.is_empty()),
                &[] as &[String],
                false,
                false,
                context.contains(NARCOTIC_MARK),
            );
            let system = format!("{system}{}", prompts.multi_one.replace("{name}", name));
            let mut answer_turns = turns[..turns.len().saturating_sub(1)].to_vec();
            answer_turns.push(ChatTurn::user(format!(
                "{question}\n(이 중 '{name}'에 대해서만 답해 줘)"
            )));
            let (mut answer_events, (text, blocked, flags)) = _stream_reply(
                llm,
                &system,
                &answer_turns,
                &context,
                prescription,
                std::slice::from_ref(name),
                false,
                &[],
                &[],
                true,
                true,
            )
            .await?;
            let _ = flags;
            events.append(&mut answer_events);
            let mut part_text = _guard_reply(
                &text,
                blocked,
                &context,
                if from_web {
                    WEB_NUMBER_REPLY
                } else {
                    UNGROUNDED_REPLY
                },
                prescription,
                std::slice::from_ref(name),
                &HashSet::new(),
            );
            let (cleaned_part, notes) = _without_part_notes(&part_text);
            part_text = cleaned_part;
            for note in notes {
                if !shared_notes.contains(&note) {
                    shared_notes.push(note);
                }
            }
            let cleaned = _without_consult(&part_text);
            parts.push(with_notice(&notice, &cleaned));
        }
    }
    if !any_found {
        events.push(ChatEvent {
            event_type: "status".to_string(),
            message: "비슷한 약 이름을 찾는 중".to_string(),
            step: None,
            text: None,
            response: None,
            error: None,
        });
        let mut suggestions = unsure_suggestions(&unsure);
        if suggestions.is_empty() {
            for n in names {
                for s in base_ctx.web.suggest(n, 1) {
                    suggestions.push(NameSuggestion {
                        original: s.original,
                        name: s.name,
                    });
                    if suggestions.len() >= 3 {
                        break;
                    }
                }
            }
        }
        let reply = if suggestions.is_empty() {
            NO_SOURCE_REPLY.to_string()
        } else {
            SUGGEST_REPLY.to_string()
        };
        events.push(ChatEvent {
            event_type: "delta".to_string(),
            message: String::new(),
            step: None,
            text: Some("\n\n".to_string() + &reply),
            response: None,
            error: None,
        });
        parts.push(reply.clone());
        let response = ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply: parts.join("\n\n"),
            blocks: vec![],
            chat_id: String::new(),
            sources: vec![],
            label_sources: vec![],
            web_sources: vec![],
            record_sources: vec![],
            tools_used,
            steps,
            suggestions,
            links: vec![],
            emergency: false,
            place_map: None,
        };
        return Ok((events, response));
    }
    let mut tail = shared_notes.join("\n\n");
    if !tail.is_empty() {
        tail.push_str("\n\n");
    }
    tail.push_str(MULTI_CONSULT);
    events.push(ChatEvent {
        event_type: "delta".to_string(),
        message: String::new(),
        step: None,
        text: Some("\n\n".to_string() + &tail),
        response: None,
        error: None,
    });
    let reply = [parts.join("\n\n"), tail].join("\n\n");
    let response = ChatResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        reply,
        blocks: vec![],
        chat_id: String::new(),
        sources,
        label_sources,
        web_sources,
        record_sources: vec![],
        tools_used,
        steps,
        suggestions: unsure_suggestions(&unsure),
        links: vec![],
        emergency: false,
        place_map: None,
    };
    Ok((events, response))
}

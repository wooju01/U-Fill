//! 채팅 전체 흐름: 응급·요약·증상 되묻기 → 반복(계획·도구) → 답. chat_events가 입구.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Instant;

use chrono::Local;
use regex::Regex;

use crate::{
    errors::AppError,
    prompts::base::ChatPrompts,
    providers::llm::ChatTurn,
    providers::web_search::keywords,
    rules::{
        chat_guard::{
            SUMMARY_CONSULT,
            audience::ANIMAL_WORDS,
            audience::{plain_shock, to_vet_voice},
            grounding::{ensure_serious_side_effect, topics_not_found_reply},
            interactions::ensure_warnings,
            lists::{SummaryFields, compose_summary, summarize},
            overview::{is_overview_reply, summarize_overview},
            safety::{
                NO_SOURCE_REPLY, SAFETY_NOTE, SUGGEST_REPLY, UNGROUNDED_REPLY, WEB_NUMBER_REPLY,
                check_message, emergency_pre_check, emergency_reply,
            },
            text::{compact_code_lists, strip_drug_links},
            tone::{flatten_markdown, paragraphize, soften_endings},
        },
        drug_classes::ensure_interaction_caution,
        place_request::{find_place_request, place_reply},
        symptoms::{
            CAPABILITY_REPLY, CLARIFY_REPLY, OFF_TOPIC_REPLY, RECORD_IMPORT_REPLY,
            capability_question, drop_unlisted_drugs, general_health_question, symptom_request,
            to_introduction, usage_question, wants_record_import,
        },
    },
    schemas::chat::{
        AgentStep, ChatBlock, ChatEvent, ChatLink, ChatMessage, ChatPlaceMap, ChatResponse,
        NameSuggestion,
    },
    services::chat::{
        ChatEmbedder, ChatLlm,
        correct::{
            _CORRECT_CANDIDATES, LOOSE_CANDIDATES, candidates_fact, corrected_name,
            correction_attempts, correction_candidates, correction_due, correction_fact,
            correction_note, loose_correction_fact,
        },
        multi::{_may_ask_several, _multi_drug_events, extract_drug_names},
        overview::{_general_health_reply, _overview_reply, _overview_title},
        plan::{
            _NOT_DRUG_WORDS, _RECORD_TOOLS, _REWRITE_REQUEST, _SEARCH_TURNS, _SUMMARY_SCHEMA,
            _Step, _answer_length, _has_result, _search_key, FOOD_HINT, MAX_STEPS, MAX_STEPS_LOOSE,
            OFF_TOPIC, REWRITE_ACTION, REWRITE_TOOL, SYMPTOM_ACTION, decide, is_overview,
            keyword_hints, record_follow_up_hints, rewrite_target,
        },
        reply::{
            _answer_context, _deltas, _done, _guard_reply, _stream_reply, permit_notice,
            unsure_suggestions, with_notice,
        },
        symptom_answer::symptom_card_reply,
    },
    services::chat_tools::{
        ANSWER, NO_TOOL, TOOLS, ToolContext, asked_topics, has_our_drug,
        labels::NARCOTIC_MARK,
        loose_rules, missing_topics,
        our_drugs::previous_drugs_result,
        records::_pretty_day,
        run_tool,
        symptom::{emergency_result, question_kind},
    },
    uuid7::uuid7hex,
};

/// '등록·내 약·추가' 같은 말이 있으면 '내 정보' 화면 버튼을 붙인다 (답은 AI가, 버튼만 코드가).
static _MED_LINK_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)등록|내 약|추가|넣|올리|add|register|save|upload|enroll").unwrap()
});

fn _wants_med_link(question: &str) -> bool {
    usage_question(question) && _MED_LINK_WORDS.is_match(question)
}

/// 같은 질문을 다시 하면 그 앞의 같은 질문과 답 짝은 AI에게 넘기지 않는다.
fn _without_repeated_question(turns: &[ChatTurn]) -> Vec<ChatTurn> {
    if turns.is_empty() {
        return vec![];
    }
    let key: String = turns[turns.len() - 1]
        .content
        .replace(char::is_whitespace, "");
    let mut kept: Vec<ChatTurn> = vec![];
    let mut skip_answer = false;
    for turn in &turns[..turns.len() - 1] {
        if turn.role == "user" && turn.content.replace(char::is_whitespace, "") == key {
            skip_answer = true;
            continue;
        }
        if skip_answer && turn.role == "assistant" {
            skip_answer = false;
            continue;
        }
        skip_answer = false;
        kept.push(turn.clone());
    }
    kept.push(turns[turns.len() - 1].clone());
    kept
}

/// 앞 답에 코드가 붙인 약 목록(증상 근거)의 약 이름. 대화 기록 줄이기와 같은
/// 규칙으로 읽는다.
fn _previous_names(answer: &str) -> Vec<String> {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[앞 답에서 보여 준 약: ([^\]]+)\]").unwrap());
    match RE.captures(&compact_code_lists(answer)) {
        Some(caps) => caps
            .get(1)
            .map(|m| {
                m.as_str()
                    .split(", ")
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        None => Vec::new(),
    }
}

static _LISTED_EFFICACY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^- \*\*.+?\*\* — (.+)$").unwrap());
pub const RECORD_LIST_INTRO: &str = "내 정보에 저장된 약을 받은 날짜별로 정리했어요.";

/// 내 약 목록을 코드가 붙일 때 AI에게 넘기는 자료에서는 약 이름을 가린다 (효능·날짜만 남김).
fn _hide_record_names(context: &str, names: &[String], question: &str) -> String {
    let plain_q: String = question.replace(char::is_whitespace, "");
    let names: Vec<String> = names
        .iter()
        .filter(|n| n.chars().count() >= 2)
        .cloned()
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    if names.is_empty()
        || names.iter().any(|n| {
            let head: String = n.replace(char::is_whitespace, "").chars().take(3).collect();
            !head.is_empty() && plain_q.contains(&head)
        })
    {
        return context.to_string();
    }
    let mut context = context.to_string();
    let mut sorted = names.clone();
    sorted.sort_by_key(|n| std::cmp::Reverse(n.len()));
    for name in sorted {
        let with_eff = Regex::new(&format!("{} \\(효능: ", regex::escape(&name))).unwrap();
        context = with_eff.replace_all(&context, "(효능: ").to_string();
        context = context.replace(&name, "이름은 목록에");
    }
    context
}

/// 에이전트를 실행하며 진행 상황을 하나씩 내보낸다. 마지막은 항상 done(최종 답변).
///
/// `ctx_factory(search_text, query_vector)`가 도구 실행 문맥을 만든다.
/// 동물 이야기거나 동물용 약 자료로 답하면 상담 대상을 수의사로 바꾼다.
pub async fn chat_events(
    embedder: &impl ChatEmbedder,
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    ctx_factory: impl Fn(String, Vec<f64>) -> ToolContext,
    messages: &[ChatMessage],
    drug_names: &[String],
) -> Result<Vec<ChatEvent>, AppError> {
    let messages: Vec<ChatMessage> = messages
        .iter()
        .map(|m| ChatMessage {
            role: m.role.clone(),
            content: strip_drug_links(&m.content),
        })
        .collect();
    let by_question = ANIMAL_WORDS.is_match(&messages[messages.len() - 1].content);
    let chat_id = uuid7hex();
    let mut blocks: Vec<ChatBlock> = vec![];
    let mut think_started: Option<Instant> = None;

    let mut events = _shock_as_shock(
        _chat_events(embedder, llm, prompts, &ctx_factory, &messages, drug_names).await?,
    );
    for event in &mut events {
        if event.event_type == "delta" && by_question {
            if let Some(text) = event.text.clone() {
                event.text = Some(to_vet_voice(&text));
            }
        } else if event.event_type == "done"
            && let Some(response) = event.response.clone()
            && !response.emergency
            && (by_question || response.sources.iter().any(|s| s.kind == "animal"))
        {
            let mut response = response;
            response.reply = to_vet_voice(&response.reply);
            event.response = Some(response);
        }
        match event.event_type.as_str() {
            "tool" => {
                if let Some(step) = event.step.clone() {
                    blocks.push(ChatBlock {
                        kind: "tool".to_string(),
                        chat_id: chat_id.clone(),
                        seq: blocks.len() as i64 + 1,
                        step: Some(step),
                        text: String::new(),
                        seconds: None,
                    });
                }
            }
            "tool_done" => {
                if let Some(step) = event.step.clone() {
                    if blocks.last().is_some_and(|b| b.kind == "tool") {
                        blocks.last_mut().unwrap().step = Some(step);
                    } else {
                        blocks.push(ChatBlock {
                            kind: "tool".to_string(),
                            chat_id: chat_id.clone(),
                            seq: blocks.len() as i64 + 1,
                            step: Some(step),
                            text: String::new(),
                            seconds: None,
                        });
                    }
                }
            }
            "reasoning" => {
                let now = Instant::now();
                if let Some(text) = event.text.clone() {
                    if blocks.last().is_some_and(|b| b.kind == "reasoning") {
                        let last = blocks.last_mut().unwrap();
                        last.text.push_str(&text);
                        if let Some(start) = think_started {
                            last.seconds = Some(
                                (now.duration_since(start).as_secs_f64() * 10.0).round() / 10.0,
                            );
                        }
                    } else {
                        think_started = Some(now);
                        blocks.push(ChatBlock {
                            kind: "reasoning".to_string(),
                            chat_id: chat_id.clone(),
                            seq: blocks.len() as i64 + 1,
                            step: None,
                            text,
                            seconds: Some(0.0),
                        });
                    }
                }
            }
            "delta" => {
                if let Some(text) = event.text.clone() {
                    if blocks.last().is_some_and(|b| b.kind == "answer") {
                        blocks.last_mut().unwrap().text.push_str(&text);
                    } else {
                        blocks.push(ChatBlock {
                            kind: "answer".to_string(),
                            chat_id: chat_id.clone(),
                            seq: blocks.len() as i64 + 1,
                            step: None,
                            text,
                            seconds: None,
                        });
                    }
                }
            }
            "done" => {
                if let Some(response) = event.response.clone() {
                    if blocks.iter().all(|b| b.kind == "tool") && !response.reply.is_empty() {
                        blocks.push(ChatBlock {
                            kind: "answer".to_string(),
                            chat_id: chat_id.clone(),
                            seq: blocks.len() as i64 + 1,
                            step: None,
                            text: response.reply.clone(),
                            seconds: None,
                        });
                    }
                    let mut response = response;
                    response.blocks = blocks.clone();
                    response.chat_id = chat_id.clone();
                    event.response = Some(response);
                }
            }
            _ => {}
        }
    }
    Ok(events)
}

/// 답에 나오는 '쇽'(설명서 표기)을 '쇼크'로 바꾼다.
fn _shock_as_shock(events: Vec<ChatEvent>) -> Vec<ChatEvent> {
    events
        .into_iter()
        .map(|mut event| {
            if event.event_type == "delta" {
                if let Some(text) = event.text.clone() {
                    event.text = Some(plain_shock(&text));
                }
            } else if event.event_type == "done"
                && let Some(mut response) = event.response.clone()
            {
                response.reply = plain_shock(&response.reply);
                event.response = Some(response);
            }
            event
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
async fn _chat_events(
    embedder: &impl ChatEmbedder,
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    ctx_factory: &impl Fn(String, Vec<f64>) -> ToolContext,
    messages: &[ChatMessage],
    drug_names: &[String],
) -> Result<Vec<ChatEvent>, AppError> {
    let mut events: Vec<ChatEvent> = vec![];
    let question = messages[messages.len() - 1].content.clone();

    // 응급 사전 필터: 패턴에 걸리면 판단 모델을 부르지 않고 바로 안내한다 (운영본과 같음).
    // 2026-12-16에 뺐던 응급 감지를 운영본이 되살려서 따라간다 (원장에 기록).
    if emergency_pre_check(&question) {
        let step = AgentStep {
            thought: "응급 표현이 있어 바로 안내해요".to_string(),
            tool: "응급 안내".to_string(),
            query: String::new(),
            found: true,
            by_rule: true,
            failed: false,
            anchor: None,
        };
        events.push(_done(ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply: emergency_reply(&question).to_string(),
            blocks: vec![],
            chat_id: String::new(),
            sources: vec![],
            label_sources: vec![],
            web_sources: vec![],
            record_sources: vec![],
            tools_used: vec![],
            steps: vec![step],
            suggestions: vec![],
            links: vec![],
            emergency: true,
            place_map: None,
        }));
        return Ok(events);
    }

    // 진료정보·약을 내 정보에 넣고 싶다는 요청은 채팅에서 하지 않고 화면으로 안내한다
    if wants_record_import(&question) {
        let step = AgentStep {
            thought: "내 정보 화면으로 안내해요".to_string(),
            tool: "내 정보에 넣기 안내".to_string(),
            query: String::new(),
            found: true,
            by_rule: true,
            failed: false,
            anchor: None,
        };
        events.push(_done(ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply: RECORD_IMPORT_REPLY.to_string(),
            blocks: vec![],
            chat_id: String::new(),
            sources: vec![],
            label_sources: vec![],
            web_sources: vec![],
            record_sources: vec![],
            tools_used: vec![],
            steps: vec![step],
            suggestions: vec![],
            links: vec![
                ChatLink {
                    label: "진료정보 가져오기".to_string(),
                    page: "medications_import".to_string(),
                },
                ChatLink {
                    label: "내 정보".to_string(),
                    page: "medications".to_string(),
                },
            ],
            emergency: false,
            place_map: None,
        }));
        return Ok(events);
    }

    // 약국·병원을 찾는 질문은 AI 없이 지도로 답한다. 응급 표현이 있으면 지도 대신 아래 응급 흐름을 탄다.
    // 위치·찾은 목록은 화면이 직접 불러오고 대화 기록에는 장소 이름과 종류만 남는다.
    if drug_names.is_empty()
        && !check_message(&question).emergency
        && let Some(place) = find_place_request(&question)
    {
        let step = AgentStep {
            thought: "약국·병원을 지도에서 찾아요".to_string(),
            tool: "약국/병원 찾기".to_string(),
            query: if place.place.is_empty() {
                "내 주변".to_string()
            } else {
                place.place.clone()
            },
            found: true,
            by_rule: true,
            failed: false,
            anchor: None,
        };
        events.push(_done(ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply: place_reply(&place),
            blocks: vec![],
            chat_id: String::new(),
            sources: vec![],
            label_sources: vec![],
            web_sources: vec![],
            record_sources: vec![],
            tools_used: vec![],
            steps: vec![step],
            suggestions: vec![],
            links: vec![],
            emergency: false,
            place_map: Some(ChatPlaceMap {
                place: place.place.clone(),
                kinds: place.kinds.clone(),
            }),
        }));
        return Ok(events);
    }

    // (실험 모드) 앞 답변 다시 정리 — AI 계획(rewrite_previous)이 고른다
    // 예전 규칙 모드만 낱말로 먼저 정한다
    let previous: Option<String> = if loose_rules() {
        None
    } else {
        rewrite_target(messages)
    };
    if let Some(previous) = previous {
        let step = AgentStep {
            thought: "앞 답변에서 중요한 것만 골라요".to_string(),
            tool: REWRITE_TOOL.to_string(),
            query: String::new(),
            found: true,
            by_rule: true,
            failed: false,
            anchor: None,
        };
        events.push(ChatEvent {
            event_type: "answering".to_string(),
            message: "앞 답변에서 중요한 것을 고르는 중".to_string(),
            step: None,
            text: None,
            response: None,
            error: None,
        });
        let reply = if is_overview_reply(&previous) {
            summarize_overview(&previous)
        } else {
            None
        };
        let reply = match reply {
            Some(r) => r,
            None => {
                let fields = llm
                    .chat_json(
                        &prompts.summary,
                        &[ChatTurn::user(format!("[앞 답변]\n{previous}"))],
                        &_SUMMARY_SCHEMA(),
                    )
                    .await?
                    .unwrap_or(serde_json::Value::Null);
                let summary_fields = SummaryFields {
                    side_effects: fields
                        .get("side_effects")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default(),
                    avoid: fields
                        .get("avoid")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default(),
                };
                compose_summary(Some(&summary_fields), &previous)
                    .unwrap_or_else(|| summarize(&previous))
            }
        };
        events.push(_done(ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply,
            blocks: vec![],
            chat_id: String::new(),
            sources: vec![],
            label_sources: vec![],
            web_sources: vec![],
            record_sources: vec![],
            tools_used: vec![REWRITE_TOOL.to_string()],
            steps: vec![step],
            suggestions: vec![],
            links: vec![],
            emergency: false,
            place_map: None,
        }));
        return Ok(events);
    }

    // 증상 질문은 규칙이 힌트만 준다. 흐릿하면 되묻기만 규칙이 한다
    let clarified = messages.len() >= 2
        && messages[messages.len() - 2].role == "assistant"
        && messages[messages.len() - 2]
            .content
            .starts_with(&CLARIFY_REPLY[..20.min(CLARIFY_REPLY.len())]);
    // `None`은 증상 질문이 아니라서 통과, `Some([])`은 흐릿한 증상이라 예전 규칙에서 되묻는다.
    let symptom = symptom_request(&question, clarified);
    if symptom.as_ref().is_some_and(|s| s.is_empty()) && !loose_rules() {
        events.push(_done(ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply: CLARIFY_REPLY.to_string(),
            blocks: vec![],
            chat_id: String::new(),
            sources: vec![],
            label_sources: vec![],
            web_sources: vec![],
            record_sources: vec![],
            tools_used: vec![],
            steps: vec![],
            suggestions: vec![],
            links: vec![],
            emergency: false,
            place_map: None,
        }));
        return Ok(events);
    }

    // 2) 검색어 = 최근 사용자 질문들. 임베딩을 먼저 해 둔다
    events.push(ChatEvent {
        event_type: "status".to_string(),
        message: "질문을 살펴보는 중".to_string(),
        step: None,
        text: None,
        response: None,
        error: None,
    });
    let earlier: Vec<String> = messages[..messages.len().saturating_sub(1)]
        .iter()
        .filter(|m| m.role == "user" && !_REWRITE_REQUEST.is_match(&m.content))
        .map(|m| m.content.clone())
        .collect();
    let not_drug =
        |w: &String| !_NOT_DRUG_WORDS.contains(w.as_str()) && !_REWRITE_REQUEST.is_match(w);
    let own_words: Vec<String> = keywords(&question, 5)
        .into_iter()
        .filter(|w| not_drug(w))
        .collect();
    let recent: Vec<String> = if own_words.is_empty() {
        let mut r = earlier
            .iter()
            .rev()
            .take(_SEARCH_TURNS - 1)
            .cloned()
            .collect::<Vec<_>>();
        r.reverse();
        r.push(question.clone());
        r
    } else {
        vec![question.clone()]
    };
    let search_text = recent.join(" ");
    let vector = embedder
        .embed(std::slice::from_ref(&search_text))
        .await?
        .into_iter()
        .next()
        .unwrap_or_default();
    let mut base_ctx = ctx_factory(search_text.clone(), vector);
    base_ctx.question = search_text.clone();
    base_ctx.last_question = question.clone();
    let turns: Vec<ChatTurn> = _without_repeated_question(
        &messages
            .iter()
            .map(|m| ChatTurn {
                role: m.role.clone(),
                content: m.content.clone(),
            })
            .collect::<Vec<_>>(),
    );
    let mut hints = keyword_hints(&question);
    for h in record_follow_up_hints(&question, &earlier) {
        if !hints.contains(&h) {
            hints.push(h);
        }
    }
    if symptom.as_ref().is_some_and(|s| !s.is_empty()) {
        hints = [SYMPTOM_ACTION.to_string()]
            .into_iter()
            .chain(
                hints
                    .into_iter()
                    .filter(|h| h != SYMPTOM_ACTION && h != FOOD_HINT),
            )
            .collect();
    }

    // 약 이름이 있으면 약 질문으로 본다 (실험 모드는 낱말로 먼저 정하지 않고 AI 계획이 고른다)
    if !loose_rules() && capability_question(&question) && !has_our_drug(&base_ctx) {
        let (mut cap_events, response) = _capability_talk(llm, prompts, &turns, None).await?;
        events.append(&mut cap_events);
        events.push(_done(response));
        return Ok(events);
    }
    if !loose_rules() && usage_question(&question) {
        let want_link = _MED_LINK_WORDS.is_match(&question);
        let links = if want_link {
            Some(vec![ChatLink {
                label: "내 정보".to_string(),
                page: "medications".to_string(),
            }])
        } else {
            None
        };
        let (mut cap_events, response) = _capability_talk(llm, prompts, &turns, links).await?;
        events.append(&mut cap_events);
        events.push(_done(response));
        return Ok(events);
    }
    if !loose_rules()
        && hints == [NO_TOOL.to_string()]
        && !has_our_drug(&{
            let mut ctx = base_ctx.clone();
            ctx.search_text = question.clone();
            ctx
        })
    {
        let (mut talk_events, response) = _small_talk(llm, prompts, &turns, &question).await?;
        events.append(&mut talk_events);
        events.push(_done(response));
        return Ok(events);
    }

    // 여러 약을 물으면 약마다 따로 찾는다 (들어온 순서대로, 겹치면 처음만).
    let mut seen_names = HashSet::new();
    let names: Vec<String> = drug_names
        .iter()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty() && seen_names.insert(n.clone()))
        .collect();
    let name_text = if !own_words.is_empty() {
        question.clone()
    } else {
        earlier.last().cloned().unwrap_or_default()
    };
    let name_words: Vec<String> = if !own_words.is_empty() {
        own_words.clone()
    } else {
        keywords(&name_text, 5)
            .into_iter()
            .filter(|w| not_drug(w))
            .collect()
    };
    let mut names = names;
    if !loose_rules() && names.len() < 2 && _may_ask_several(&name_words, &hints) {
        events.push(ChatEvent {
            event_type: "status".to_string(),
            message: "질문에서 약 이름을 찾는 중".to_string(),
            step: None,
            text: None,
            response: None,
            error: None,
        });
        names = extract_drug_names(llm, prompts, &name_text).await?;
    }
    if names.len() >= 2 {
        let (mut multi_events, response) = _multi_drug_events(
            embedder, llm, prompts, &base_ctx, &turns, &question, &names, &hints,
        )
        .await?;
        events.append(&mut multi_events);
        events.push(_done(response));
        return Ok(events);
    }

    // 3) 생각 → 도구 → 결과 보기를 반복한다
    let mut done: Vec<_Step> = vec![];
    let off_topic = || !has_our_drug(&base_ctx);
    let mut typo_candidates: Vec<(String, String)> = vec![];
    let mut typo_fact = String::new();
    let mut typo_at = 0usize;
    let max_steps = if loose_rules() {
        MAX_STEPS_LOOSE
    } else {
        MAX_STEPS
    };
    // 증상 질문 지름길: 약 이름 없는 질문은 계획보다 먼저 AI가 질문을 정리한다
    // (C 방식, 질문 종류). 증상·음식·응급이면 계획 단계 없이 증상 도구(C) 결과로
    // 바로 답한다 — 계획을 두 번 부르지 않아 빨라짐. 응급이면 도구가 119 안내를 붙인다.
    let mut shortcut = false;
    let rule_emergency = loose_rules() && check_message(&question).emergency;
    if rule_emergency
        || (loose_rules()
            && names.is_empty()
            && !has_our_drug(&{
                let mut ctx = base_ctx.clone();
                ctx.search_text = question.clone();
                ctx
            }))
    {
        if !rule_emergency {
            events.push(ChatEvent {
                event_type: "status".to_string(),
                message: "질문을 정리하는 중".to_string(),
                step: None,
                text: None,
                response: None,
                error: None,
            });
        }
        let kind = if rule_emergency {
            Some("emergency".to_string())
        } else {
            question_kind(&base_ctx)
        };
        let own_tools = hints
            .iter()
            .any(|h| _RECORD_TOOLS.contains(&h.as_str()) || h == "check_interactions");
        // 제품이 아니라 약 종류의 부작용·주의·병용을 물으면 계획 대신 증상 도구로.
        // 약 종류 질문은 약 이름이 없으므로 병용 힌트는 보지 않고 내 약·내 기록 힌트만 본다.
        let plan = base_ctx.question_plan.lock().expect("잠금 오류").clone();
        let drug_type_question = matches!(
            kind.as_deref(),
            Some("side_effect" | "caution" | "interaction")
        ) && plan.as_ref().is_some_and(|p| !p.drug_type.is_empty())
            && (plan.as_ref().is_some_and(|p| !p.keywords.is_empty())
                || matches!(kind.as_deref(), Some("side_effect" | "caution")))
            && !hints.iter().any(|h| _RECORD_TOOLS.contains(&h.as_str()));
        if matches!(kind.as_deref(), Some("none")) && hints == [NO_TOOL.to_string()] {
            let (mut talk_events, response) = _small_talk(llm, prompts, &turns, &question).await?;
            events.append(&mut talk_events);
            events.push(_done(response));
            return Ok(events);
        }
        // 앞 답의 약 비교: 계획이 한 약만 찾고 답해서 비교를 못 했음 → 코드가
        // 앞 답 약들의 설명서 요점을 대 준다.
        let last_answer = messages[..messages.len().saturating_sub(1)]
            .iter()
            .rev()
            .find(|m| m.role == "assistant" && !m.content.trim().is_empty())
            .map(|m| m.content.clone())
            .unwrap_or_default();
        let prev_names = if kind.as_deref() == Some("previous") {
            _previous_names(&last_answer)
        } else {
            Vec::new()
        };
        if !prev_names.is_empty() {
            let label = TOOLS["search_our_drugs"].label.to_string();
            let thought = "앞 답에서 보여 준 약들의 설명서를 함께 볼게요".to_string();
            let step = AgentStep {
                thought: thought.clone(),
                tool: label.clone(),
                query: prev_names.join(", "),
                found: false,
                by_rule: true,
                failed: false,
                anchor: None,
            };
            events.push(ChatEvent {
                event_type: "tool".to_string(),
                message: format!("{label} 찾는 중"),
                step: Some(step.clone()),
                text: None,
                response: None,
                error: None,
            });
            let result = {
                let _guard = base_ctx.db_lock.lock().expect("잠금 오류");
                previous_drugs_result(&base_ctx, &prev_names)
            };
            shortcut = !result.observation.is_empty();
            events.push(ChatEvent {
                event_type: "tool_done".to_string(),
                message: format!("{label}: {}", if shortcut { "찾음" } else { "결과 없음" }),
                step: Some(AgentStep {
                    query: step.query.clone(),
                    found: shortcut,
                    ..step
                }),
                text: None,
                response: None,
                error: None,
            });
            if shortcut {
                done.push(_Step {
                    action: "search_our_drugs".to_string(),
                    query: step.query.clone(),
                    ai_query: step.query.clone(),
                    thought,
                    by_rule: true,
                    result,
                });
            }
        } else if matches!(kind.as_deref(), Some("emergency" | "food"))
            || (matches!(kind.as_deref(), Some("symptom")) && !own_tools)
            || drug_type_question
        {
            let label = TOOLS[SYMPTOM_ACTION].label.to_string();
            let thought = match kind.as_deref() {
                Some("emergency") => "위급할 수 있는 상황이라 약을 찾지 않아요".to_string(),
                Some("food") => "음식·생활 질문이라 약을 찾지 않아요".to_string(),
                _ if drug_type_question => "그 종류의 약을 찾아볼게요".to_string(),
                _ => "증상에 맞는 약을 찾아볼게요".to_string(),
            };
            let step = AgentStep {
                thought: thought.clone(),
                tool: label.clone(),
                query: question.clone(),
                found: false,
                by_rule: false,
                failed: false,
                anchor: None,
            };
            events.push(ChatEvent {
                event_type: "tool".to_string(),
                message: format!("{label} 찾는 중"),
                step: Some(step.clone()),
                text: None,
                response: None,
                error: None,
            });
            let result = if rule_emergency {
                emergency_result()
            } else {
                let replaced = ToolContext {
                    search_text: question.clone(),
                    ..base_ctx.clone()
                };
                run_tool(SYMPTOM_ACTION, &replaced)
            };
            shortcut = !result.observation.is_empty();
            events.push(ChatEvent {
                event_type: "tool_done".to_string(),
                message: format!("{label}: {}", if shortcut { "찾음" } else { "결과 없음" }),
                step: Some(AgentStep {
                    query: step.query.clone(),
                    found: shortcut,
                    ..step
                }),
                text: None,
                response: None,
                error: None,
            });
            if shortcut {
                done.push(_Step {
                    action: SYMPTOM_ACTION.to_string(),
                    query: question.clone(),
                    ai_query: question.clone(),
                    thought,
                    by_rule: false,
                    result,
                });
            }
        }
    }
    for _ in 0..(if shortcut { 0 } else { max_steps }) {
        events.push(ChatEvent {
            event_type: "thinking".to_string(),
            message: "다음에 할 일을 생각하는 중".to_string(),
            step: None,
            text: None,
            response: None,
            error: None,
        });
        let (mut thought_events, (action, mut query, thought, by_rule)) = decide(
            llm,
            prompts,
            &turns,
            &done,
            &hints,
            &search_text,
            Some(&off_topic),
            &typo_fact,
        )
        .await?;
        events.append(&mut thought_events);
        if action == ANSWER {
            break;
        }
        if action == REWRITE_ACTION {
            let last_answer = messages[..messages.len().saturating_sub(1)]
                .iter()
                .rev()
                .find(|m| m.role == "assistant" && !m.content.trim().is_empty())
                .map(|m| m.content.clone());
            match last_answer {
                Some(prev) => {
                    let (mut rw_events, response) = _rewrite(llm, prompts, messages, &prev).await?;
                    events.append(&mut rw_events);
                    events.push(_done(response));
                }
                None => {
                    let (mut talk_events, response) =
                        _small_talk(llm, prompts, &turns, &question).await?;
                    events.append(&mut talk_events);
                    events.push(_done(response));
                }
            }
            return Ok(events);
        }
        if action == OFF_TOPIC {
            let step = AgentStep {
                thought,
                tool: "관련 없는 질문".to_string(),
                query: String::new(),
                found: false,
                by_rule: true,
                failed: false,
                anchor: None,
            };
            events.push(_done(ChatResponse {
                disclaimer: crate::schemas::common::default_disclaimer(),
                reply: OFF_TOPIC_REPLY.to_string(),
                blocks: vec![],
                chat_id: String::new(),
                sources: vec![],
                label_sources: vec![],
                web_sources: vec![],
                record_sources: vec![],
                tools_used: vec![],
                steps: vec![step],
                suggestions: vec![],
                links: vec![],
                emergency: false,
                place_map: None,
            }));
            return Ok(events);
        }
        if action == NO_TOOL && loose_rules() {
            let (mut talk_events, response) = _small_talk(llm, prompts, &turns, &question).await?;
            events.append(&mut talk_events);
            events.push(_done(response));
            return Ok(events);
        }
        if action == NO_TOOL {
            let last_q = turns.last().map(|t| t.content.as_str()).unwrap_or("");
            let links = if capability_question(last_q) || usage_question(last_q) {
                if usage_question(last_q) && _MED_LINK_WORDS.is_match(last_q) {
                    Some(vec![ChatLink {
                        label: "내 정보".to_string(),
                        page: "medications".to_string(),
                    }])
                } else {
                    None
                }
            } else {
                None
            };
            if capability_question(last_q) || usage_question(last_q) {
                let (mut cap_events, response) =
                    _capability_talk(llm, prompts, &turns, links).await?;
                events.append(&mut cap_events);
                events.push(_done(response));
            } else {
                let (mut talk_events, response) =
                    _small_talk(llm, prompts, &turns, &question).await?;
                events.append(&mut talk_events);
                events.push(_done(response));
            }
            return Ok(events);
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
            anchor: None,
        };
        events.push(ChatEvent {
            event_type: "tool".to_string(),
            message: format!("{label} 찾는 중"),
            step: Some(step.clone()),
            text: None,
            response: None,
            error: None,
        });
        let ai_query = query.clone();
        let mut replaced = ToolContext {
            search_text: query.clone(),
            ..base_ctx.clone()
        };
        let mut result = run_tool(&action, &replaced);
        // AI가 검색어를 바꿔 적어 못 찾으면 원래 질문 문장으로 한 번 더 찾는다
        if result.observation.is_empty() && _search_key(&query) != _search_key(&search_text) {
            events.push(ChatEvent {
                event_type: "status".to_string(),
                message: format!("{label}: 원래 질문으로 다시 찾는 중"),
                step: None,
                text: None,
                response: None,
                error: None,
            });
            query = search_text.clone();
            replaced.search_text = query.clone();
            result = run_tool(&action, &replaced);
        }
        done.push(_Step {
            action: action.clone(),
            query: query.clone(),
            ai_query,
            thought,
            by_rule,
            result: result.clone(),
        });
        let found = !result.observation.is_empty();
        events.push(ChatEvent {
            event_type: "tool_done".to_string(),
            message: format!("{label}: {}", if found { "찾음" } else { "결과 없음" }),
            step: Some(AgentStep {
                query: query.clone(),
                found,
                ..step
            }),
            text: None,
            response: None,
            error: None,
        });
        let unsure_empty = base_ctx.unsure.lock().map(|v| v.is_empty()).unwrap_or(true);
        if !found && unsure_empty && loose_rules() {
            if typo_fact.is_empty() && correction_due(&done) {
                typo_candidates = correction_candidates(
                    &base_ctx,
                    &search_text,
                    LOOSE_CANDIDATES,
                    LOOSE_CANDIDATES,
                );
                typo_fact = candidates_fact(&typo_candidates);
                if typo_fact.is_empty() {
                    typo_fact = " ".to_string(); // 후보가 없어도 다시 찾지 않게 표시만
                }
                typo_at = done.len();
            }
            continue;
        }
        if !found && unsure_empty && correction_due(&done) {
            let candidates = correction_candidates(&base_ctx, &search_text, 1, _CORRECT_CANDIDATES);
            if !candidates.is_empty() {
                events.push(ChatEvent {
                    event_type: "status".to_string(),
                    message: "약 이름을 고쳐 다시 찾는 중".to_string(),
                    step: None,
                    text: None,
                    response: None,
                    error: None,
                });
            }
            for (action, query, thought, result) in correction_attempts(&base_ctx, &candidates) {
                let label = TOOLS
                    .get(action.as_str())
                    .map(|t| t.label.to_string())
                    .unwrap_or_else(|| action.to_string());
                let step = AgentStep {
                    thought: thought.clone(),
                    tool: label.clone(),
                    query: query.clone(),
                    found: false,
                    by_rule: true,
                    failed: false,
                    anchor: None,
                };
                events.push(ChatEvent {
                    event_type: "tool".to_string(),
                    message: format!("{label} 찾는 중"),
                    step: Some(step.clone()),
                    text: None,
                    response: None,
                    error: None,
                });
                done.push(_Step {
                    action: action.clone(),
                    query: query.clone(),
                    ai_query: query.clone(),
                    thought,
                    by_rule: true,
                    result: result.clone(),
                });
                let found = !result.observation.is_empty();
                events.push(ChatEvent {
                    event_type: "tool_done".to_string(),
                    message: format!("{label}: {}", if found { "찾음" } else { "결과 없음" }),
                    step: Some(AgentStep { found, ..step }),
                    text: None,
                    response: None,
                    error: None,
                });
                if found {
                    break;
                }
            }
        }
    }

    let steps: Vec<AgentStep> = done
        .iter()
        .map(|s| AgentStep {
            thought: s.thought.clone(),
            tool: TOOLS
                .get(s.action.as_str())
                .map(|t| t.label.to_string())
                .unwrap_or_else(|| s.action.to_string()),
            query: s.query.clone(),
            found: !s.result.observation.is_empty(),
            by_rule: s.by_rule,
            failed: false,
            anchor: None,
        })
        .collect();
    let tools_used: Vec<String> = done
        .iter()
        .filter_map(|s| TOOLS.get(s.action.as_str()).map(|t| t.label.to_string()))
        .collect();

    // 약 이름 없이 몸 상태·증상을 물었는데 자료가 없으면 일반 건강 정보로 답한다
    let unsure_empty = base_ctx.unsure.lock().map(|v| v.is_empty()).unwrap_or(true);
    if !_has_result(&done)
        && unsure_empty
        && general_health_question(&question)
        && let Some(reply) = _general_health_reply(llm, prompts, &turns).await?
    {
        events.push(ChatEvent {
            event_type: "answering".to_string(),
            message: "일반 건강 정보로 답변을 쓰는 중".to_string(),
            step: None,
            text: None,
            response: None,
            error: None,
        });
        events.extend(_deltas(&reply));
        events.push(_done(ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply,
            blocks: vec![],
            chat_id: String::new(),
            sources: vec![],
            label_sources: vec![],
            web_sources: vec![],
            record_sources: vec![],
            tools_used,
            steps,
            suggestions: vec![],
            links: vec![],
            emergency: false,
            place_map: None,
        }));
        return Ok(events);
    }

    let notice = if loose_rules() {
        done.iter()
            .flat_map(|s| s.result.notices.iter().cloned())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join("\n\n")
    } else {
        permit_notice(&done)
    };
    let lookup_fact = if loose_rules() {
        _lookup_failed_fact(&done)
    } else {
        String::new()
    };

    // 도구 결과가 하나도 없으면 AI를 부르지 않는다
    if !_has_result(&done) {
        events.push(ChatEvent {
            event_type: "status".to_string(),
            message: "비슷한 약 이름을 찾는 중".to_string(),
            step: None,
            text: None,
            response: None,
            error: None,
        });
        let unsure_snapshot: Vec<(String, String)> = base_ctx
            .unsure
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default();
        let mut suggestions = unsure_suggestions(&unsure_snapshot);
        if suggestions.is_empty() {
            suggestions = typo_candidates
                .iter()
                .map(|(w, n)| NameSuggestion {
                    original: w.clone(),
                    name: n.clone(),
                })
                .collect();
        }
        if suggestions.is_empty() {
            suggestions = base_ctx
                .web
                .suggest(&search_text, 3)
                .into_iter()
                .map(|x| NameSuggestion {
                    original: x.original,
                    name: x.name,
                })
                .collect();
        }
        let mut reply: Option<String> = None;
        if loose_rules() && !prompts.no_source.is_empty() {
            let (mut no_source_events, no_source) =
                _no_source_reply(llm, prompts, &turns, &lookup_fact, &suggestions).await?;
            events.append(&mut no_source_events);
            reply = no_source;
        }
        let reply = reply.unwrap_or_else(|| {
            with_notice(
                &notice,
                if suggestions.is_empty() {
                    NO_SOURCE_REPLY
                } else {
                    SUGGEST_REPLY
                },
            )
        });
        events.push(_done(ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply,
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
        }));
        return Ok(events);
    }

    // 4) 모은 도구 결과로 답변
    let mut context = _answer_context(&done);
    if loose_rules() && !context.is_empty() {
        context = format!(
            "[오늘] {}\n\n{context}",
            _pretty_day(&Local::now().format("%Y%m%d").to_string())
        );
        let name_fact = if typo_candidates.is_empty() {
            correction_fact(&done)
        } else {
            loose_correction_fact(&done, &typo_candidates, typo_at)
        };
        let facts = [name_fact, lookup_fact]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if !facts.is_empty() {
            context = format!("{facts}\n\n{context}");
        }
    }
    let used: Vec<&_Step> = done
        .iter()
        .filter(|s| !s.result.observation.is_empty())
        .collect();
    let lacking: Vec<String> = if loose_rules() {
        vec![]
    } else {
        missing_topics(&question, &context)
    };
    if !lacking.is_empty() {
        events.push(_done(ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply: with_notice(
                &notice,
                &topics_not_found_reply(
                    &lacking.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
                    None,
                ),
            ),
            sources: used.iter().flat_map(|s| s.result.sources.clone()).collect(),
            label_sources: used
                .iter()
                .flat_map(|s| s.result.label_sources.clone())
                .collect(),
            web_sources: used
                .iter()
                .flat_map(|s| s.result.web_sources.clone())
                .collect(),
            record_sources: used
                .iter()
                .flat_map(|s| s.result.record_sources.clone())
                .collect(),
            tools_used,
            steps,
            suggestions: vec![],
            links: vec![],
            emergency: false,
            place_map: None,
            blocks: vec![],
            chat_id: String::new(),
        }));
        return Ok(events);
    }
    events.push(ChatEvent {
        event_type: "answering".to_string(),
        message: "찾은 자료로 답변을 쓰는 중".to_string(),
        step: None,
        text: None,
        response: None,
        error: None,
    });
    // 오타 교정으로 찾았으면 무엇을 기준으로 답하는지 맨 먼저 밝힌다
    let fixed: Option<String> = if loose_rules() {
        None
    } else {
        corrected_name(&done)
    };
    if let Some(fixed) = &fixed {
        events.push(ChatEvent {
            event_type: "delta".to_string(),
            message: String::new(),
            step: None,
            text: Some(correction_note(fixed)),
            response: None,
            error: None,
        });
    }
    if !notice.is_empty() {
        let prefix = if fixed.is_some() { "\n\n" } else { "" };
        events.push(ChatEvent {
            event_type: "delta".to_string(),
            message: String::new(),
            step: None,
            text: Some(format!("{prefix}{notice}\n\n")),
            response: None,
            error: None,
        });
    }
    let from_web = done.iter().any(|s| s.result.from_web());
    let prescription = done.iter().any(|s| s.result.prescription);
    let mut reply: Option<String> = None;
    let symptom_steps: Vec<&&_Step> = used
        .iter()
        .filter(|s| s.result.drug_names.is_some() && !s.result.observation.is_empty())
        .collect();
    let from_records = done
        .iter()
        .any(|s| _RECORD_TOOLS.contains(&s.action.as_str()));
    if !loose_rules()
        && is_overview(&question)
        && !from_web
        && symptom_steps.is_empty()
        && !from_records
    {
        events.push(ChatEvent {
            event_type: "answering".to_string(),
            message: "설명서 내용을 항목별로 정리하는 중".to_string(),
            step: None,
            text: None,
            response: None,
            error: None,
        });
        let ids: HashMap<String, i64> = done
            .iter()
            .flat_map(|s| s.result.sources.iter())
            .filter(|src| src.kind == "human")
            .map(|src| (src.product_name.clone(), src.drug_id))
            .collect();
        let title = _overview_title(&context, &ids);
        let (mut overview_events, overview) =
            _overview_reply(llm, prompts, &context, prescription, title, true, "").await?;
        events.append(&mut overview_events);
        if let Some(overview) = overview {
            events.extend(_deltas(&overview));
            reply = Some(overview);
        }
    }
    // 증상(효능) 답은 약마다 그 약 카드만 주고 따로 쓴다 — 한 번에 주면 옆 약
    // 내용을 섞었음. 첫머리를 받지 못하면 아래에서 예전처럼 한 번에 쓴다.
    if reply.is_none() && loose_rules() && !from_records {
        let cards: Vec<(String, String)> = symptom_steps
            .iter()
            .filter(|s| s.result.symptom_section.is_empty())
            .flat_map(|s| s.result.symptom_cards.iter().cloned())
            .collect();
        if !cards.is_empty() && symptom_steps.len() == 1 {
            let focus = symptom_steps
                .iter()
                .find_map(|s| {
                    if s.result.symptom_focus.is_empty() {
                        None
                    } else {
                        Some(s.result.symptom_focus.clone())
                    }
                })
                .unwrap_or_default();
            let (mut card_events, card_reply) =
                symptom_card_reply(llm, prompts, &question, &turns, &cards, &focus).await?;
            events.append(&mut card_events);
            reply = card_reply;
        }
    }
    if reply.is_none() {
        let record_steps: Vec<&&_Step> = used
            .iter()
            .filter(|s| _RECORD_TOOLS.contains(&s.action.as_str()) && !s.result.appendix.is_empty())
            .collect();
        let record_names: Vec<String> = record_steps
            .iter()
            .flat_map(|s| s.result.record_names.iter().cloned())
            .collect();
        let hidden = if loose_rules() {
            None
        } else {
            Some(_hide_record_names(&context, &record_names, &question))
        };
        let shown_context: &str = hidden.as_deref().unwrap_or(&context);
        let length = if from_records && loose_rules() {
            prompts.length_short.clone()
        } else {
            _answer_length(prompts, &question, false)
        };
        // 증상 도구가 효능이 아닌 항목 글에서 찾았으면 그 항목 전용 지시로 답한다.
        let symptom_section = symptom_steps
            .iter()
            .find_map(|s| {
                if s.result.symptom_section.is_empty() {
                    None
                } else {
                    Some(s.result.symptom_section.clone())
                }
            })
            .unwrap_or_default();
        let system = prompts.answer_with_section(
            shown_context,
            &length,
            from_web,
            !symptom_steps.is_empty(),
            &[] as &[String],
            false,
            from_records,
            context.contains(NARCOTIC_MARK),
            &symptom_section,
        );
        let record_efficacies: Vec<String> = record_steps
            .iter()
            .flat_map(|s| {
                _LISTED_EFFICACY
                    .captures_iter(&s.result.appendix)
                    .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
                    .collect::<Vec<_>>()
            })
            .collect();
        let (mut answer_events, (text, blocked, flags)) = _stream_reply(
            llm,
            &system,
            &turns,
            &context,
            prescription,
            &[],
            from_records,
            &record_names,
            &record_efficacies,
            true,
            true,
        )
        .await?;
        events.append(&mut answer_events);
        let listing: String = record_steps
            .iter()
            .map(|s| s.result.appendix.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut text = text;
        if !listing.is_empty() && !blocked {
            if text.trim().is_empty() {
                text = RECORD_LIST_INTRO.to_string();
                events.push(ChatEvent {
                    event_type: "delta".to_string(),
                    message: String::new(),
                    step: None,
                    text: Some(text.clone()),
                    response: None,
                    error: None,
                });
            }
            events.push(ChatEvent {
                event_type: "delta".to_string(),
                message: String::new(),
                step: None,
                text: Some("\n\n".to_string() + &listing),
                response: None,
                error: None,
            });
            text = [text.trim(), listing.trim()]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
        }
        let mut part = _guard_reply(
            &text,
            blocked,
            &context,
            if from_web {
                WEB_NUMBER_REPLY
            } else {
                UNGROUNDED_REPLY
            },
            prescription,
            &[],
            &flags,
        );
        if !loose_rules()
            && !blocked
            && !part.is_empty()
            && !part.contains("의사")
            && !part.contains("약사")
        {
            part = format!("{part}\n\n{SUMMARY_CONSULT}");
            events.push(ChatEvent {
                event_type: "delta".to_string(),
                message: String::new(),
                step: None,
                text: Some("\n\n".to_string() + SUMMARY_CONSULT),
                response: None,
                error: None,
            });
        }
        if !loose_rules() && asked_topics(&question).iter().any(|t| t == "부작용") {
            part = ensure_serious_side_effect(&part, &context);
        }
        reply = Some(part);
    }
    let mut reply = reply.unwrap_or_default();
    // 병용 규칙이 찾은 경고는 AI가 빠뜨려도 답에 넣는다
    let warnings: Vec<(Vec<Vec<String>>, String)> = done
        .iter()
        .flat_map(|s| s.result.warnings.clone())
        .collect();
    reply = ensure_warnings(&reply, &warnings);
    if !loose_rules() && symptom_steps.is_empty() {
        let (fixed_reply, cautioned) = ensure_interaction_caution(&reply, &question, &context);
        reply = fixed_reply;
        if cautioned {
            let safety_re: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(&format!(r"\n*{}", regex::escape(SAFETY_NOTE))).unwrap()
            });
            reply = safety_re.replace_all(&reply, "").trim().to_string();
        }
    }
    if !symptom_steps.is_empty() {
        if !loose_rules() {
            let names: Vec<String> = symptom_steps
                .iter()
                .flat_map(|s| s.result.drug_names.clone().unwrap_or_default())
                .collect();
            reply = to_introduction(&drop_unlisted_drugs(&reply, &names));
        }
        reply = [reply]
            .into_iter()
            .chain(
                symptom_steps
                    .iter()
                    .map(|s| s.result.appendix.clone())
                    .collect::<HashSet<_>>(),
            )
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
    } else if symptom.as_ref().is_some_and(|s| !s.is_empty()) && !loose_rules() {
        reply = drop_unlisted_drugs(&reply, &[context.clone()]);
    }
    reply = with_notice(&notice, &reply);
    if let Some(fixed) = &fixed {
        reply = format!("{}\n\n{reply}", correction_note(fixed));
    }
    let used: Vec<&_Step> = done
        .iter()
        .filter(|s| !s.result.observation.is_empty())
        .collect();
    events.push(_done(ChatResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        reply,
        blocks: vec![],
        chat_id: String::new(),
        sources: used.iter().flat_map(|s| s.result.sources.clone()).collect(),
        label_sources: used
            .iter()
            .flat_map(|s| s.result.label_sources.clone())
            .collect(),
        web_sources: used
            .iter()
            .flat_map(|s| s.result.web_sources.clone())
            .collect(),
        record_sources: used
            .iter()
            .flat_map(|s| s.result.record_sources.clone())
            .collect(),
        tools_used,
        steps,
        suggestions: vec![],
        links: vec![],
        emergency: false,
        place_map: None,
    }));
    Ok(events)
}

/// 진행 상황 없이 최종 답변만 돌려준다 (POST /api/v1/chat).
pub async fn chat(
    embedder: &impl ChatEmbedder,
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    ctx_factory: impl Fn(String, Vec<f64>) -> ToolContext,
    messages: &[ChatMessage],
    drug_names: &[String],
) -> Result<ChatResponse, AppError> {
    let events = chat_events(embedder, llm, prompts, ctx_factory, messages, drug_names).await?;
    events
        .into_iter()
        .rev()
        .find_map(|e| e.response)
        .ok_or_else(AppError::internal)
}

static _LOOKUP_FAILED_FACT: &str = "[식약처 조회 실패] 식약처가 제때 답하지 않아 공식 약 설명서를 받지 못함 (잠시 뒤 다시 물으면 받을 수 있음)";

/// (실험) 자료 없이 AI 지식으로 답했을 때 끝에 붙이는 표시.
pub const AI_KNOWLEDGE_NOTE: &str = "※ 공식 약 설명서에서 찾지 못해 AI가 알고 있는 내용으로 답했어요. 틀릴 수 있으니 약사에게 꼭 확인하세요.";

fn _lookup_failed_fact(done: &[_Step]) -> String {
    if done.iter().any(|s| s.result.lookup_failed)
        && !done
            .iter()
            .any(|s| !s.result.sources.is_empty() || !s.result.label_sources.is_empty())
    {
        _LOOKUP_FAILED_FACT.to_string()
    } else {
        String::new()
    }
}

async fn _no_source_reply(
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    turns: &[ChatTurn],
    lookup_fact: &str,
    suggestions: &[NameSuggestion],
) -> Result<(Vec<ChatEvent>, Option<String>), AppError> {
    let status = if lookup_fact.is_empty() {
        "[찾은 자료 없음] 우리 약 데이터·식약처·백과사전에서 질문한 약 정보를 찾지 못함".to_string()
    } else {
        lookup_fact.to_string()
    };
    let mut lines = vec![status];
    if !suggestions.is_empty() {
        let names: Vec<String> = suggestions.iter().map(|x| x.name.clone()).collect();
        lines.push(format!(
            "[비슷한 이름] {} (답 아래 버튼으로 보임, 같은 약인지는 모름)",
            names.join(", ")
        ));
    }
    let facts = lines.join("\n");
    let mut events = vec![ChatEvent {
        event_type: "answering".to_string(),
        message: "AI가 알고 있는 내용으로 답변을 쓰는 중".to_string(),
        step: None,
        text: None,
        response: None,
        error: None,
    }];
    let (mut answer_events, (text, blocked, _)) = _stream_reply(
        llm,
        &(prompts.no_source.clone() + &facts),
        turns,
        &facts,
        false,
        &[],
        false,
        &[],
        &[],
        true,
        true,
    )
    .await?;
    events.append(&mut answer_events);
    if blocked || text.trim().is_empty() {
        return Ok((events, None));
    }
    events.push(ChatEvent {
        event_type: "delta".to_string(),
        message: String::new(),
        step: None,
        text: Some("\n\n".to_string() + AI_KNOWLEDGE_NOTE),
        response: None,
        error: None,
    });
    Ok((
        events,
        Some(format!("{}\n\n{AI_KNOWLEDGE_NOTE}", text.trim())),
    ))
}

/// 인사·잡담 답 (도구 없음).
async fn _small_talk(
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    turns: &[ChatTurn],
    question: &str,
) -> Result<(Vec<ChatEvent>, ChatResponse), AppError> {
    let mut events = vec![ChatEvent {
        event_type: "answering".to_string(),
        message: "답변을 쓰는 중".to_string(),
        step: None,
        text: None,
        response: None,
        error: None,
    }];
    let mut system = prompts.small_talk.clone();
    if loose_rules() {
        system.push_str(&format!(
            "\n(Now: {}, Korea time.)",
            Local::now().format("%Y-%m-%d %A %H:%M")
        ));
        system.push_str(&format!(
            "\n\nIf instead the user asks what you can do or how to use this app, follow this:\n{}",
            prompts.capability
        ));
    }
    let (answer_events, (raw, _, _)) = _stream_reply(
        llm,
        &system,
        turns,
        "",
        false,
        &[],
        false,
        &[],
        &[],
        false,
        false,
    )
    .await?;
    events.extend(answer_events);
    let reply = if loose_rules() {
        raw.trim().to_string()
    } else {
        paragraphize(&soften_endings(&flatten_markdown(&raw)), &[])
    };
    let links = if loose_rules() && _wants_med_link(question) {
        vec![ChatLink {
            label: "내 정보".to_string(),
            page: "medications".to_string(),
        }]
    } else {
        vec![]
    };
    Ok((
        events,
        ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply,
            blocks: vec![],
            chat_id: String::new(),
            sources: vec![],
            label_sources: vec![],
            web_sources: vec![],
            record_sources: vec![],
            tools_used: vec![],
            steps: vec![],
            suggestions: vec![],
            links,
            emergency: false,
            place_map: None,
        },
    ))
}

/// 할 수 있는 일을 물으면 AI가 기능 소개로 답한다.
async fn _capability_talk(
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    turns: &[ChatTurn],
    links: Option<Vec<ChatLink>>,
) -> Result<(Vec<ChatEvent>, ChatResponse), AppError> {
    let mut events = vec![ChatEvent {
        event_type: "answering".to_string(),
        message: "답변을 쓰는 중".to_string(),
        step: None,
        text: None,
        response: None,
        error: None,
    }];
    let (answer_events, (raw, blocked, _)) = _stream_reply(
        llm,
        &prompts.capability,
        turns,
        "",
        false,
        &[],
        false,
        &[],
        &[],
        false,
        true,
    )
    .await?;
    events.extend(answer_events);
    let reply = if loose_rules() {
        raw.trim().to_string()
    } else {
        soften_endings(&flatten_markdown(&raw))
    };
    let reply = if reply.trim().is_empty()
        || blocked
        || !crate::rules::chat_guard::safety::ungrounded_numbers(&reply, "").is_empty()
    {
        paragraphize(CAPABILITY_REPLY, &[])
    } else if loose_rules() {
        reply
    } else {
        paragraphize(&reply, &[])
    };
    Ok((
        events,
        ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply,
            blocks: vec![],
            chat_id: String::new(),
            sources: vec![],
            label_sources: vec![],
            web_sources: vec![],
            record_sources: vec![],
            tools_used: vec![],
            steps: vec![],
            suggestions: vec![],
            links: links.unwrap_or_default(),
            emergency: false,
            place_map: None,
        },
    ))
}

/// (실험 모드) 앞 답변 다시 정리 — 요약·다시 정리도 AI가 앞 답변을 보고 쓴다.
async fn _rewrite(
    llm: &impl ChatLlm,
    prompts: &ChatPrompts,
    messages: &[ChatMessage],
    previous: &str,
) -> Result<(Vec<ChatEvent>, ChatResponse), AppError> {
    let step = AgentStep {
        thought: "앞 답변을 다시 정리해요".to_string(),
        tool: REWRITE_TOOL.to_string(),
        query: String::new(),
        found: true,
        by_rule: true,
        failed: false,
        anchor: None,
    };
    let mut events = vec![ChatEvent {
        event_type: "answering".to_string(),
        message: "앞 답변을 다시 정리하는 중".to_string(),
        step: None,
        text: None,
        response: None,
        error: None,
    }];
    let system = prompts.answer(
        &format!("[앞 답변]\n{previous}"),
        "what the user asked for (for example shorter, simpler, or as a list). If the previous answer lists the user's \
         own drugs, the efficacy next to each drug is what its label says it is for, not the user's illness: do not say \
         the user had those conditions or that the drugs were prescribed for them",
        false,
        false,
        &[] as &[String],
        false,
        false,
        false,
    );
    let turns: Vec<ChatTurn> = messages
        .iter()
        .map(|m| ChatTurn {
            role: m.role.clone(),
            content: m.content.clone(),
        })
        .collect();
    let (answer_events, (text, blocked, flags)) = _stream_reply(
        llm,
        &system,
        &turns,
        previous,
        false,
        &[],
        false,
        &[],
        &[],
        true,
        true,
    )
    .await?;
    events.extend(answer_events);
    let reply = _guard_reply(
        &text,
        blocked,
        previous,
        UNGROUNDED_REPLY,
        false,
        &[],
        &flags,
    );
    Ok((
        events,
        ChatResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            reply,
            blocks: vec![],
            chat_id: String::new(),
            sources: vec![],
            label_sources: vec![],
            web_sources: vec![],
            record_sources: vec![],
            tools_used: vec![REWRITE_TOOL.to_string()],
            steps: vec![step],
            suggestions: vec![],
            links: vec![],
            emergency: false,
            place_map: None,
        },
    ))
}

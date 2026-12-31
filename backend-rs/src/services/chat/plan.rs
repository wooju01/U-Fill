//! 다음 행동 고르기: 키워드 힌트, 요약 요청, 규칙 안전망, AI 계획(생각 스트리밍), 단계 이름 붙이기.

use std::collections::HashSet;
use std::sync::LazyLock;

use chrono::Local;
use regex::Regex;
use serde_json::{Value, json};

use crate::{
    errors::AppError,
    prompts::base::ChatPrompts,
    providers::llm::ChatTurn,
    providers::web_search::{clean_query, keywords},
    rules::{
        chat_guard::soften_endings,
        symptoms::{capability_question, usage_question},
    },
    schemas::chat::{ChatEvent, ChatMessage},
    services::chat::reply::_split_ws_sentences,
    services::chat_tools::{
        ANSWER, FOOD_WORDS, NO_TOOL, SEARCH_CHAIN, TOOLS, ToolResult, asked_topics, loose_rules,
        records::_parse_dates,
    },
};

/// 약·건강과 관련 없는 질문 — 검색 없이 정해진 안내로 답한다 (decide가 돌려주는 행동, AI에게는 보이지 않음).
pub const OFF_TOPIC: &str = "off_topic";

/// 한 질문에 부를 수 있는 도구 수.
pub const MAX_STEPS: usize = 4;
/// (실험 모드) 여러 약을 글로 물어도 코드가 약마다 나누지 않고 AI가 한 흐름에서 찾는다 — 약마다 찾을 자리를 둔다.
pub const MAX_STEPS_LOOSE: usize = 6;

/// (실험 모드) 앞 답변을 다시 정리해 달라는 말('요약해 줘')은 낱말 규칙이 아니라 AI 계획이 고른다.
pub const REWRITE_ACTION: &str = "rewrite_previous";
/// 요약 요청 단계의 도구 이름 (화면에 보임).
pub const REWRITE_TOOL: &str = "앞 답변 요약";
pub const _QUERY_LIMIT: usize = 40;

pub const _SEARCH_TURNS: usize = 3;

#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn _PLAN_SCHEMA() -> Value {
    json!({
        "type": "object",
        "properties": {
            "thought": {"type": "string", "maxLength": 120},
            "action": {"type": "string", "enum": plan_action_enum()},
            "query": {"type": "string", "maxLength": _QUERY_LIMIT},
        },
        "required": ["thought", "action", "query"],
    })
}

fn plan_action_enum() -> Vec<String> {
    let mut actions: Vec<String> = TOOLS.keys().map(|s| s.to_string()).collect();
    actions.sort();
    actions.push(ANSWER.to_string());
    actions.push(NO_TOOL.to_string());
    actions.push(REWRITE_ACTION.to_string());
    actions
}

static _OVERVIEW_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"뭐야|뭔가요|뭐예요|뭐에요|무슨\s*약|어떤\s*약|알려|설명|정보").unwrap()
});

/// 약 이름만 묻거나 약 전체·효능을 묻는 질문인지 (부작용 등 다른 항목을 콕 집어 물으면 아님).
pub fn is_overview(question: &str) -> bool {
    let asked = asked_topics(question);
    if asked == ["효능"] {
        // 효능(효과)만 물어도 효능·부작용 등을 항목별로 (labels.whole_drug_question과 같은 기준)
        return true;
    }
    if !asked.is_empty() {
        return false;
    }
    question.split_whitespace().count() == 1 || _OVERVIEW_WORDS.is_match(question)
}

/// 답변 길이 지시. 통째로 물으면 목록 지시, 아니면 짧게.
pub fn _answer_length(prompts: &ChatPrompts, question: &str, one_of_many: bool) -> String {
    if loose_rules() {
        // (실험 브랜치) 목록으로 쓸지 글로 쓸지 코드가 질문을 보고 정하지 않고 AI가 정한다
        // Python과 같은 우선순위: length_whole_drug가 있으면 먼저, 없으면 overview 계열.
        let listed = if !prompts.length_whole_drug.is_empty() {
            prompts.length_whole_drug.clone()
        } else if one_of_many {
            prompts.length_overview_one.clone()
        } else {
            prompts.length_overview.clone()
        };
        // (사용자 요청) 글 답도 markdown(굵은 글씨·'- ' 목록)으로, 쓸지는 AI가 정한다
        return format!(
            "{}. But if the user asked about one specific drug as a whole \
             (only its name, what it is, or what it is for — not a symptom or a single topic), write instead {listed}",
            if prompts.length_markdown.is_empty() {
                prompts.length_short.clone()
            } else {
                prompts.length_markdown.clone()
            },
        );
    }
    if !is_overview(question) {
        return prompts.length_short.clone();
    }
    if one_of_many {
        prompts.length_overview_one.clone()
    } else {
        prompts.length_overview.clone()
    }
}

/// 계획 프롬프트의 {tools} 자리: 도구 목록 + answer·none.
fn _tool_lines() -> String {
    // 결정적 순서로 (파이썬은 등록 순서. Rust 쪽 TOOLS가 순서가 없으면 이름순 — 배선 보고 참고).
    let mut names: Vec<&str> = TOOLS.keys().copied().collect();
    names.sort();
    let mut out = String::new();
    for name in names {
        if let Some(tool) = TOOLS.get(name) {
            out.push_str(&format!("- {name}: {}\n", tool.description));
        }
    }
    out.push_str(&format!(
        "- {ANSWER}: When the results under [What has been done so far] can answer the question\n"
    ));
    out.push_str(&format!(
        "- {NO_TOOL}: Small talk or anything not about drugs or health (greetings, thanks, anime, food, weather, hobbies...) \
         that needs no drug information (first step only)\n"
    ));
    out
}

/// (실험 모드) 앞 답변 다시 정리하기 — 실험 모드에서만 계획 목록에 보인다.
fn _rewrite_line() -> String {
    format!(
        "- {REWRITE_ACTION}: The user asks you to redo your previous answer (shorter, simpler, as a list, a summary) \
         and needs no new information (first step only)\n"
    )
}

#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn _SUMMARY_SCHEMA() -> Value {
    json!({
        "type": "object",
        "properties": {
            "side_effects": {"type": "array", "items": {"type": "string", "maxLength": 20}, "maxItems": 3},
            "avoid": {"type": "array", "items": {"type": "string", "maxLength": 30}, "maxItems": 2},
        },
        "required": ["side_effects", "avoid"],
    })
}

pub(crate) static _REWRITE_REQUEST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"요약|간략|짧게|간단(?:히|하게)|한\s*줄로|줄여|핵심만|다시\s*정리|정리해").unwrap()
});
static _VERB_PIECE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:해|줘|요|서|게|고)$").unwrap());

/// 요약 요청에 같이 쓰는 말 — 약 이름이 아니다.
static _REWRITE_FILLER: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    [
        "대신",
        "그럼",
        "그냥",
        "다시",
        "한번",
        "한번만",
        "좀",
        "조금",
        "방금",
        "아까",
        "지금",
        "이거",
        "이것",
        "그거",
        "그것",
        "저거",
        "저것",
        "위",
        "위에",
        "앞",
        "앞에",
        "내용",
        "답변",
        "대답",
        "설명",
        "정보",
        "말",
        "각각",
        "둘다",
        "셋다",
        "모두",
        "전부",
        "다들",
        "약들",
        "이것들",
        "그것들",
        "모든",
        "전체",
    ]
    .into_iter()
    .collect()
});

/// 마지막 질문이 앞 답변을 다시 정리해 달라는 요청이면 그 앞 답변, 아니면 `None`.
///
/// '타이레놀 요약해 줘'처럼 앞 답변에 없는 약 이름이 있으면 새 질문으로 보고 찾는다.
pub fn rewrite_target(messages: &[ChatMessage]) -> Option<String> {
    let question = messages.last()?.content.clone();
    let previous = messages[..messages.len().saturating_sub(1)]
        .iter()
        .rev()
        .find(|m| m.role == "assistant")
        .map(|m| m.content.clone())?;
    if previous.is_empty() || !_REWRITE_REQUEST.is_match(&question) {
        return None;
    }
    let stripped = _REWRITE_REQUEST.replace_all(&question, " ");
    let rest: Vec<String> = keywords(&stripped, 5)
        .into_iter()
        .filter(|w| !_VERB_PIECE.is_match(w) && !_REWRITE_FILLER.contains(w.as_str()))
        .collect();
    if rest.iter().all(|w| previous.contains(w)) {
        Some(previous)
    } else {
        None
    }
}

/// 약 이름이 아닌 사람·음식 낱말 (음식 낱말 포함).
pub static _NOT_DRUG_WORDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    let mut words: HashSet<&'static str> = [
        "임산부",
        "임신",
        "임신부",
        "수유",
        "수유부",
        "어린이",
        "아이",
        "아기",
        "노인",
        "고령자",
        "각각",
        "둘다",
        "셋다",
        "모두",
        "전부",
        "다들",
        "약들",
        "이것들",
        "그것들",
    ]
    .into_iter()
    .collect();
    words.extend(FOOD_WORDS.iter().copied());
    words
});

pub const FOOD_HINT: &str = "lookup_drug_label";
/// 실험: 내 정보 도구 하나.
pub const RECORDS_BY_DATE: &str = "get_my_records";
/// 내 정보(내 약·내 기록)를 보는 도구 — 약 이름 도구가 못 찾았을 때 힌트에 있으면 이쪽으로.
pub(crate) static _RECORD_TOOLS: &[&str] = &[RECORDS_BY_DATE];
/// 힌트 키워드 (결정하지 않고 AI에게 알려만 준다). 맞는 것을 모두 알려 준다.
static _KEYWORD_HINTS: &[(&str, &str)] = &[
    (r"같이|함께|병용|겹치|중복", "check_interactions"),
    (r"술|음주|자몽|우유|커피|콜라|주스|녹차|음식", FOOD_HINT),
    (
        r"최근\s*에?\s*(?:내가\s*|제가\s*)?(먹은|먹었|받은|받았|처방|복용한)",
        RECORDS_BY_DATE,
    ),
    (
        r"내\s*약|내가\s*(먹는|먹고|먹은|먹었|복용)|복용\s*중|등록한|(지금|요즘|현재)\s*(먹는|먹고|복용)|먹고\s*있는\s*약",
        RECORDS_BY_DATE,
    ),
    (
        r"날짜|기록|내역|메모|진찰|진료|며칠|언제|기간",
        RECORDS_BY_DATE,
    ),
    (
        r"(?:받은|받았던|받았는|처방\s*받|조제\s*받)\s*약|\d{1,2}\s*월\s*(?:에|달|쯤)",
        RECORDS_BY_DATE,
    ),
    (
        r"^\s*(안녕|고마워|고맙|감사|반가|ㅎㅇ|하이|수고|잘\s*가|ㅋㅋ|ㅎㅎ)|누구(야|세요|니)\s*\??\s*$",
        NO_TOOL,
    ),
    (
        r"(^|[\s.,?!])(너|넌|니|당신|자네)[\s.,?!].*(뭐해|뭐했|뭐하|뭐야|뭐니|누구야|누구니|몇\s*살)|^(오늘|지금|요즘)\s*(너|니|당신)?\s*(뭐해|뭐했|뭐하)|심심|날씨\s*어때|배고파|배고프|졸려($|[\s?.!])|놀자",
        NO_TOOL,
    ),
    (r"끝말잇기|가위바위보|묵찌빠", NO_TOOL),
];

fn _keyword_hint_res() -> Vec<(Regex, &'static str)> {
    _KEYWORD_HINTS
        .iter()
        .map(|(pattern, tool)| (Regex::new(pattern).unwrap(), *tool))
        .collect()
}

static _RECORD_FILLER: LazyLock<Regex> = LazyLock::new(|| {
    // Python `fullmatch` 상당: 낱말 전체가 맞아야 한다 (`\A...\z`).
    // 앵커 없이 `is_match`만 쓰면 전부 선택인 패턴이 빈 문자열에 맞아 모든 낱말이 true가 된다.
    Regex::new(
        r"\A(?:최근|요즘|지금|현재|오늘|어제|무슨|어떤|이름|목록|날짜|언제|내|나|제|복용|처방|조제|정보|기록)?(?:무슨|어떤|먹은|먹는|받은)?약?(?:들|이름|목록)?\z",
    )
    .unwrap()
});

/// 검색어·질문의 낱말이 모두 내 정보 질문의 말인지 (약 이름이 없음).
fn _record_filler_only(text: &str) -> bool {
    let words = keywords(text, 5);
    !words.is_empty() && words.iter().all(|w| _RECORD_FILLER.is_match(w))
}

/// '무슨약이있어?'처럼 약 이름 없이 이어 묻는 말이면 바로 앞 질문의 내 정보 힌트를 이어받는다.
pub fn record_follow_up_hints(question: &str, earlier: &[String]) -> Vec<String> {
    if earlier.is_empty() || !_record_filler_only(question) {
        return vec![];
    }
    keyword_hints(&earlier[earlier.len() - 1])
        .into_iter()
        .filter(|t| _RECORD_TOOLS.contains(&t.as_str()))
        .collect()
}

/// 질문 키워드로 맞을 가능성이 높은 행동들 (순서 = 규칙 순서).
pub fn keyword_hints(question: &str) -> Vec<String> {
    let mut hints = vec![];
    for (pattern, tool) in _KEYWORD_HINTS {
        if Regex::new(pattern).is_ok_and(|re| re.is_match(question)) {
            hints.push(tool.to_string());
        }
    }
    // 날짜를 적었으면 그날 기록을 바로 본다
    if !_parse_dates(question, 10).is_empty() {
        hints.insert(0, RECORDS_BY_DATE.to_string());
    }
    // '같이 먹으면 안 되는 음식'처럼 음식 낱말이 있으면 '같이'는 음식 이야기다
    if hints.contains(&FOOD_HINT.to_string()) && hints.contains(&"check_interactions".to_string()) {
        hints.retain(|h| h != "check_interactions");
    }
    let mut seen = HashSet::new();
    hints
        .into_iter()
        .filter(|h| seen.insert(h.clone()))
        .collect()
}

/// 에이전트가 한 단계에서 한 일.
#[derive(Debug, Clone)]
pub struct _Step {
    pub action: String,
    pub query: String,
    /// AI가 처음 적은 검색어 (못 찾아 원래 질문으로 다시 찾았으면 query와 다르다).
    pub ai_query: String,
    pub thought: String,
    pub by_rule: bool,
    pub result: ToolResult,
}

pub fn _search_key(query: &str) -> String {
    let mut words = keywords(query, 5);
    if words.is_empty() {
        return query.to_string();
    }
    words.sort();
    words.join(" ")
}

/// AI가 적은 검색어의 낱말이 대화 어디에도 없는지.
pub fn _invented_query(query: &str, turns: &[ChatTurn]) -> bool {
    let words = keywords(query, 5);
    if words.is_empty() {
        return false;
    }
    let said: String = turns
        .iter()
        .map(|t| t.content.replace(char::is_whitespace, ""))
        .collect();
    !words.iter().any(|w| {
        let plain: String = w.replace(char::is_whitespace, "");
        let head: String = plain.chars().take(3).collect();
        !head.is_empty() && said.contains(&head)
    })
}

static _WHAT_DRUG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:어떤|무슨)\s*약\s*(?:이야|이에요|예요|인가|이니|이지|일까|이죠)|뭐(?:야|예요|에요|임)\s*[?？]?\s*$")
        .unwrap()
});

/// AI가 적은 검색어 낱말이 마지막 질문에 그대로 있는지.
fn _in_question(query: &str, turns: &[ChatTurn]) -> bool {
    let asked = turns
        .last()
        .map(|t| t.content.replace(char::is_whitespace, ""))
        .unwrap_or_default();
    let words: Vec<String> = keywords(query, 5)
        .into_iter()
        .map(|w| w.replace(char::is_whitespace, ""))
        .collect();
    !words.is_empty() && words.iter().any(|w| !w.is_empty() && asked.contains(w))
}

pub(crate) fn _has_result(done: &[_Step]) -> bool {
    done.iter().any(|s| !s.result.observation.is_empty())
}

/// AI 대신 규칙이 다음 행동을 정한다.
pub fn rule_next(done: &[_Step], hints: &[String]) -> String {
    if _has_result(done) {
        return ANSWER.to_string();
    }
    if done.is_empty() {
        return hints
            .first()
            .cloned()
            .unwrap_or_else(|| SEARCH_CHAIN[0].to_string());
    }
    let used: HashSet<&str> = done.iter().map(|s| s.action.as_str()).collect();
    if hints.contains(&SYMPTOM_ACTION.to_string()) && !used.contains(SYMPTOM_ACTION) {
        return SYMPTOM_ACTION.to_string();
    }
    // 병용 규칙에서 못 찾았으면 식약처 설명서의 상호작용·주의사항을 먼저 본다
    if used.contains("check_interactions") && !used.contains("lookup_drug_label") {
        return "lookup_drug_label".to_string();
    }
    if let Some(nxt) = SEARCH_CHAIN.iter().find(|tool| !used.contains(*tool)) {
        return nxt.to_string();
    }
    // 약 정보 순서로도 못 찾았으면 힌트에 있던 특별 도구를 태운다
    for t in hints {
        if _SPECIAL_TOOLS.contains(&t.as_str()) && !used.contains(t.as_str()) {
            return t.clone();
        }
    }
    ANSWER.to_string()
}

static _THOUGHT_CONCLUSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"없습니다|없어요|없다\b|안전|괜찮|문제\s*없|(먹어|드셔|복용해)도\s*(됩|돼)")
        .unwrap()
});
pub const _THOUGHT_LIMIT: usize = 60;

static _THOUGHT_INTENT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"찾|검색|확인|알아보|살펴|조회|봐야|본다|볼게|보겠").unwrap());
/// 생각(thought)은 검사 없이 화면에 바로 보이므로 결론처럼 보이는 말은 내보내지 않는다.
#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn _THOUGHT_CONCLUSION() -> &'static Regex {
    &_THOUGHT_CONCLUSION_RE
}
/// 생각에는 '무엇을 왜 찾는지'만 보인다.
#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn _THOUGHT_INTENT() -> &'static Regex {
    &_THOUGHT_INTENT_RE
}

/// 문장 나누기는 `reply::_split_ws_sentences`를 쓴다 (같은 Python 정규식).
/// 단정이 섞이면 찾는다는 문장만 남긴다.
pub fn _clean_thought(thought: &str, action: &str) -> String {
    let label = TOOLS.get(action).map(|t| t.label).unwrap_or("");
    let kept: Vec<&str> = _split_ws_sentences(thought)
        .into_iter()
        .filter(|x| _THOUGHT_INTENT_RE.is_match(x))
        .collect();
    let thought = kept.join(" ");
    if thought.is_empty() || _THOUGHT_CONCLUSION_RE.is_match(&thought) {
        return if label.is_empty() {
            String::new()
        } else {
            format!("'{label}' 도구로 찾아볼게요")
        };
    }
    let thought = soften_endings(&thought);
    let chars: Vec<char> = thought.chars().collect();
    if chars.len() <= _THOUGHT_LIMIT {
        thought
    } else {
        chars[.._THOUGHT_LIMIT - 1].iter().collect::<String>() + "…"
    }
}

/// 규칙이 정한 단계의 검색어: AI가 앞에서 적은 약 이름이 있으면 그것, 없으면 질문 문장.
pub fn _rule_query(done: &[_Step], default_query: &str) -> String {
    for s in done.iter().rev() {
        if !s.ai_query.is_empty() && s.ai_query != default_query {
            return s.ai_query.clone();
        }
    }
    default_query.to_string()
}

/// 계획 프롬프트의 {hint} 자리.
pub fn _hint_text(prompts: &ChatPrompts, hints: &[String]) -> String {
    if hints.is_empty() {
        String::new()
    } else {
        prompts.hint.replace("{hints}", &hints.join(", "))
    }
}

/// 계획 프롬프트의 {done} 자리: 지금까지 한 일.
pub fn _done_text(done: &[_Step], limit: i64, facts: &str) -> String {
    if done.is_empty() {
        return "(nothing yet)\n".to_string();
    }
    let lim = limit.max(0) as usize;
    let mut lines = vec![];
    for (i, s) in done.iter().enumerate() {
        let obs_chars: String = s.result.observation.chars().take(lim).collect();
        let obs = if obs_chars.is_empty() {
            "결과 없음".to_string()
        } else {
            obs_chars
        };
        lines.push(format!(
            "{}. {}(query='{}') → {}",
            i + 1,
            s.action,
            s.query,
            obs
        ));
    }
    let tail = if facts.is_empty() {
        String::new()
    } else {
        format!("{facts}\n")
    };
    lines.join("\n") + "\n" + &tail
}

static _PARTIAL_THOUGHT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""thought"\s*:\s*"((?:[^"\\]|\\.)*)(")?"#).unwrap());

/// 만들어지는 중인 JSON에서 (생각 글자, 칸이 닫혔는지). 아직 생각 칸이 없으면 `None`.
pub fn _partial_thought(raw: &str) -> Option<(String, bool)> {
    let caps = _PARTIAL_THOUGHT_RE.captures(raw)?;
    let mut body = caps.get(1)?.as_str().to_string();
    if body.ends_with('\\') && !body.ends_with("\\\\") {
        body.pop(); // 반쯤 온 이스케이프는 다음 조각에서
    }
    let text = serde_json::from_str::<String>(&format!("\"{body}\""))
        .unwrap_or_else(|_| body.replace("\\\"", "\""));
    Some((text, caps.get(2).is_some()))
}

/// 스트리밍 중 화면에 보여도 되는 생각.
pub fn _visible_thought(text: &str, closed: bool) -> Option<String> {
    let mut text = text.to_string();
    if !closed {
        text = match text.rfind(' ') {
            Some(i) => text[..i].to_string(),
            None => String::new(),
        };
    }
    text = text.trim().to_string();
    if _THOUGHT_CONCLUSION_RE.is_match(&text) {
        return None;
    }
    let parts: Vec<&str> = _split_ws_sentences(&text);
    let (finished, last) = if closed {
        (parts.clone(), "")
    } else {
        match parts.split_last() {
            Some((l, f)) => (f.to_vec(), *l),
            None => (vec![], ""),
        }
    };
    let mut keep: Vec<&str> = finished
        .into_iter()
        .filter(|x| _THOUGHT_INTENT_RE.is_match(x))
        .collect();
    if !last.is_empty() {
        keep.push(last);
    }
    let shown = keep.join(" ");
    let chars: Vec<char> = shown.chars().collect();
    Some(if chars.len() <= _THOUGHT_LIMIT {
        shown
    } else {
        chars[.._THOUGHT_LIMIT - 1].iter().collect::<String>() + "…"
    })
}

/// 계획 JSON 한 덩어리를 읽는다. 깨졌으면 빈 맵.
pub fn _plan_json(raw: &str) -> serde_json::Map<String, Value> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn _repair_suffix() -> String {
    let mut actions: Vec<String> = TOOLS.keys().map(|s| s.to_string()).collect();
    actions.sort();
    actions.extend([ANSWER.to_string(), NO_TOOL.to_string()]);
    let actions = actions.join(", ");
    format!(
        "\n[Fix the format] Your previous plan had the wrong format, so it could not be used. \
         Answer again with a single JSON object filling the three fields below. Do not write any other characters.\n\
         - thought: what you are looking for and why, within 30 characters \
         (예: 타이레놀 부작용을 찾으려고). \
         Do not write conclusions like '없다', '안전하다', or '먹어도 된다'.\n\
         - action: copy exactly one of the following ({actions}). Do not add explanations after it.\n\
         - query: copy the drug name exactly as it appears in the last question (empty string when there is none). \
         Do not change or add anything."
    )
}

fn _tool_hints(hints: &[String]) -> bool {
    hints.iter().any(|h| h != NO_TOOL)
}

/// 다음 행동 하나: (보낸 생각 이벤트들, (행동, 검색어, 생각, 규칙이 정했는지)).
///
/// 계획을 받는 동안 AI의 생각을 'thought' 이벤트로 흘려 보낸다(받은 데까지의 전체 글, 바뀔 때만).
#[allow(clippy::too_many_arguments)]
pub async fn decide(
    llm: &impl crate::services::chat::ChatLlm,
    prompts: &ChatPrompts,
    turns: &[ChatTurn],
    done: &[_Step],
    hints: &[String],
    default_query: &str,
    off_topic: Option<&dyn Fn() -> bool>,
    facts: &str,
) -> Result<(Vec<ChatEvent>, (String, String, String, bool)), AppError> {
    // 안전망: 도구는 AI가 고르고, 규칙은 AI가 고른 길이 막혔을 때만 나선다
    let last_failed_name_tool = done.last().filter(|last| {
        _NAME_TOOLS.contains(&last.action.as_str()) && last.result.observation.is_empty()
    });
    if !loose_rules()
        && last_failed_name_tool.is_some()
        && hints.contains(&SYMPTOM_ACTION.to_string())
        && !done.iter().any(|s| s.action == SYMPTOM_ACTION)
    {
        return Ok((
            vec![],
            (
                SYMPTOM_ACTION.to_string(),
                _rule_query(done, default_query),
                "(규칙) 약 이름으로 못 찾아 증상으로 약 찾기".to_string(),
                true,
            ),
        ));
    }
    if !loose_rules() && last_failed_name_tool.is_some() {
        let used: HashSet<&str> = done.iter().map(|s| s.action.as_str()).collect();
        if let Some(record) = hints
            .iter()
            .find(|t| _RECORD_TOOLS.contains(&t.as_str()) && !used.contains(t.as_str()))
        {
            return Ok((
                vec![],
                (
                    record.clone(),
                    _rule_query(done, default_query),
                    "(규칙) 약 이름으로 못 찾아 내 정보에서 찾기".to_string(),
                    true,
                ),
            ));
        }
    }

    let today = Local::now().format("%Y-%m-%d").to_string();
    let mut tools_block = _tool_lines();
    if loose_rules() {
        tools_block.push_str(&_rewrite_line());
        tools_block.push_str(&format!("(Today is {today}.)\n"));
    }
    let system = prompts
        .plan
        .replace("{tools}", &tools_block)
        .replace("{hint}", &_hint_text(prompts, hints))
        .replace(
            "{done}",
            &_done_text(done, prompts.plan_observation_limit, facts),
        );
    let mut events = vec![];
    let mut decision = serde_json::Map::new();
    let mut action: Option<String> = None;
    for attempt in 0..2 {
        let sys = if attempt == 0 {
            system.clone()
        } else {
            system.clone() + &_repair_suffix()
        };
        let pieces = llm
            .chat_json_stream(&sys, turns, &_PLAN_SCHEMA())
            .await
            .map_err(|e| AppError::new(e.code, e.message.clone(), e.status))?;
        let mut raw = String::new();
        let mut shown = String::new();
        let mut stopped = false;
        for piece in pieces {
            raw.push_str(&piece);
            if stopped {
                continue;
            }
            let Some((text, closed)) = _partial_thought(&raw) else {
                continue;
            };
            let Some(visible) = _visible_thought(&text, closed) else {
                stopped = true; // 결론 말이 나왔으면 그 뒤 생각은 보이지 않는다
                continue;
            };
            if visible != shown {
                shown = visible.clone();
                events.push(ChatEvent {
                    event_type: "thought".to_string(),
                    message: String::new(),
                    step: None,
                    text: Some(visible),
                    response: None,
                    error: None,
                });
            }
        }
        decision = _plan_json(&raw);
        let got = decision
            .get("action")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let valid = got.as_ref().is_some_and(|a| {
            TOOLS.contains_key(a.as_str())
                || [ANSWER, NO_TOOL, REWRITE_ACTION].contains(&a.as_str())
        });
        if valid {
            action = got;
            break;
        }
    }
    let thought = decision
        .get("thought")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let raw_query = decision
        .get("query")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mut query = clean_query(&raw_query);
    let query_chars: String = query.chars().take(_QUERY_LIMIT).collect();
    query = if query_chars.is_empty() {
        default_query.to_string()
    } else {
        query_chars
    };
    if _RECORD_TOOLS.contains(&action.as_deref().unwrap_or("")) && !raw_query.is_empty() {
        query = raw_query.chars().take(_QUERY_LIMIT).collect();
    }
    let action = action.unwrap_or_default();
    if !loose_rules() && _NAME_TOOLS.contains(&action.as_str()) && _record_filler_only(&query) {
        let used: HashSet<&str> = done.iter().map(|s| s.action.as_str()).collect();
        if let Some(record) = hints
            .iter()
            .find(|t| _RECORD_TOOLS.contains(&t.as_str()) && !used.contains(t.as_str()))
        {
            return Ok((
                events,
                (
                    record.clone(),
                    _rule_query(done, default_query),
                    "(규칙) 약 이름이 없는 내 정보 질문이라 내 정보에서 찾기".to_string(),
                    true,
                ),
            ));
        }
    }
    if !loose_rules() && _NAME_TOOLS.contains(&action.as_str()) && _invented_query(&query, turns) {
        if done.is_empty() && !_tool_hints(hints) && off_topic.is_none_or(|f| f()) {
            return Ok((
                events,
                (
                    NO_TOOL.to_string(),
                    String::new(),
                    "(규칙) 질문에 약 이름이 없어 찾지 않고 잡담으로 답함".to_string(),
                    true,
                ),
            ));
        }
        query = default_query.to_string();
    }
    // 같은 검색인지는 검색어에서 뽑은 약 이름으로 본다
    let mut previous = HashSet::new();
    for s in done {
        previous.insert((s.action.clone(), _search_key(&s.query)));
        previous.insert((s.action.clone(), _search_key(&s.ai_query)));
    }

    let mut reason: Option<&str> = None;
    // 두 경우 모두 AI 응답이 규칙에 어긋나 규칙으로 진행한다 (파이썬 `elif` 두 가지와 같은 조건).
    if action == REWRITE_ACTION && !loose_rules()
        || !TOOLS.contains_key(action.as_str())
            && ![ANSWER, NO_TOOL, REWRITE_ACTION].contains(&action.as_str())
    {
        reason = Some("AI 응답 형식이 맞지 않아 규칙으로 진행");
    } else if (action == NO_TOOL || action == REWRITE_ACTION) && !done.is_empty() {
        // 잡담은 첫 단계에서만 — 이미 도구를 썼으면 답하기로 본다
        return Ok((
            events,
            (
                ANSWER.to_string(),
                String::new(),
                _clean_thought(&thought, &action),
                false,
            ),
        ));
    } else if loose_rules() && action == ANSWER && done.is_empty() {
        // (실험 브랜치) 도구 없이 바로 답하기를 고르면 AI가 자유롭게 답한다(잡담 답)
        return Ok((
            events,
            (
                NO_TOOL.to_string(),
                String::new(),
                _clean_thought(&thought, &action),
                false,
            ),
        ));
    } else if !loose_rules()
        && action == NO_TOOL
        && !hints.contains(&NO_TOOL.to_string())
        && (_tool_hints(hints) || off_topic.is_none() || off_topic.is_some_and(|f| !f()))
        && !capability_question(turns.last().map(|t| t.content.as_str()).unwrap_or(""))
        && !usage_question(turns.last().map(|t| t.content.as_str()).unwrap_or(""))
    {
        reason = Some("인사·감사 표현이 없어 잡담 대신 약 정보를 찾음");
    } else if !loose_rules() && action == ANSWER && !_has_result(done) {
        reason = Some("아직 찾은 자료가 없어 다음 자료를 찾음");
    } else if TOOLS.contains_key(action.as_str())
        && previous.contains(&(action.clone(), _search_key(&query)))
    {
        reason = Some("같은 검색을 반복해서 규칙으로 진행");
    } else if _ONCE_TOOLS.contains(&action.as_str()) && done.iter().any(|s| s.action == action) {
        reason = Some("같은 확인을 반복해서 규칙으로 진행");
    }

    if !loose_rules()
        && reason.is_none()
        && action == SYMPTOM_ACTION
        && !hints.contains(&SYMPTOM_ACTION.to_string())
        && !turns.is_empty()
        && _WHAT_DRUG.is_match(&turns[turns.len() - 1].content)
        && !_in_question(&query, turns)
    {
        reason = Some("질문에 증상 표현이 없어 약 이름으로 찾음");
    }
    if !loose_rules()
        && reason.is_none()
        && _NAME_TOOLS.contains(&action.as_str())
        && done
            .iter()
            .any(|s| _RECORD_TOOLS.contains(&s.action.as_str()) && !s.result.observation.is_empty())
        && asked_topics(turns.last().map(|t| t.content.as_str()).unwrap_or("")).is_empty()
    {
        return Ok((
            events,
            (
                ANSWER.to_string(),
                String::new(),
                "(규칙) 내 정보에서 찾아서 답함".to_string(),
                true,
            ),
        ));
    }
    if !loose_rules() && reason.is_none() && action == ENCYCLOPEDIA && _record_question(done, hints)
    {
        reason = Some("내 정보 질문이라 백과사전은 찾지 않음");
    }
    if let Some(reason) = reason {
        let mut nxt = rule_next(done, hints);
        if !loose_rules() && nxt == ENCYCLOPEDIA && _record_question(done, hints) {
            nxt = ANSWER.to_string();
        }
        let _ = nxt;
        return Ok((
            events,
            (
                nxt.clone(),
                _rule_query(done, default_query),
                format!("(규칙) {reason}"),
                true,
            ),
        ));
    }
    Ok((
        events,
        (
            action.clone(),
            query,
            _clean_thought(&thought, &action),
            false,
        ),
    ))
}

pub const ENCYCLOPEDIA: &str = "search_encyclopedia";

pub(crate) fn _record_question(done: &[_Step], hints: &[String]) -> bool {
    done.iter()
        .any(|s| _RECORD_TOOLS.contains(&s.action.as_str()))
        || hints.iter().any(|t| _RECORD_TOOLS.contains(&t.as_str()))
}

/// 검색어와 상관없이 질문 전체로 동작하는 도구 — 한 질문에 한 번만 부른다.
pub static _ONCE_TOOLS: &[&str] = &[
    "check_interactions",
    RECORDS_BY_DATE,
    "find_drugs_by_symptom",
];
pub const SYMPTOM_ACTION: &str = "find_drugs_by_symptom";
/// 약 이름으로 찾는 도구.
static _NAME_TOOLS: &[&str] = &[
    "search_our_drugs",
    "lookup_drug_label",
    "search_encyclopedia",
];
/// 약 정보 순서(SEARCH_CHAIN) 바깥의 특별 도구 — 힌트에만 있을 때 폴백 끝에서 태운다.
static _SPECIAL_TOOLS: &[&str] = &["check_interactions", RECORDS_BY_DATE, SYMPTOM_ACTION];

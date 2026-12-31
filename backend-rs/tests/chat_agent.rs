//! F07 AI 채팅 에이전트 테스트 (DB 없이 mock으로).
//!
//! Python `backend/tests/test_chat.py`, `test_chat_correct.py`, `test_chat_loose.py`,
//! `test_chat_guard.py`, `test_chat_cancelled.py`, `test_chat_ingredients.py`,
//! `test_chat_narcotic.py`의 Rust 이식이다. 기대값은 Python 실측이 기준이다.
//! `test_chat_history.py`(대화 기록 저장소)는 범위 밖이라 이식하지 않는다.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use ufill::{
    errors::AppError,
    prompts::base::ChatPrompts,
    providers::drug_label::{DrugLabel, LabelList, LabelSection, MockDrugLabel},
    providers::llm::ChatTurn,
    providers::web_search::{
        MockWebSearch, NameSuggestion as WebNameSuggestion, WebResult, WebSearchProvider,
    },
    repositories::medications::{InMemoryMedicationsRepository, MedicationsRepository},
    rules::interaction_rules::InteractionRule,
    schemas::chat::{ChatEvent, ChatMessage, ChatResponse},
    schemas::drugs::{DrugDetail, DrugSummary},
    schemas::search::SearchHit,
    services::chat::{
        self, _clean_thought, _partial_thought, _visible_thought, _without_consult,
        _without_part_notes, ChatEmbedder, ChatLlm, candidates_fact, correction_candidates,
        correction_due, correction_fact, correction_note, extract_drug_names, is_overview,
        keyword_hints, loose_correction_fact, rewrite_target, tidy_reply,
    },
    services::chat_tools::{
        self, ANSWER, ToolContext, ToolResult,
        base::{DrugSource, LabelStore, Retriever, WebSearch},
        loose_rules, set_loose_rules,
    },
    services::mock_clients::MockDrugCatalog,
    services::mock_data,
};

static TEST_LOCK: Mutex<()> = Mutex::new(());

/// 한 테스트 안에서 규칙 모드(예전 규칙)로 돌린다. 끝내면 정식 모드로 되돌린다.
/// 잠금을 쥐고 있어 모드 바꾸는 테스트끼리 겹치지 않는다.
fn use_strict_rules() -> impl Drop {
    // 먼저 죽은 테스트가 잠금을 독살해도 다음 테스트는 간다.
    let guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    set_loose_rules(false);
    ModeGuard { _guard: guard }
}

struct ModeGuard {
    _guard: MutexGuard<'static, ()>,
}

impl Drop for ModeGuard {
    fn drop(&mut self) {
        set_loose_rules(true);
    }
}

/// 정식 모드(푼 규칙)로 돌린다. 끝내면 그대로 둔다(기본값).
#[allow(dead_code)]
fn use_loose_rules() -> impl Drop {
    let guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    set_loose_rules(true);
    ModeGuard { _guard: guard }
}

#[allow(dead_code)]
fn is_loose() -> bool {
    loose_rules()
}

/// 계획 한 번에 낼 행동.
#[derive(Debug, Clone)]
enum PlanSpec {
    /// 행동만 (검색어는 질문 그대로).
    Action(String),
    /// 행동 + 검색어.
    Query(String, String),
    /// 생각·행동·검색어 직접 지정.
    Full {
        thought: String,
        action: String,
        query: String,
    },
    /// 깨진 계획 (규칙 폴백용).
    Broken,
}

/// 대본대로 답하는 가짜 LLM. Python `_PlanningLLM` 계열과 같은 자리다.
struct ScriptMock {
    plans: Mutex<VecDeque<PlanSpec>>,
    plan_systems: Mutex<Vec<String>>,
    chat_queue: Mutex<VecDeque<String>>,
    chat_default: String,
    chat_systems: Mutex<Vec<String>>,
    think_flags: Mutex<Vec<bool>>,
    extract_calls: Mutex<usize>,
    json_parts_calls: Mutex<usize>,
    stream_queue: Mutex<VecDeque<Vec<(String, String)>>>,
    json_stream_queue: Mutex<VecDeque<Vec<String>>>,
    json_parts_queue: Mutex<VecDeque<Vec<(String, String)>>>,
    extract_queue: Mutex<VecDeque<Vec<String>>>,
    summary_fields: Mutex<Option<Value>>,
    overview_fields: Mutex<Option<Value>>,
    chunk_size: Mutex<Option<usize>>,
    answer_calls: Mutex<Vec<String>>,
    per_drug: bool,
}

impl ScriptMock {
    fn planning(actions: Vec<PlanSpec>) -> Self {
        Self {
            plans: Mutex::new(actions.into()),
            plan_systems: Mutex::new(vec![]),
            chat_queue: Mutex::new(VecDeque::new()),
            chat_default: "[mock 답변] 확인해 드릴게요.".to_string(),
            chat_systems: Mutex::new(vec![]),
            think_flags: Mutex::new(vec![]),
            stream_queue: Mutex::new(VecDeque::new()),
            json_stream_queue: Mutex::new(VecDeque::new()),
            json_parts_queue: Mutex::new(VecDeque::new()),
            extract_queue: Mutex::new(VecDeque::new()),
            summary_fields: Mutex::new(None),
            overview_fields: Mutex::new(None),
            chunk_size: Mutex::new(None),
            extract_calls: Mutex::new(0),
            json_parts_calls: Mutex::new(0),
            answer_calls: Mutex::new(vec![]),
            per_drug: false,
        }
    }

    /// 계획 없이 규칙 폴백으로만 가는 가짜 (Python 기본 MockLLM 자리).
    fn broken() -> Self {
        let mut mock = Self::planning(vec![]);
        mock.chat_default = "[mock 답변] 확인해 드릴게요.".to_string();
        mock
    }

    /// `_PlanningLLM` 자리: 계획은 대본대로, 답은 짧게.
    fn scripted(actions: Vec<PlanSpec>) -> Self {
        let mut mock = Self::planning(actions);
        mock.chat_default = "확인해 드릴게요.".to_string();
        mock
    }

    fn plan_json(&self, spec: &PlanSpec) -> String {
        let (thought, action, query) = match spec {
            PlanSpec::Action(a) => (format!("{a}을(를) 해 본다"), a.clone(), String::new()),
            PlanSpec::Query(a, q) => (format!("{a}을(를) 해 본다"), a.clone(), q.clone()),
            PlanSpec::Full {
                thought,
                action,
                query,
            } => (thought.clone(), action.clone(), query.clone()),
            PlanSpec::Broken => return "깨진 계획".to_string(),
        };
        json!({"thought": thought, "action": action, "query": query}).to_string()
    }

    fn next_plan(&self) -> PlanSpec {
        self.plans
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(PlanSpec::Action(ANSWER.to_string()))
    }

    fn overview_calls(&self) -> usize {
        *self.json_parts_calls.lock().unwrap()
    }

    fn chat_text(&self, turns: &[ChatTurn]) -> String {
        if let Some(text) = self.chat_queue.lock().unwrap().pop_front() {
            return text;
        }
        if turns.len() > 1 {
            format!("{} (지난 대화 참고)", self.chat_default)
        } else {
            self.chat_default.clone()
        }
    }
}

impl ChatLlm for ScriptMock {
    async fn chat_json_stream(
        &self,
        system: &str,
        _turns: &[ChatTurn],
        _schema: &Value,
    ) -> Result<Vec<String>, AppError> {
        self.plan_systems.lock().unwrap().push(system.to_string());
        if let Some(pieces) = self.json_stream_queue.lock().unwrap().pop_front() {
            return Ok(pieces);
        }
        let raw = self.plan_json(&self.next_plan());
        match *self.chunk_size.lock().unwrap() {
            Some(n) => Ok(raw
                .chars()
                .collect::<Vec<_>>()
                .chunks(n)
                .map(|c| c.iter().collect())
                .collect()),
            None => Ok(vec![raw]),
        }
    }

    async fn chat_stream_parts(
        &self,
        system: &str,
        turns: &[ChatTurn],
        think: bool,
    ) -> Result<Vec<(String, String)>, AppError> {
        self.chat_systems.lock().unwrap().push(system.to_string());
        self.think_flags.lock().unwrap().push(think);
        if let Some(pieces) = self.stream_queue.lock().unwrap().pop_front() {
            return Ok(pieces);
        }
        if self.per_drug {
            let content = turns.last().map(|t| t.content.as_str()).unwrap_or("");
            let name = content.split('\'').nth(1).unwrap_or("").to_string();
            self.answer_calls.lock().unwrap().push(name.clone());
            return Ok(vec![
                (
                    "answer".to_string(),
                    format!("{name}은 {name} (예시)의 효능 설명 자리예요. "),
                ),
                (
                    "answer".to_string(),
                    "의사나 약사와 상담하세요.".to_string(),
                ),
            ]);
        }
        Ok(vec![("answer".to_string(), self.chat_text(turns))])
    }

    async fn chat(&self, system: &str, turns: &[ChatTurn]) -> Result<String, AppError> {
        self.chat_systems.lock().unwrap().push(system.to_string());
        Ok(self.chat_text(turns))
    }

    async fn chat_json(
        &self,
        system: &str,
        _turns: &[ChatTurn],
        schema: &Value,
    ) -> Result<Option<Value>, AppError> {
        let props = schema.get("properties").and_then(|v| v.as_object());
        let has = |key: &str| props.is_some_and(|p| p.contains_key(key));
        if has("action") {
            self.plan_systems.lock().unwrap().push(system.to_string());
            let spec = self.next_plan();
            return match spec {
                PlanSpec::Broken => Ok(None),
                _ => {
                    let raw = self.plan_json(&spec);
                    Ok(serde_json::from_str(&raw).ok())
                }
            };
        }
        if has("drugs") {
            *self.extract_calls.lock().unwrap() += 1;
            let names = self
                .extract_queue
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_default();
            return Ok(Some(json!({"drugs": names})));
        }
        if has("side_effects") {
            return Ok(self.summary_fields.lock().unwrap().clone());
        }
        Ok(self.overview_fields.lock().unwrap().clone())
    }

    async fn chat_json_stream_parts(
        &self,
        _system: &str,
        _turns: &[ChatTurn],
        _schema: &Value,
        _max_tokens: u32,
    ) -> Result<Vec<(String, String)>, AppError> {
        *self.json_parts_calls.lock().unwrap() += 1;
        if let Some(pieces) = self.json_parts_queue.lock().unwrap().pop_front() {
            return Ok(pieces);
        }
        if let Some(fields) = self.overview_fields.lock().unwrap().clone() {
            return Ok(vec![("answer".to_string(), fields.to_string())]);
        }
        Ok(vec![("answer".to_string(), "{}".to_string())])
    }
}

impl ChatEmbedder for ScriptMock {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f64>>, AppError> {
        Ok(texts.iter().map(|t| vec![t.len() as f64, 0.0]).collect())
    }
}

fn test_prompts() -> ChatPrompts {
    ChatPrompts {
        model: "test".to_string(),
        plan: "당신은 계획자입니다.\n도구:\n{tools}\n힌트: {hint}\n한 일:\n{done}".to_string(),
        hint: "[Hint] {hints}".to_string(),
        plan_observation_limit: 400,
        answer_head: "자료로 답하세요. {length}\n[도구 결과]\n{context}".to_string(),
        web_rule: "[웹 주의]".to_string(),
        answer_tail: "\n해요체로 답하세요.".to_string(),
        symptom_rule: "[증상]".to_string(),
        record_rule: "[기록]".to_string(),
        missing_food_rule: "[음식:{foods}]".to_string(),
        missing_food_alcohol: "[술주의]".to_string(),
        length_short: "in 3-5 sentences".to_string(),
        length_overview: "long overview".to_string(),
        length_overview_one: "one-drug overview".to_string(),
        multi_one: "(이 중 '{name}'에 대해서만 답해 줘)".to_string(),
        overview: "칸을 채우세요:\n{context}".to_string(),
        small_talk: "잡담으로 답하세요.".to_string(),
        capability: "기능을 소개하세요.".to_string(),
        general_health: "일반 건강 정보로 답하세요.".to_string(),
        summary: "요약을 고르세요.".to_string(),
        extract: "약 이름을 뽑으세요.".to_string(),
        label: "시험".to_string(),
        no_source: "AI 지식: ".to_string(),
        narcotic_rule: "[마약류 주의]".to_string(),
        length_markdown: "write a markdown list".to_string(),
        length_whole_drug: "whole drug".to_string(),
        section_rule: "[section]".to_string(),
        symptom_tail: "[tail]".to_string(),
        symptom_intro: "[intro]".to_string(),
        symptom_drug: "[drug]".to_string(),
        symptom_caution_note: "[caution]".to_string(),
        symptom_type_note: "[typenote]".to_string(),
    }
}

/// 이름 일치 검색 가짜. `MockRetriever`의 name 매칭과 같은 기준이다.
/// `script` 키가 검색어에 들어 있으면 그대로 돌려주고, `empty_all`이면 항상 비운다 (오타 교정 테스트용).
struct RetrieverHandle {
    drugs: Vec<DrugDetail>,
    script: HashMap<String, Vec<SearchHit>>,
    empty_all: bool,
}

impl RetrieverHandle {
    fn new(drugs: Vec<DrugDetail>) -> Self {
        RetrieverHandle {
            drugs,
            script: HashMap::new(),
            empty_all: false,
        }
    }
}

impl Retriever for RetrieverHandle {
    fn search_by_name(&self, query: &str, kind: Option<&str>, top_k: usize) -> Vec<SearchHit> {
        if self.empty_all {
            return Vec::new();
        }
        if let Some(hits) = self.script.get(query) {
            return hits.iter().take(top_k).cloned().collect();
        }
        if let Some((_, hits)) = self.script.iter().find(|(k, _)| query.contains(k.as_str())) {
            return hits.iter().take(top_k).cloned().collect();
        }
        let q = query.trim();
        let mut hits = Vec::new();
        for d in &self.drugs {
            if kind.is_some_and(|k| d.kind != k) {
                continue;
            }
            let mut keywords: Vec<&str> = d.ingredients.iter().map(String::as_str).collect();
            if let Some(first) = d.product_name.split(' ').next() {
                keywords.push(first);
            }
            // trigram 대신 앞 4글자 겹침도 찾음으로 본다 (종합감기정 → 종합감기시럽).
            let fuzzy = |a: &str, b: &str| {
                let head: String = a.chars().take(4).collect();
                !head.is_empty() && b.starts_with(&head)
            };
            let name_match = d.product_name.contains(q)
                || keywords.iter().any(|i| q.contains(i) || i.contains(q))
                || keywords.iter().any(|i| fuzzy(q, i) || fuzzy(i, q));
            if !name_match {
                continue;
            }
            for s in &d.sections {
                hits.push(SearchHit {
                    drug_id: d.id,
                    kind: d.kind.clone(),
                    product_name: d.product_name.clone(),
                    section_type: s.section_type.clone(),
                    snippet: s.body.clone(),
                    score: 0.9,
                    source: s.source.clone(),
                    match_: "name".to_string(),
                    permit_status: d.permit_status.clone(),
                });
            }
        }
        hits.truncate(top_k);
        hits
    }
}

/// 웹 검색 가짜. 기본 예시·비우기·예시 한 줄을 돌려준다.
#[derive(Clone)]
enum WebHandle {
    Mock,
    Empty,
    Snippet {
        title: String,
        url: String,
        snippet: String,
    },
}

impl WebSearch for WebHandle {
    fn search(&self, query: &str, max_results: usize) -> Vec<WebResult> {
        match self {
            WebHandle::Mock => MockWebSearch.search(query, max_results),
            WebHandle::Empty => Vec::new(),
            WebHandle::Snippet {
                title,
                url,
                snippet,
            } => vec![WebResult {
                title: title.clone(),
                url: url.clone(),
                snippet: snippet.clone(),
            }]
            .into_iter()
            .take(max_results)
            .collect(),
        }
    }

    fn suggest(&self, query: &str, limit: usize) -> Vec<WebNameSuggestion> {
        // 예시: '판콜애이'(오타) → '판콜에이내복액' (mock과 같은 규칙).
        if query.contains("판콜애이") {
            vec![WebNameSuggestion {
                original: "판콜애이".to_string(),
                name: "판콜에이내복액".to_string(),
            }]
            .into_iter()
            .take(limit)
            .collect()
        } else {
            Vec::new()
        }
    }
}

/// 식약처 설명서 가짜. mock 예시 규칙을 그대로 쓴다.
/// `fixed`가 있으면 그대로 돌려준다 (조회 실패 테스트용).
struct LabelHandle {
    fixed: Mutex<Option<LabelList>>,
}

impl LabelHandle {
    fn new() -> Self {
        LabelHandle {
            fixed: Mutex::new(None),
        }
    }
}

impl LabelStore for LabelHandle {
    fn lookup(&self, query: &str, max_results: usize, need: &[String]) -> LabelList {
        if let Some(fixed) = self.fixed.lock().unwrap().clone() {
            return fixed;
        }
        LabelList {
            labels: MockDrugLabel::lookup(query, max_results, need),
            failed: false,
        }
    }

    fn find_by_efficacy(&self, term: &str, max_results: usize) -> Vec<DrugLabel> {
        MockDrugLabel::find_by_efficacy(term, max_results)
    }
}

/// 우리 약 데이터 가짜. mock 예시 약 8개 + 예시 DUR 규칙을 그대로 쓴다.
struct DrugHandle {
    inner: MockDrugCatalog,
}

impl DrugSource for DrugHandle {
    fn get_drug(&self, drug_id: i64) -> Option<DrugDetail> {
        self.inner.get_drug(drug_id)
    }

    fn search_drugs(&self, kind: &str, query: &str) -> Vec<DrugSummary> {
        self.inner
            .search_drugs(kind, query)
            .into_iter()
            .map(|d| DrugSummary {
                id: d.id,
                kind: d.kind,
                product_name: d.product_name,
                company_name: d.company_name,
                item_code: d.item_code,
                image_url: d.image_url,
                etc_otc: d.etc_otc,
                permit_status: d.permit_status,
                narcotic_kind: d.narcotic_kind,
                ingredients: d.ingredients,
                efficacy_group: d.efficacy_group,
            })
            .collect()
    }

    fn get_dur_rules(&self) -> Vec<InteractionRule> {
        self.inner.get_dur_rules()
    }

    fn names_containing(&self, kind: &str, part: &str, limit: usize) -> Vec<String> {
        self.inner.names_containing(kind, part, limit as i64)
    }
}

/// 내 약 가짜. 예전 demo와 같음: 해열진통정·항응고정.
struct MedsHandle;

impl MedsHandle {
    fn sample() -> Arc<dyn MedicationsRepository + Send + Sync> {
        use chrono::Utc;
        use ufill::schemas::medications::Medication;
        let med = |id: i64, drug_id: i64, slots: &[&str], memo: Option<&str>| Medication {
            id,
            user_id: "1".to_string(),
            drug_id: Some(drug_id),
            origin: String::new(),
            drug_name: mock_data::mock_drugs()
                .iter()
                .find(|d| d.id == drug_id)
                .map(|d| d.product_name.clone())
                .unwrap_or_default(),
            time_slots: slots.iter().map(|s| s.to_string()).collect(),
            memo: memo.map(|s| s.to_string()),
            dispense_date: String::new(),
            prescriber: String::new(),
            dispenser: String::new(),
            product_name: String::new(),
            efficacy_class: String::new(),
            ingredient_text: String::new(),
            item_code: String::new(),
            unit: String::new(),
            dose_once: String::new(),
            doses_daily: String::new(),
            days_total: String::new(),
            row_hash: None,
            created_at: Utc::now(),
        };
        Arc::new(InMemoryMedicationsRepository::with_seed(vec![
            med(1, 1, &["아침", "저녁"], Some("식후 복용")),
            med(2, 3, &["아침"], None),
        ]))
    }
}

fn test_ctx() -> ToolContext {
    ToolContext {
        retriever: Arc::new(RetrieverHandle::new(mock_data::mock_drugs())),
        web: Arc::new(WebHandle::Mock),
        label: Arc::new(LabelHandle::new()),
        client: Some(Arc::new(DrugHandle {
            inner: MockDrugCatalog::new(),
        })),
        my_meds: Arc::new(InMemoryMedicationsRepository::new()),
        user_id: "1".to_string(),
        search_text: String::new(),
        query_vector: Vec::new(),
        question: String::new(),
        last_question: String::new(),
        top_k: 3,
        web_max_results: 3,
        drugs: Some(Arc::new(DrugHandle {
            inner: MockDrugCatalog::new(),
        })),
        found_labels: Arc::new(Mutex::new(Vec::new())),
        unsure: Arc::new(Mutex::new(Vec::new())),
        combo_taboos: None,
        care_visits: None,
        date_memos: None,
        db_lock: Arc::new(Mutex::new(())),
        llm: None,
        embedder: None,
        reranker: None,
        save_ingredients: None,
        question_plan: Arc::new(Mutex::new(None)),
        my_drugs: Arc::new(Mutex::new(Vec::new())),
    }
}

fn user_messages(texts: &[&str]) -> Vec<ChatMessage> {
    texts
        .iter()
        .map(|t| ChatMessage {
            role: "user".to_string(),
            content: t.to_string(),
        })
        .collect()
}

fn last_response(events: &[ChatEvent]) -> ChatResponse {
    events
        .iter()
        .rev()
        .find_map(|e| e.response.clone())
        .expect("chat_events는 항상 done으로 끝난다")
}

fn event_types(events: &[ChatEvent]) -> Vec<&str> {
    events.iter().map(|e| e.event_type.as_str()).collect()
}

fn deltas(events: &[ChatEvent]) -> Vec<String> {
    events
        .iter()
        .filter(|e| e.event_type == "delta")
        .filter_map(|e| e.text.clone())
        .collect()
}

fn factory_for(ctx: ToolContext) -> impl Fn(String, Vec<f64>) -> ToolContext {
    move |search_text: String, query_vector: Vec<f64>| {
        let mut out = ctx.clone();
        out.search_text = search_text;
        out.query_vector = query_vector;
        out
    }
}

async fn run_chat(
    llm: &ScriptMock,
    messages: &[ChatMessage],
    drug_names: &[String],
    ctx: ToolContext,
) -> (Vec<ChatEvent>, ChatResponse) {
    let prompts = test_prompts();
    let events = chat::chat_events(llm, llm, &prompts, factory_for(ctx), messages, drug_names)
        .await
        .expect("채팅이 끝나야 한다");
    let response = last_response(&events);
    (events, response)
}

// ---------- 운영본 D diff: 응급 사전 필터 (판단 없이 바로 안내) ----------

#[tokio::test]
async fn chat_emergency_pre_filter_skips_judgement() {
    let _mode = use_strict_rules();
    // LLM이 깨져도 사전 필터가 먼저 걸리므로 답이 나온다.
    let llm = ScriptMock::broken();
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["약을 한 통 다 먹었어요"]),
        &[],
        test_ctx(),
    )
    .await;
    assert!(body.emergency);
    assert!(body.reply.contains("119"), "{}", body.reply);
    assert!(body.tools_used.is_empty());
}

// ---------- test_chat.py: 기본 답변·규칙 폴백 ----------

#[tokio::test]
async fn chat_answers_with_sources() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::broken();
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["와파린 먹을 때 조심할 거 있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert!(!body.emergency);
    assert!(body.reply.starts_with("[mock 답변]"), "{}", body.reply);
    assert_eq!(body.sources[0].product_name, "항응고정 (예시)");
}

#[tokio::test]
async fn chat_keeps_history() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::broken();
    let messages = vec![
        ChatMessage {
            role: "user".to_string(),
            content: "와파린이 뭐야?".to_string(),
        },
        ChatMessage {
            role: "assistant".to_string(),
            content: "항응고제입니다.".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: "와파린이랑 같이 먹으면 안 되는 거 있어?".to_string(),
        },
    ];
    let (_, body) = run_chat(&llm, &messages, &[], test_ctx()).await;
    assert!(body.reply.contains("지난 대화 참고"), "{}", body.reply);
}

#[tokio::test]
async fn chat_without_any_sources_skips_ai() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::broken();
    let mut ctx = test_ctx();
    ctx.web = Arc::new(WebHandle::Empty);
    let (_, body) = run_chat(&llm, &user_messages(&["가나다라마약 뭐야?"]), &[], ctx).await;
    assert!(
        body.sources.is_empty() && body.web_sources.is_empty() && !body.reply.starts_with("[mock")
    );
    assert_eq!(
        body.tools_used,
        vec!["우리 약 정보 검색", "식약처 약 설명서", "백과사전 검색"]
    );
}

#[tokio::test]
async fn chat_falls_back_to_web() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::broken();
    let (_, body) = run_chat(&llm, &user_messages(&["타이레놀이 뭐야?"]), &[], test_ctx()).await;
    assert!(body.sources.is_empty() && body.web_sources[0].url.starts_with("https://"));
    assert_eq!(
        body.tools_used,
        vec!["우리 약 정보 검색", "식약처 약 설명서", "백과사전 검색"]
    );
    assert!(body.reply.starts_with("[mock 답변]"), "{}", body.reply);
    assert!(!body.reply.contains("확인되지 않은"));
}

#[tokio::test]
async fn chat_web_answer_blocks_ungrounded_numbers() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("search_encyclopedia".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("성인은 한 번에 1알 드세요.".to_string());
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["타이레놀 몇 알 먹어?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert!(body.reply.contains("보여 드리지 않아요"), "{}", body.reply);
    assert!(!body.web_sources.is_empty());
}

#[tokio::test]
async fn chat_blocks_ungrounded_numbers() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("search_our_drugs".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("하루 3번, 한 번에 2알 드세요.".to_string());
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["해열진통정 하루에 몇 알 먹어?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert!(body.reply.contains("보여 드리지 않아요"), "{}", body.reply);
    assert!(!body.sources.is_empty());
}

#[tokio::test]
async fn chat_emergency_shortcut_restored() {
    // 2026-12-16에 뺐던 응급 감지를 운영본이 되살려서 따라간다 (원장에 기록).
    // 운영본 실측: 같은 질문에 emergency true, 119 안내.
    let _mode = use_strict_rules();
    let llm = ScriptMock::broken();
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["약을 한꺼번에 많이 먹었어요"]),
        &[],
        test_ctx(),
    )
    .await;
    assert!(body.emergency);
    assert!(body.reply.contains("119"), "{}", body.reply);
}

#[tokio::test]
async fn chat_request_validation() {
    // 마지막 말이 사용자 질문이 아니면 422 (Python test_chat_last_message_must_be_user).
    let bad = ChatMessage {
        role: "assistant".to_string(),
        content: "안녕하세요".to_string(),
    };
    assert!(bad.validate().is_ok());
    let req = ufill::schemas::chat::ChatRequest {
        messages: vec![bad],
        drug_names: vec![],
        model: None,
    };
    assert!(req.validate().is_err());
    let too_many = ufill::schemas::chat::ChatRequest {
        messages: user_messages(&["타이레놀 뭐야?"]),
        drug_names: (0..21).map(|i| format!("약{i}")).collect(),
        model: None,
    };
    assert!(too_many.validate().is_err());
}

#[tokio::test]
async fn chat_follow_up_uses_previous_question() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::broken();
    let messages = vec![
        ChatMessage {
            role: "user".to_string(),
            content: "와파린 먹을 때 조심할 거 있어?".to_string(),
        },
        ChatMessage {
            role: "assistant".to_string(),
            content: "출혈에 주의하세요.".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: "그럼 술은 마셔도 돼?".to_string(),
        },
    ];
    let (_, body) = run_chat(&llm, &messages, &[], test_ctx()).await;
    assert_eq!(body.tools_used[0], "식약처 약 설명서");
    assert!(
        body.steps.iter().all(|s| s.query.contains("와파린")),
        "{:?}",
        body.steps
    );
    assert!(body.reply.contains("지난 대화 참고"), "{}", body.reply);
}

#[tokio::test]
async fn agent_checks_interactions_with_rules() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("check_interactions".to_string())]);
    let mut ctx = test_ctx();
    ctx.my_meds = MedsHandle::sample();
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["소염진통정이랑 내 약 같이 먹어도 돼?"]),
        &[],
        ctx,
    )
    .await;
    assert_eq!(body.tools_used, vec!["같이 먹어도 되는지 확인"]);
    let systems = llm.chat_systems.lock().unwrap();
    assert!(
        systems.last().unwrap().contains("병용금기"),
        "{}",
        systems.last().unwrap()
    );
    assert!(
        systems.last().unwrap().contains("와파린"),
        "{}",
        systems.last().unwrap()
    );
}

#[tokio::test]
async fn agent_reads_my_meds() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("get_my_records".to_string())]);
    let mut ctx = test_ctx();
    ctx.my_meds = MedsHandle::sample();
    let (_, body) = run_chat(&llm, &user_messages(&["내가 뭐 먹고 있지?"]), &[], ctx).await;
    assert_eq!(body.tools_used, vec!["내 약·내 기록"]);
    let systems = llm.chat_systems.lock().unwrap();
    assert!(
        !systems.last().unwrap().contains("항응고정"),
        "{}",
        systems.last().unwrap()
    );
    assert!(body.reply.contains("항응고정"), "{}", body.reply);
}

#[tokio::test]
async fn agent_skips_encyclopedia_for_my_records() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![
        PlanSpec::Action("get_my_records".to_string()),
        PlanSpec::Query("search_encyclopedia".to_string(), "항응고정".to_string()),
    ]);
    let mut ctx = test_ctx();
    ctx.my_meds = MedsHandle::sample();
    let (_, body) = run_chat(&llm, &user_messages(&["지금 먹는 약은 뭐야?"]), &[], ctx).await;
    assert_eq!(body.tools_used, vec!["내 약·내 기록"]);
    assert!(body.web_sources.is_empty());
}

#[tokio::test]
async fn agent_record_question_skips_filler_name_search() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "최근에".to_string(),
    )]);
    let mut ctx = test_ctx();
    ctx.my_meds = MedsHandle::sample();
    let (_, body) = run_chat(&llm, &user_messages(&["지금 먹는 약은 뭐야?"]), &[], ctx).await;
    assert_eq!(body.tools_used, vec!["내 약·내 기록"]);
}

#[tokio::test]
async fn record_follow_up_keeps_record_hints() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "무슨약".to_string(),
    )]);
    let mut ctx = test_ctx();
    ctx.my_meds = MedsHandle::sample();
    let messages = vec![
        ChatMessage {
            role: "user".to_string(),
            content: "지금 먹는 약은 뭐야?".to_string(),
        },
        ChatMessage {
            role: "assistant".to_string(),
            content: "지금 먹는 약은 해열진통정이에요.".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: "무슨약이있어?".to_string(),
        },
    ];
    let (_, body) = run_chat(&llm, &messages, &[], ctx).await;
    assert_eq!(body.tools_used, vec!["내 약·내 기록"]);
    assert!(body.web_sources.is_empty());
}

#[tokio::test]
async fn agent_symptom_tool_needs_symptom_words() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "find_drugs_by_symptom".to_string(),
        "졸음".to_string(),
    )]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["졸피뎀은 어떤 약이야?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert!(
        !body.tools_used.iter().any(|t| t == "증상으로 약 찾기"),
        "{:?}",
        body.tools_used
    );
}

#[tokio::test]
async fn agent_answers_after_records_without_name_search() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![
        PlanSpec::Action("get_my_records".to_string()),
        PlanSpec::Query("search_our_drugs".to_string(), "항응고정".to_string()),
    ]);
    let mut ctx = test_ctx();
    ctx.my_meds = MedsHandle::sample();
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["4월 8일에 받은약은 뭐가있어?"]),
        &[],
        ctx,
    )
    .await;
    assert_eq!(body.tools_used, vec!["내 약·내 기록"]);
}

#[tokio::test]
async fn my_meds_empty_when_none_registered() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("get_my_records".to_string())]);
    let (_, _) = run_chat(
        &llm,
        &user_messages(&["내가 뭐 먹고 있지?"]),
        &[],
        test_ctx(),
    )
    .await;
    let systems = llm.chat_systems.lock().unwrap();
    assert!(
        systems.last().unwrap().contains("등록된 약이 없습니다"),
        "{}",
        systems.last().unwrap()
    );
    assert!(!systems.last().unwrap().contains("항응고정"));
}

#[tokio::test]
async fn agent_small_talk_uses_no_tool() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("none".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let (_, body) = run_chat(&llm, &user_messages(&["안녕!"]), &[], test_ctx()).await;
    assert!(body.tools_used.is_empty());
    assert_eq!(body.reply, "확인해 드릴게요.");
}

#[tokio::test]
async fn small_talk_keeps_numbers() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("none".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("그 애니는 2기가 2020년에 나왔어요.".to_string());
    let (_, body) = run_chat(&llm, &user_messages(&["애니 추천해줘"]), &[], test_ctx()).await;
    assert!(body.reply.contains("2020년"), "{}", body.reply);
    assert!(body.tools_used.is_empty());
}

#[tokio::test]
async fn agent_chitchat_without_drug_skips_tools() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("none".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let (_, body) = run_chat(&llm, &user_messages(&["오늘 너 뭐했어?"]), &[], test_ctx()).await;
    assert!(body.tools_used.is_empty() && body.steps.is_empty());
    assert!(llm.plan_systems.lock().unwrap().is_empty());
    assert_eq!(body.reply, "확인해 드릴게요.");
}

#[tokio::test]
async fn agent_typo_drug_still_searches() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "타이네놀".to_string(),
    )]);
    let (_, body) = run_chat(&llm, &user_messages(&["타이네놀 뭐야?"]), &[], test_ctx()).await;
    assert_eq!(body.tools_used[0], "우리 약 정보 검색");
}

#[tokio::test]
async fn agent_game_chitchat_skips_tools() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "끝말잇기".to_string(),
    )]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let (_, body) = run_chat(&llm, &user_messages(&["끝말잇기 ㄱ?"]), &[], test_ctx()).await;
    assert!(body.tools_used.is_empty() && body.steps.is_empty());
    assert!(llm.plan_systems.lock().unwrap().is_empty());
    assert_eq!(body.reply, "확인해 드릴게요.");
}

#[tokio::test]
async fn agent_followup_chitchat_ignores_history_drug() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("none".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let messages = vec![
        ChatMessage {
            role: "user".to_string(),
            content: "엑손SR정 뭐야?".to_string(),
        },
        ChatMessage {
            role: "assistant".to_string(),
            content: "엑손SR정은 근육 연축을 완화해요.".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: "흠, 심심한데".to_string(),
        },
    ];
    let (_, body) = run_chat(&llm, &messages, &[], test_ctx()).await;
    assert!(body.tools_used.is_empty() && body.steps.is_empty());
    assert!(llm.plan_systems.lock().unwrap().is_empty());
    assert_eq!(body.reply, "확인해 드릴게요.");
}

#[tokio::test]
async fn agent_gets_keyword_hint_but_decides_itself() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("search_encyclopedia".to_string())]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["항응고정이랑 같이 먹으면 안 되는 음식 있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    let plans = llm.plan_systems.lock().unwrap();
    assert!(plans[0].contains("[Hint]"), "{}", plans[0]);
    assert!(plans[0].contains("lookup_drug_label"), "{}", plans[0]);
    assert!(!plans[0].contains("get_food_cautions"), "{}", plans[0]);
    assert_eq!(body.tools_used, vec!["백과사전 검색"]);
}

#[tokio::test]
async fn agent_follows_hint_when_ai_format_is_wrong() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("없는_도구".to_string())]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["항응고정 먹고 술 마셔도 돼?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.tools_used[0], "식약처 약 설명서");
    assert!(body.steps[0].by_rule);
    assert!(body.steps[0].thought.starts_with("(규칙)"));
}

#[tokio::test]
async fn agent_invalid_plan_without_hint_searches_our_drugs() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("없는_도구".to_string())]);
    let (_, body) = run_chat(&llm, &user_messages(&["와파린 알려줘"]), &[], test_ctx()).await;
    assert_eq!(body.tools_used, vec!["우리 약 정보 검색"]);
    assert!(!body.sources.is_empty());
}

#[tokio::test]
async fn agent_runs_several_tools_and_sees_previous_results() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![
        PlanSpec::Query("search_our_drugs".to_string(), "와파린".to_string()),
        PlanSpec::Query("search_encyclopedia".to_string(), "와파린".to_string()),
    ]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["와파린 알려주고 부작용도 알려줘"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.tools_used, vec!["우리 약 정보 검색", "백과사전 검색"]);
    let plans = llm.plan_systems.lock().unwrap();
    assert!(plans[1].contains("항응고정 (예시)"), "{}", plans[1]);
    let queries: Vec<&str> = body.steps.iter().map(|s| s.query.as_str()).collect();
    assert_eq!(queries, vec!["와파린", "와파린"]);
    let systems = llm.chat_systems.lock().unwrap();
    assert!(systems.last().unwrap().contains("[우리 약 정보 검색]"));
    assert!(systems.last().unwrap().contains("[백과사전 검색]"));
}

#[tokio::test]
async fn agent_cannot_answer_without_any_result() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![
        PlanSpec::Action("search_our_drugs".to_string()),
        PlanSpec::Action("answer".to_string()),
    ]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["타이레놀 부작용 알려줘"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(
        body.tools_used,
        vec!["우리 약 정보 검색", "식약처 약 설명서", "백과사전 검색"]
    );
    assert!(body.steps[1].by_rule);
    assert!(!body.web_sources.is_empty());
}

#[tokio::test]
async fn agent_repeating_same_search_is_redirected() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![
        PlanSpec::Query("search_our_drugs".to_string(), "타이레놀".to_string()),
        PlanSpec::Query("search_our_drugs".to_string(), "타이레놀".to_string()),
    ]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["타이레놀 부작용 알려줘"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(
        &body.tools_used[..2],
        &["우리 약 정보 검색", "식약처 약 설명서"]
    );
}

#[tokio::test]
async fn agent_stops_after_max_steps() {
    let _mode = use_strict_rules();
    let plans: Vec<PlanSpec> = (0..10)
        .map(|i| PlanSpec::Query("search_our_drugs".to_string(), format!("해열진통정{i}")))
        .collect();
    let llm = ScriptMock::planning(plans);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["해열진통정 계속 찾아줘"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.tools_used.len(), chat::MAX_STEPS);
    assert_eq!(llm.chat_systems.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn agent_adds_safety_note_to_overconfident_reply() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("check_interactions".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("같이 드셔도 괜찮습니다.".to_string());
    let mut ctx = test_ctx();
    ctx.my_meds = MedsHandle::sample();
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["소염진통정이랑 내 약 같이 먹어도 돼?"]),
        &[],
        ctx,
    )
    .await;
    assert!(
        body.reply.contains("안전하다는 뜻은 아니에요"),
        "{}",
        body.reply
    );
    assert!(!body.reply.contains("괜찮습니다"));
}

#[tokio::test]
async fn no_food_tool_in_agent() {
    assert!(!chat_tools::TOOLS.contains_key("get_food_cautions"));
    assert_eq!(
        keyword_hints("타이레놀 먹고 술 마셔도 돼?"),
        vec!["lookup_drug_label".to_string()]
    );
}

#[tokio::test]
async fn chat_web_answer_allows_numbers_in_source() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("search_encyclopedia".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("판콜에이내복액 1병에는 아세트아미노펜 300.0mg이 들어 있어요.".to_string());
    let mut ctx = test_ctx();
    ctx.web = Arc::new(WebHandle::Snippet {
        title: "판콜에이내복액 - 네이버 지식백과".to_string(),
        url: "https://terms.naver.com/x".to_string(),
        snippet: "1병 (30mL) 중 아세트아미노펜 300.0mg".to_string(),
    });
    let (_, body) = run_chat(&llm, &user_messages(&["판콜에이가 뭐야?"]), &[], ctx).await;
    assert!(body.reply.contains("300.0mg"), "{}", body.reply);
    assert!(!body.web_sources.is_empty());
}

#[tokio::test]
async fn chat_web_answer_blocks_number_not_in_source() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("search_encyclopedia".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("아세트아미노펜 300.0mg이 들어 있으니 하루 3번 드세요.".to_string());
    let mut ctx = test_ctx();
    ctx.web = Arc::new(WebHandle::Snippet {
        title: "판콜에이내복액 - 네이버 지식백과".to_string(),
        url: "https://terms.naver.com/x".to_string(),
        snippet: "1병 (30mL) 중 아세트아미노펜 300.0mg".to_string(),
    });
    let (_, body) = run_chat(&llm, &user_messages(&["판콜에이가 뭐야?"]), &[], ctx).await;
    assert!(body.reply.contains("보여 드리지 않아요"), "{}", body.reply);
}

#[tokio::test]
async fn chat_no_side_effect_note_removed() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("search_our_drugs".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("등록된 정보에서는 확인된 부작용이 없습니다.".to_string());
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["와파린 부작용 있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert!(
        body.reply
            .contains("등록된 정보에서는 확인된 부작용이 없어요."),
        "{}",
        body.reply
    );
    assert!(!body.reply.contains("부작용이 없다는 뜻은 아니에요"));
}

#[tokio::test]
async fn chat_answers_from_drug_label_before_web() {
    // 우리 데이터에 없으면 백과사전보다 식약처 약 설명서를 먼저 쓴다 (mock: '감기약'에만 예시 결과)
    let _mode = use_strict_rules();
    let llm = ScriptMock::broken();
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["감기약 부작용 알려줘"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(
        body.tools_used,
        vec!["우리 약 정보 검색", "식약처 약 설명서"]
    );
    assert!(body.web_sources.is_empty() && body.sources.is_empty());
    assert_eq!(
        body.label_sources
            .iter()
            .map(|s| s.section_type.as_str())
            .collect::<Vec<_>>(),
        vec!["부작용"]
    );
    assert_eq!(body.label_sources[0].product_name, "종합감기정 (예시)");
}

#[tokio::test]
async fn agent_retries_with_question_when_ai_query_finds_nothing() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "항응고제 부작용".to_string(),
    )]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["항응고정 부작용 알려줘"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.tools_used[0], "우리 약 정보 검색");
    assert!(body.steps[0].found);
    assert_eq!(body.steps[0].query, "항응고정 부작용 알려줘");
}

#[tokio::test]
async fn agent_same_drug_with_extra_words_counts_as_repeat() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![
        PlanSpec::Query("search_our_drugs".to_string(), "와파린".to_string()),
        PlanSpec::Query(
            "search_our_drugs".to_string(),
            "와파린 주의사항".to_string(),
        ),
    ]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["와파린 먹을 때 조심할 거 있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.tools_used, vec!["우리 약 정보 검색"]);
}

#[tokio::test]
async fn agent_cannot_treat_drug_question_as_small_talk() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("none".to_string())]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["항응고정은 하루에 몇개씩먹어야해?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert!(body.steps[0].by_rule);
    assert_eq!(body.tools_used[0], "우리 약 정보 검색");
}

#[tokio::test]
async fn agent_answers_off_topic_question_as_small_talk() {
    let _mode = use_strict_rules();
    for question in [
        "이번 대통령 선거 누구 뽑아야 돼?",
        "애니 추천해줘",
        "오늘 저녁 뭐 먹지?",
    ] {
        let llm = ScriptMock::planning(vec![PlanSpec::Action("none".to_string())]);
        llm.chat_queue
            .lock()
            .unwrap()
            .push_back("확인해 드릴게요.".to_string());
        let (_, body) = run_chat(&llm, &user_messages(&[question]), &[], test_ctx()).await;
        assert!(body.tools_used.is_empty(), "{question}");
        assert_eq!(body.reply, "확인해 드릴게요.", "{question}");
        assert!(!llm.chat_systems.lock().unwrap().is_empty(), "{question}");
    }
}

#[tokio::test]
async fn agent_off_topic_needs_ai_and_rule_to_agree() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("search_our_drugs".to_string())]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["이번 대통령 선거 누구 뽑아야 돼?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.tools_used[0], "우리 약 정보 검색");
    let llm = ScriptMock::planning(vec![PlanSpec::Action("none".to_string())]);
    let (_, body) = run_chat(&llm, &user_messages(&["항응고정 알아?"]), &[], test_ctx()).await;
    assert_eq!(body.tools_used[0], "우리 약 정보 검색");
}

#[tokio::test]
async fn agent_does_not_search_invented_drug_name() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "타이레놀".to_string(),
    )]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["파이썬으로 정렬 코드 짜줘"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.reply, "확인해 드릴게요.");
    assert!(body.tools_used.is_empty());

    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "타이레놀".to_string(),
    )]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["항응고정 먹을 때 조심할 거 있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_ne!(body.steps[0].query, "타이레놀");
    assert!(
        body.steps[0].query.contains("항응고정"),
        "{}",
        body.steps[0].query
    );

    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "항응고정 예시".to_string(),
    )]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["항응고정 먹을 때 조심할 거 있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.steps[0].query, "항응고정 예시");
}

#[tokio::test]
async fn agent_answers_capability_question_without_search() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("search_our_drugs".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let (_, body) = run_chat(&llm, &user_messages(&["뭘 할수있다고?"]), &[], test_ctx()).await;
    assert_eq!(body.reply, "확인해 드릴게요.");
    assert!(body.tools_used.is_empty());
    assert!(body.steps.is_empty());
    assert!(llm.plan_systems.lock().unwrap().is_empty());
    assert!(!llm.chat_systems.lock().unwrap().is_empty());
}

#[tokio::test]
async fn agent_capability_falls_back_to_fixed_reply() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![]);
    llm.chat_queue.lock().unwrap().push_back(String::new());
    let (_, body) = run_chat(&llm, &user_messages(&["뭘 할수있다고?"]), &[], test_ctx()).await;
    let expected =
        ufill::rules::chat_guard::tone::paragraphize(ufill::rules::symptoms::CAPABILITY_REPLY, &[]);
    assert_eq!(body.reply, expected);
    assert!(body.tools_used.is_empty());
    assert!(body.steps.is_empty());
}

#[tokio::test]
async fn agent_capability_with_drug_name_still_searches() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "항응고정".to_string(),
    )]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["항응고정 부작용 알려줘 도와줘"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.tools_used[0], "우리 약 정보 검색");
}

#[tokio::test]
async fn agent_corrects_short_typo_below_trigram_gate() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "항응구정에 관하여".to_string(),
    )]);
    let mut ctx = test_ctx();
    ctx.web = Arc::new(WebHandle::Empty);
    let (_, body) = run_chat(&llm, &user_messages(&["항응구정에 관하여"]), &[], ctx).await;
    assert_eq!(
        body.tools_used
            .iter()
            .filter(|t| t.as_str() == "우리 약 정보 검색")
            .count(),
        2
    );
    assert!(body.steps.iter().any(|s| s.thought.contains("오타 교정")));
    assert!(
        body.steps.last().unwrap().query.contains("항응고정"),
        "{:?}",
        body.steps.last()
    );
}

#[tokio::test]
async fn chat_stream_reports_progress_then_answer() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::scripted(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "와파린".to_string(),
    )]);
    let (events, done) = run_chat(
        &llm,
        &user_messages(&["와파린 먹을 때 조심할 거 있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    let kinds: Vec<&str> = event_types(&events)
        .into_iter()
        .filter(|t| *t != "thought")
        .collect();
    assert_eq!(
        kinds,
        vec![
            "status",
            "thinking",
            "tool",
            "tool_done",
            "thinking",
            "answering",
            "delta",
            "delta",
            "done"
        ]
    );
    let tool = events.iter().find(|e| e.event_type == "tool").unwrap();
    let tool_done = events.iter().find(|e| e.event_type == "tool_done").unwrap();
    let tool_step = tool.step.clone().unwrap();
    assert_eq!(tool_step.tool, "우리 약 정보 검색");
    assert!(!tool_step.tool.is_empty() && !tool_step.thought.is_empty() && !tool_step.found);
    assert!(tool_done.step.clone().unwrap().found);
    assert!(!done.sources.is_empty());
    assert_eq!(
        done.reply,
        "확인해 드릴게요.\n\n자세한 건 의사나 약사와 상담하세요."
    );
}

#[tokio::test]
async fn chat_stream_sends_answer_sentence_by_sentence() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "와파린".to_string(),
    )]);
    llm.stream_queue.lock().unwrap().push_back(vec![(
        "answer".to_string(),
        "항응고정은 출혈 위험이 있습니다. 비타민K가 많은 채소는 주의하세요.\n\n* 상담하세요"
            .to_string(),
    )]);
    let (events, done) = run_chat(
        &llm,
        &user_messages(&["와파린 먹을 때 조심할 거 있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(
        deltas(&events),
        vec![
            "항응고정은 출혈 위험이 있어요.",
            " 비타민K가 많은 채소는 주의하세요.",
            "\n- 상담하세요",
            "\n\n자세한 건 의사나 약사와 상담하세요.",
        ]
    );
    assert!(done.reply.matches("상담하세요").count() >= 1);
    assert_eq!(events.last().unwrap().event_type, "done");
}

#[tokio::test]
async fn chat_stream_stops_before_sentence_with_ungrounded_number() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "와파린".to_string(),
    )]);
    llm.stream_queue.lock().unwrap().push_back(vec![(
        "answer".to_string(),
        "항응고정은 출혈 위험이 있어요. 출혈은 3일 안에 생길 수 있어요. 상담하세요.".to_string(),
    )]);
    let (events, done) = run_chat(
        &llm,
        &user_messages(&["와파린 먹을 때 조심할 거 있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(deltas(&events), vec!["항응고정은 출혈 위험이 있어요."]);
    assert!(done.reply.contains("보여 드리지 않아요"), "{}", done.reply);
}

#[tokio::test]
async fn loose_mode_drops_number_sentence_and_continues() {
    // 정식(loose): 근거 없는 숫자가 든 문장만 빼고 이어 간다. 끝에 안내 한 줄.
    let _mode = use_loose_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "와파린".to_string(),
    )]);
    llm.stream_queue.lock().unwrap().push_back(vec![(
        "answer".to_string(),
        "항응고정은 출혈 위험이 있어요. 출혈은 3일 안에 생길 수 있어요. 상담하세요.".to_string(),
    )]);
    let (events, done) = run_chat(
        &llm,
        &user_messages(&["와파린 먹을 때 조심할 거 있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    let got = deltas(&events);
    assert!(
        got.iter()
            .any(|d| d.contains("항응고정은 출혈 위험이 있어요.")),
        "{got:?}"
    );
    assert!(
        !got.iter().any(|d| d.contains("3일")),
        "숫자 문장이 화면에 나가면 안 된다: {got:?}"
    );
    assert!(
        got.iter().any(|d| d.contains("확인되지 않은 숫자")),
        "끝에 안내가 붙어야 한다: {got:?}"
    );
    assert!(
        !done.reply.contains("보여 드리지 않아요"),
        "정식 모드는 전체 차단이 아니다: {}",
        done.reply
    );
}

#[tokio::test]
async fn side_effect_question_without_side_effect_sources() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::broken();
    let mut ctx = test_ctx();
    ctx.web = Arc::new(WebHandle::Snippet {
        title: "모르는약정 - 백과사전".to_string(),
        url: "https://example.com/x".to_string(),
        snippet: "모르는약정은 해열진통제로 쓰는 의약품이다.".to_string(),
    });
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["모르는약정 부작용 알려줘"]),
        &[],
        ctx,
    )
    .await;
    assert_eq!(body.tools_used.last().unwrap(), "백과사전 검색");
    assert_eq!(
        body.reply,
        "부작용은 찾은 자료에 없어요. 약 포장의 설명서를 보시거나 의사·약사에게 확인해 주세요."
    );
    assert!(!body.web_sources.is_empty());
}

#[tokio::test]
async fn dose_sentence_from_source_is_kept() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("search_encyclopedia".to_string())]);
    llm.chat_queue.lock().unwrap().push_back(
        "판콜에이내복액에는 아세트아미노펜 300.0mg이 들어 있어요. 1병씩 드세요. 상담하세요."
            .to_string(),
    );
    let mut ctx = test_ctx();
    ctx.web = Arc::new(WebHandle::Snippet {
        title: "판콜에이내복액 - 네이버 지식백과".to_string(),
        url: "https://terms.naver.com/x".to_string(),
        snippet: "1병 (30mL) 중 아세트아미노펜 300.0mg".to_string(),
    });
    let (_, body) = run_chat(&llm, &user_messages(&["판콜에이 어떻게 먹어?"]), &[], ctx).await;
    assert!(body.reply.contains("1병씩 드세요"), "{}", body.reply);
    assert!(
        body.reply.contains("300.0mg이 들어 있어요"),
        "{}",
        body.reply
    );
    assert!(!body.reply.contains("복용량·횟수는 처방이나"));
}

#[tokio::test]
async fn rewrite_target_detects_summary_request() {
    fn msgs(question: &str) -> Vec<ChatMessage> {
        vec![
            ChatMessage {
                role: "user".to_string(),
                content: "프라네어캡슐".to_string(),
            },
            ChatMessage {
                role: "assistant".to_string(),
                content: "프라네어캡슐은 기관지천식에 사용돼요.".to_string(),
            },
            ChatMessage {
                role: "user".to_string(),
                content: question.to_string(),
            },
        ]
    }
    assert_eq!(
        rewrite_target(&msgs("요약해서 알려줘")),
        Some("프라네어캡슐은 기관지천식에 사용돼요.".to_string())
    );
    assert!(rewrite_target(&msgs("간략하게 알려줘")).is_some());
    assert!(rewrite_target(&msgs("좀 더 쉽게 말해줘")).is_none());
    assert!(rewrite_target(&msgs("다시 알려줘")).is_none());
    assert!(rewrite_target(&msgs("프라네어캡슐 짧게 정리해줘")).is_some());
    for q in [
        "대신 요약해줘",
        "이거 요약해줘",
        "위에 내용 요약해줘",
        "각각 요약해줘",
        "한번 요약해줘",
    ] {
        assert!(rewrite_target(&msgs(q)).is_some(), "{q}");
    }
    assert!(rewrite_target(&msgs("타이레놀 요약해줘")).is_none());
    assert!(rewrite_target(&msgs("부작용은?")).is_none());
    assert!(rewrite_target(&user_messages(&["요약해줘"])).is_none());
}

#[tokio::test]
async fn chat_summary_request_uses_ai_picked_items() {
    let _mode = use_strict_rules();
    let previous = "프라네어캡슐은 기관지천식, 알레르기비염에 사용돼요.\n\n\
        쇼크, 백혈구감소, 혈소판감소, 간기능장애 등의 부작용이 나타날 수 있어요.\n\n\
        유당 불내성 분은 이 약을 복용하면 안 돼요.";
    let llm = ScriptMock::planning(vec![]);
    *llm.summary_fields.lock().unwrap() = Some(json!({
        "side_effects": ["쇼크", "두통", "간기능장애"],
        "avoid": ["유당 불내성", "쇼크"],
    }));
    let messages = vec![
        ChatMessage {
            role: "user".to_string(),
            content: "프라네어캡슐".to_string(),
        },
        ChatMessage {
            role: "assistant".to_string(),
            content: previous.to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: "요약해서 알려줘".to_string(),
        },
    ];
    let (_, body) = run_chat(&llm, &messages, &[], test_ctx()).await;
    assert_eq!(body.tools_used, vec!["앞 답변 요약"]);
    assert!(body.sources.is_empty());
    assert_eq!(
        body.reply,
        "프라네어캡슐은 기관지천식, 알레르기비염에 사용돼요.\n\n대표적인 부작용은 쇼크, 간기능장애 등이에요.\n\n\
         유당 불내성에 해당하는 분은 먹기 전에 꼭 의사나 약사와 상의하세요."
    );
}

#[tokio::test]
async fn chat_summary_falls_back_to_rule_when_ai_invents() {
    let _mode = use_strict_rules();
    let previous = "프라네어캡슐은 기관지천식, 알레르기비염에 사용돼요.\n\n\
        쇼크, 백혈구감소, 혈소판감소, 간기능장애 등의 부작용이 나타날 수 있어요.\n\n\
        유당 불내성 분은 이 약을 복용하면 안 돼요.";
    let llm = ScriptMock::planning(vec![]);
    *llm.summary_fields.lock().unwrap() = Some(json!({"side_effects": ["졸음"], "avoid": []}));
    let messages = vec![
        ChatMessage {
            role: "user".to_string(),
            content: "프라네어캡슐".to_string(),
        },
        ChatMessage {
            role: "assistant".to_string(),
            content: previous.to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: "요약해서 알려줘".to_string(),
        },
    ];
    let (_, body) = run_chat(&llm, &messages, &[], test_ctx()).await;
    assert!(
        body.reply.starts_with("프라네어캡슐은 기관지천식, 알레르기비염에 사용돼요.\n\n쇼크, 백혈구감소, 혈소판감소 등의"),
        "{}",
        body.reply
    );
}

#[tokio::test]
async fn thought_without_search_intent_is_replaced() {
    assert_eq!(
        _clean_thought("프라네어캡슐은 탁센의 한 종류예요.", "lookup_drug_label"),
        "'식약처 약 설명서' 도구로 찾아볼게요"
    );
    assert_eq!(
        _clean_thought("프라네어캡슐 정보를 찾아요.", "lookup_drug_label"),
        "프라네어캡슐 정보를 찾아요."
    );
}

#[tokio::test]
async fn thought_keeps_only_search_sentences() {
    assert_eq!(
        _clean_thought(
            "탁센은 나프록센의 약칭이에요. 나프록센 정보를 찾을게요.",
            "lookup_drug_label"
        ),
        "나프록센 정보를 찾을게요."
    );
}

// ---------- 여러 약 질문 ----------

fn per_drug_llm() -> ScriptMock {
    let mut llm = ScriptMock::planning(vec![]);
    llm.per_drug = true;
    llm
}

#[tokio::test]
async fn chat_multiple_drugs_searches_each_and_answers_each() {
    let _mode = use_strict_rules();
    let llm = per_drug_llm();
    let mut ctx = test_ctx();
    ctx.web = Arc::new(WebHandle::Empty);
    let names = ["해열진통정", "항응고정", "소염진퉁정"]
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["해열진통정, 항응고정, 소염진퉁정 각각 어떤 약이야?"]),
        &names,
        ctx,
    )
    .await;
    assert_eq!(
        llm.answer_calls.lock().unwrap().clone(),
        vec!["해열진통정", "항응고정"]
    );
    let steps: Vec<(String, String, bool)> = body
        .steps
        .iter()
        .map(|s| (s.query.clone(), s.tool.clone(), s.found))
        .collect();
    assert_eq!(
        steps,
        vec![
            (
                "해열진통정".to_string(),
                "우리 약 정보 검색".to_string(),
                true
            ),
            (
                "항응고정".to_string(),
                "우리 약 정보 검색".to_string(),
                true
            ),
            (
                "소염진퉁정".to_string(),
                "우리 약 정보 검색".to_string(),
                false
            ),
            (
                "소염진퉁정".to_string(),
                "식약처 약 설명서".to_string(),
                false
            ),
            ("소염진퉁정".to_string(), "백과사전 검색".to_string(), false),
        ]
    );
    let paragraphs: Vec<&str> = body.reply.split("\n\n").collect();
    assert!(
        paragraphs[0].starts_with("해열진통정은"),
        "{}",
        paragraphs[0]
    );
    assert!(paragraphs[1].starts_with("항응고정은"), "{}", paragraphs[1]);
    assert_eq!(
        paragraphs[2],
        "소염진퉁정은 찾은 자료가 없어요. 약 이름이 맞는지 확인해 주세요."
    );
    assert_eq!(
        paragraphs.last().unwrap(),
        &"자세한 건 의사나 약사와 상담하세요."
    );
    assert!(!body.reply.contains("의사·약사와 상담하세요."));
    assert_eq!(
        body.reply
            .matches("자세한 건 의사나 약사와 상담하세요.")
            .count(),
        1
    );
    let products: Vec<&str> = body
        .sources
        .iter()
        .map(|s| s.product_name.as_str())
        .collect();
    assert!(products.contains(&"해열진통정 500mg (예시)"));
    assert!(products.contains(&"항응고정 (예시)"));
}

#[tokio::test]
async fn typed_question_with_several_drugs_searches_each() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![]);
    *llm.extract_queue.lock().unwrap() = vec![vec![
        "해열진통정".to_string(),
        "항응고정이랑".to_string(),
        "지어낸약정".to_string(),
    ]]
    .into();
    let piece = vec![(
        "answer".to_string(),
        "해열진통정은 해열진통정 500mg (예시)의 효능 설명 자리예요.".to_string(),
    )];
    llm.stream_queue.lock().unwrap().push_back(piece.clone());
    llm.stream_queue.lock().unwrap().push_back(piece);
    llm.stream_queue.lock().unwrap().push_back(vec![(
        "answer".to_string(),
        "항응고정은 항응고정 (예시)의 효능 설명 자리예요.".to_string(),
    )]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["해열진통정이랑 항응고정 각각 무슨 약이야?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(llm.answer_calls.lock().unwrap().len(), 0);
    let queries: Vec<&str> = body.steps.iter().map(|s| s.query.as_str()).collect();
    assert_eq!(queries, vec!["해열진통정", "항응고정"]);
    let anchors: Vec<&str> = body
        .steps
        .iter()
        .filter_map(|s| s.anchor.as_deref())
        .collect();
    assert_eq!(anchors, vec!["해열진통정", "항응고정"]);
    let products: Vec<&str> = body
        .sources
        .iter()
        .map(|s| s.product_name.as_str())
        .collect();
    assert!(products.contains(&"해열진통정 500mg (예시)"));
    assert!(products.contains(&"항응고정 (예시)"));
}

#[tokio::test]
async fn multiple_drugs_answer_without_forced_title() {
    let _mode = use_strict_rules();
    let llm = per_drug_llm();
    let names = ["해열진통정", "항응고정"]
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["해열진통정이랑 항응고정 각각 부작용 알려줘"]),
        &names,
        test_ctx(),
    )
    .await;
    assert!(!body.reply.contains("[["));
    assert!(body.reply.contains("해열진통정은") && body.reply.contains("항응고정은"));
    let anchors: Vec<&str> = body
        .steps
        .iter()
        .filter_map(|s| s.anchor.as_deref())
        .collect();
    assert_eq!(anchors, vec!["해열진통정", "항응고정"]);
}

#[tokio::test]
async fn single_drug_question_does_not_extract_names() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "해열진통정".to_string(),
    )]);
    *llm.extract_queue.lock().unwrap() = vec![vec!["해열진통정".to_string()]].into();
    llm.stream_queue.lock().unwrap().push_back(vec![(
        "answer".to_string(),
        "해열진통정은 해열진통정 500mg (예시)의 효능 설명 자리예요.".to_string(),
    )]);
    run_chat(
        &llm,
        &user_messages(&["해열진통정 부작용 알려줘"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(*llm.extract_calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn interaction_question_keeps_interaction_tool() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "check_interactions".to_string(),
        "해열진통정 항응고정".to_string(),
    )]);
    *llm.extract_queue.lock().unwrap() =
        vec![vec!["해열진통정".to_string(), "항응고정".to_string()]].into();
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인된 경고를 알려 드려요.".to_string());
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["해열진통정이랑 항응고정 같이 먹어도 돼?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.tools_used[0], "같이 먹어도 되는지 확인");
}

#[tokio::test]
async fn extract_drug_names_keeps_longer_overlapping_name() {
    let llm = ScriptMock::planning(vec![]);
    *llm.extract_queue.lock().unwrap() = vec![vec![
        "타이레놀".to_string(),
        "타이레놀정".to_string(),
        "탁센".to_string(),
    ]]
    .into();
    let names = extract_drug_names(&llm, &test_prompts(), "타이레놀정이랑 탁센 차이가 뭐야?")
        .await
        .unwrap();
    assert_eq!(names, vec!["타이레놀정", "탁센"]);
}

#[tokio::test]
async fn follow_up_without_names_inherits_previous_drugs() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![]);
    *llm.extract_queue.lock().unwrap() =
        vec![vec!["해열진통정".to_string(), "항응고정".to_string()]].into();
    llm.stream_queue.lock().unwrap().push_back(vec![(
        "answer".to_string(),
        "해열진통정은 해열진통정 500mg (예시)의 부작용 설명 자리예요.".to_string(),
    )]);
    let messages = vec![
        ChatMessage {
            role: "user".to_string(),
            content: "해열진통정이랑 항응고정 각각 무슨 약이야?".to_string(),
        },
        ChatMessage {
            role: "assistant".to_string(),
            content: "해열진통정은 … 항응고정은 …".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: "각각 부작용은 뭐야?".to_string(),
        },
    ];
    let (_, body) = run_chat(&llm, &messages, &[], test_ctx()).await;
    let queries: Vec<&str> = body.steps.iter().map(|s| s.query.as_str()).collect();
    assert_eq!(queries, vec!["해열진통정", "항응고정"]);
    let section_types: Vec<&str> = body
        .sources
        .iter()
        .map(|s| s.section_type.as_str())
        .collect();
    assert!(section_types.iter().all(|t| *t == "부작용"));
}

#[tokio::test]
async fn without_consult_keeps_other_sentences() {
    assert_eq!(
        _without_consult(
            "가약은 두통에 써요. 자세한 건 의사나 약사와 상담하세요.\n\n이 약을 쓰는 방법은 처방한 의사나 약사의 안내를 따르세요."
        ),
        "가약은 두통에 써요."
    );
    assert_eq!(
        _without_consult("발진이 나타나면 바로 의사나 약사에게 알리세요."),
        "발진이 나타나면 바로 의사나 약사에게 알리세요."
    );
    assert_eq!(
        _without_consult("약을 복용하기 전에는 반드시 의사나 약사와 상담해 주세요."),
        ""
    );
    assert_eq!(
        _without_consult("약물 상호작용에 대해 궁금한 점은 의사나 약사에게 문의해 주세요."),
        ""
    );
    assert_eq!(
        _without_consult("가약은 두통에 써요. 의사나 약사와 상담해 주세요."),
        "가약은 두통에 써요."
    );
}

#[tokio::test]
async fn without_part_notes_dedupes_shared_notes() {
    use ufill::rules::chat_guard::grounding::UNVERIFIED_NOTE;
    let (part, notes) = _without_part_notes(&format!("가약은 두통에 써요.\n\n{UNVERIFIED_NOTE}"));
    assert_eq!(part, "가약은 두통에 써요.");
    assert_eq!(notes, vec![UNVERIFIED_NOTE.to_string()]);
    let (part, notes) = _without_part_notes("근거만으로 쓴 답이에요.");
    assert_eq!(part, "근거만으로 쓴 답이에요.");
    assert!(notes.is_empty());
}

#[tokio::test]
async fn multiple_drugs_search_and_answer_stepwise() {
    let _mode = use_strict_rules();
    let llm = per_drug_llm();
    let names = ["해열진통정", "항응고정"]
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    let (events, _) = run_chat(
        &llm,
        &user_messages(&["해열진통정이랑 항응고정 각각 부작용 알려줘"]),
        &names,
        test_ctx(),
    )
    .await;
    assert_eq!(llm.plan_systems.lock().unwrap().len(), 4);
    let tools: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            (e.event_type == "tool" || e.event_type == "tool_done")
                && e.step.as_ref().is_some_and(|s| s.query == "해열진통정")
        })
        .map(|(i, _)| i)
        .collect();
    let tools2: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            (e.event_type == "tool" || e.event_type == "tool_done")
                && e.step.as_ref().is_some_and(|s| s.query == "항응고정")
        })
        .map(|(i, _)| i)
        .collect();
    let delta1 = events
        .iter()
        .position(|e| {
            e.event_type == "delta" && e.text.as_deref().unwrap_or("").contains("해열진통정은")
        })
        .unwrap();
    let delta2 = events
        .iter()
        .position(|e| {
            e.event_type == "delta" && e.text.as_deref().unwrap_or("").contains("항응고정은")
        })
        .unwrap();
    assert!(!tools.is_empty() && !tools2.is_empty());
    assert!(*tools.iter().max().unwrap() < delta1);
    assert!(delta1 < *tools2.iter().min().unwrap() && *tools2.iter().min().unwrap() < delta2);
    assert_eq!(events.last().unwrap().event_type, "done");
    let response = last_response(&events);
    let kinds: Vec<&str> = response.blocks.iter().map(|b| b.kind.as_str()).collect();
    assert_eq!(kinds, vec!["tool", "answer", "tool", "answer"]);
    assert_eq!(response.chat_id.len(), 32);
    assert!(
        response
            .blocks
            .iter()
            .all(|b| b.chat_id == response.chat_id)
    );
    let seqs: Vec<i64> = response.blocks.iter().map(|b| b.seq).collect();
    assert_eq!(seqs, vec![1, 2, 3, 4]);
}

#[test]
fn multi_drug_overview_title_mentions_each_drug() {
    // 여러 약 질문에서 항목별 정리는 약마다 '**이름** — …정리했어요.' 머리말을 붙인다
    // (원본은 _overview_reply를 패치했지만, Rust에서는 실제 함수를 직접 확인한다).
    use ufill::services::chat::overview::_overview_title;
    let context = "[식약처 의약품 제품 허가정보] 해열진통정 500mg (예시) (예시제약)";
    let mut ids = HashMap::new();
    ids.insert("해열진통정 500mg (예시)".to_string(), 7i64);
    let title = _overview_title(context, &ids).unwrap();
    assert!(
        title.starts_with("**") && title.contains("해열진통정") && title.contains("정리했어요")
    );
}

// ---------- test_chat.py: 항목별 정리 ----------

fn overview_llm() -> ScriptMock {
    let llm = ScriptMock::planning(vec![PlanSpec::Action("lookup_drug_label".to_string())]);
    *llm.overview_fields.lock().unwrap() = Some(json!({
        "efficacy": ["감기 증상 완화"],
        "usage": "",
        "avoid": [],
        "caution": [],
        "common_side_effects": ["졸음", "입마름", "변비"],
        "serious_side_effects": [],
        "key_points": [],
        "interactions": [],
        "special": [],
    }));
    llm
}

#[tokio::test]
async fn overview_question_answers_with_labeled_lines() {
    let _mode = use_strict_rules();
    let llm = overview_llm();
    let (_, body) = run_chat(&llm, &user_messages(&["종합감기정"]), &[], test_ctx()).await;
    assert_eq!(llm.overview_calls(), 1);
    assert!(llm.chat_systems.lock().unwrap().is_empty());
    assert!(body.web_sources.is_empty());
    assert_eq!(body.label_sources.len(), 3);
    assert!(
        body.label_sources
            .iter()
            .all(|s| s.product_name == "종합감기정 (예시)")
    );
    assert!(
        body.reply
            .contains("- **효능**: 감기 증상 완화에 쓰는 약이에요."),
        "{}",
        body.reply
    );
    assert!(
        body.reply.contains("- **흔한 부작용**: 졸음, 입마름 등"),
        "{}",
        body.reply
    );
    assert!(!body.reply.contains("변비"));
}

#[tokio::test]
async fn overview_falls_back_to_prose_when_fields_empty() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("lookup_drug_label".to_string())]);
    *llm.overview_fields.lock().unwrap() = Some(json!({}));
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let (_, body) = run_chat(&llm, &user_messages(&["종합감기정"]), &[], test_ctx()).await;
    assert!(!llm.chat_systems.lock().unwrap().is_empty());
    assert!(!body.reply.contains("효능:"));
}

#[tokio::test]
async fn specific_question_does_not_use_overview() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("lookup_drug_label".to_string())]);
    *llm.overview_fields.lock().unwrap() = Some(json!({}));
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["감기약 부작용 알려줘"]),
        &[],
        test_ctx(),
    )
    .await;
    assert!(!body.reply.contains("- **흔한 부작용**:"));
}

#[tokio::test]
async fn overview_schema_limits_match_rules() {
    use ufill::services::chat::overview::{_OVERVIEW_SCHEMA, OVERVIEW_MAX};
    let limits = OVERVIEW_MAX();
    let schema = _OVERVIEW_SCHEMA();
    let props = schema.get("properties").unwrap().as_object().unwrap();
    for (key, limit) in &limits {
        let prop = &props[key.as_str()];
        if prop.get("type").unwrap() == "array" {
            assert_eq!(
                prop.get("items")
                    .unwrap()
                    .get("maxLength")
                    .unwrap()
                    .as_u64()
                    .unwrap() as usize,
                *limit,
                "{key}"
            );
        } else {
            assert_eq!(
                prop.get("maxLength").unwrap().as_u64().unwrap() as usize,
                *limit,
                "{key}"
            );
        }
    }
}

#[tokio::test]
async fn overview_streams_field_names_not_contents() {
    let _mode = use_strict_rules();
    let llm = overview_llm();
    let raw = llm
        .overview_fields
        .lock()
        .unwrap()
        .clone()
        .unwrap()
        .to_string();
    *llm.json_parts_queue.lock().unwrap() = VecDeque::from([raw
        .chars()
        .collect::<Vec<_>>()
        .chunks(5)
        .map(|c| ("answer".to_string(), c.iter().collect::<String>()))
        .collect::<Vec<_>>()]);
    *llm.overview_fields.lock().unwrap() = None;
    let (events, body) = run_chat(&llm, &user_messages(&["종합감기정"]), &[], test_ctx()).await;
    let answering: Vec<String> = events
        .iter()
        .filter(|e| e.event_type == "answering")
        .map(|e| e.message.clone())
        .collect();
    assert!(
        answering
            .iter()
            .any(|m| m.contains("효능 정리하는 중 (1/9)")),
        "{answering:?}"
    );
    assert!(
        answering.iter().any(|m| m.contains("(9/9)")),
        "{answering:?}"
    );
    let dump = serde_json::to_string(&events).unwrap();
    assert!(!dump.contains("변비"));
    assert_eq!(*llm.overview_fields.lock().unwrap(), None);
    assert!(body.reply.contains("- **흔한 부작용**: 졸음, 입마름 등"));
}

#[tokio::test]
async fn partial_overview_uses_finished_fields_only() {
    use ufill::services::chat::_finished_fields;
    let raw = "{\n \"efficacy\": [\"감기 증상 완화에 쓰는 약이에요.\"],\n \"usage\": \"성인은 1회 2정 \\\"식후\\\"에\", \n \"avoid\": [";
    assert_eq!(
        _finished_fields(raw),
        Some(json!({
            "efficacy": ["감기 증상 완화에 쓰는 약이에요."],
            "usage": "성인은 1회 2정 \"식후\"에",
        }))
    );
    assert_eq!(_finished_fields("{\"efficacy\": [\"두통\""), None);
    assert_eq!(_finished_fields(""), None);
}

#[tokio::test]
async fn overview_thinking_is_sent_as_reasoning() {
    use ufill::services::chat::_overview_reply;
    let llm = overview_llm();
    *llm.json_parts_queue.lock().unwrap() = VecDeque::from([vec![
        ("reasoning".to_string(), "Pick efficacy first.".to_string()),
        ("answer".to_string(), "{}".to_string()),
    ]]);
    let (events, _) = _overview_reply(
        &llm,
        &test_prompts(),
        "[우리 약 정보 검색]\n- 해열진통정 500mg (예시): 통증에 쓰는 약입니다.",
        false,
        None,
        true,
        "",
    )
    .await
    .unwrap();
    let kinds: Vec<&str> = events.iter().map(|e| e.event_type.as_str()).collect();
    assert_eq!(kinds, vec!["reasoning"]);
    let reasoning: String = events.iter().filter_map(|e| e.text.clone()).collect();
    assert_eq!(reasoning, "Pick efficacy first.");
}

// ---------- test_chat_correct.py ----------

#[tokio::test]
async fn agent_corrects_typo_and_retries_with_fixed_name() {
    // '해열진퉁정'(오타)으로 물으면 약 정보가 다 비고, 교정이 '해열진통정 500mg (예시)'으로 다시 찾아 답한다
    let _mode = use_strict_rules();
    let mut retriever = RetrieverHandle::new(mock_data::mock_drugs());
    retriever.script.insert(
        "진퉁정".to_string(),
        vec![SearchHit {
            drug_id: 1,
            kind: "human".to_string(),
            product_name: "해열진통정 500mg (예시)".to_string(),
            section_type: "효능".to_string(),
            snippet: String::new(),
            score: 0.9,
            source: "mock".to_string(),
            match_: "name".to_string(),
            permit_status: None,
        }],
    );
    let mut ctx = test_ctx();
    ctx.retriever = Arc::new(retriever);
    ctx.web = Arc::new(WebHandle::Empty);
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "search_our_drugs".to_string(),
        "해열진퉁정".to_string(),
    )]);
    let (_, body) = run_chat(&llm, &user_messages(&["해열진퉁정 뭐야?"]), &[], ctx).await;
    assert_eq!(
        body.tools_used,
        vec![
            "우리 약 정보 검색",
            "식약처 약 설명서",
            "백과사전 검색",
            "우리 약 정보 검색"
        ]
    );
    let last = body.steps.last().unwrap();
    assert!(last.by_rule && last.found && last.thought.starts_with("(규칙) 오타 교정"));
    assert_eq!(last.query, "해열진통정 500mg (예시)");
    assert!(
        body.reply
            .starts_with("'해열진통정 500mg (예시)'으로 보고 답해요.")
    );
}

#[tokio::test]
async fn correction_candidates_from_name_search() {
    use ufill::schemas::search::SearchHit;
    let _mode = use_strict_rules();
    let mut ctx = test_ctx();
    let mut retriever = RetrieverHandle::new(mock_data::mock_drugs());
    retriever.script.insert(
        "해열진퉁정".to_string(),
        vec![SearchHit {
            drug_id: 1,
            kind: "human".to_string(),
            product_name: "해열진통정 500mg (예시)".to_string(),
            section_type: "효능".to_string(),
            snippet: String::new(),
            score: 0.9,
            source: "mock".to_string(),
            match_: "name".to_string(),
            permit_status: None,
        }],
    );
    ctx.retriever = Arc::new(retriever);
    let candidates = correction_candidates(&ctx, "해열진퉁정", 1, 2);
    assert_eq!(
        candidates,
        vec![(
            "해열진퉁정".to_string(),
            "해열진통정 500mg (예시)".to_string()
        )]
    );
}

#[tokio::test]
async fn correction_candidates_empty_when_name_search_empty() {
    let _mode = use_strict_rules();
    let mut ctx = test_ctx();
    let mut retriever = RetrieverHandle::new(mock_data::mock_drugs());
    retriever.empty_all = true;
    ctx.retriever = Arc::new(retriever);
    let candidates = correction_candidates(&ctx, "모르는약정", 1, 2);
    assert!(candidates.is_empty());
}

#[tokio::test]
async fn loose_correction_fact_mentions_fixed_name() {
    use ufill::services::chat::_Step;
    let done = vec![_Step {
        action: "search_our_drugs".to_string(),
        query: "타이레놀".to_string(),
        ai_query: "타이네놀".to_string(),
        thought: "생각".to_string(),
        by_rule: false,
        result: ToolResult {
            observation: "찾음".to_string(),
            ..ToolResult::default()
        },
    }];
    let fact = loose_correction_fact(
        &done,
        &[("타이네놀".to_string(), "타이레놀".to_string())],
        0,
    );
    assert!(fact.contains("타이레놀"));
}

#[tokio::test]
async fn correction_fact_mentions_fixed_name() {
    use ufill::services::chat::_Step;
    let done = vec![_Step {
        action: "search_our_drugs".to_string(),
        query: "해열진통정 500mg (예시)".to_string(),
        ai_query: "해열진퉁정".to_string(),
        thought: "(규칙) 오타 교정 '해열진퉁정'을(를) '해열진통정 500mg (예시)'으로 보고 찾아요"
            .to_string(),
        by_rule: true,
        result: ToolResult {
            observation: "찾음".to_string(),
            ..ToolResult::default()
        },
    }];
    let fact = correction_fact(&done);
    assert!(fact.contains("해열진통정"));
}

#[tokio::test]
async fn correction_note_for_fixed_name() {
    assert_eq!(
        correction_note("해열진통정"),
        "'해열진통정'으로 보고 답해요."
    );
    assert_eq!(correction_note("가나정"), "'가나정'으로 보고 답해요.");
}

#[tokio::test]
async fn candidates_fact_lists_names() {
    let fact = candidates_fact(&[("항응구정".to_string(), "항응고정 (예시)".to_string())]);
    assert!(fact.contains("항응구정") && fact.contains("항응고정 (예시)"));
    assert!(candidates_fact(&[]).is_empty());
}

#[tokio::test]
async fn correction_due_only_after_full_chain_empty() {
    use ufill::services::chat::_Step;
    fn empty_step(action: &str) -> _Step {
        _Step {
            action: action.to_string(),
            query: "q".to_string(),
            ai_query: "q".to_string(),
            thought: "t".to_string(),
            by_rule: false,
            result: ToolResult::default(),
        }
    }
    let full: Vec<_Step> = [
        "search_our_drugs",
        "lookup_drug_label",
        "search_encyclopedia",
    ]
    .iter()
    .map(|a| empty_step(a))
    .collect();
    assert!(correction_due(&full));
    assert!(!correction_due(&[]));
    let mut with_result = full.clone();
    with_result[0].result = ToolResult {
        observation: "있음".to_string(),
        ..ToolResult::default()
    };
    assert!(!correction_due(&with_result));
    let partial: Vec<_Step> = ["search_our_drugs"].iter().map(|a| empty_step(a)).collect();
    assert!(!correction_due(&partial));
}

// ---------- test_chat_loose.py ----------

#[tokio::test]
async fn loose_typo_candidates_become_facts_for_planner() {
    let _mode = use_loose_rules();
    assert!(is_loose());
    let candidates = vec![("항응구정".to_string(), "항응고정 (예시)".to_string())];
    let facts = candidates_fact(&candidates);
    assert!(facts.contains("typo") && facts.contains("항응고정 (예시)"));
}

#[tokio::test]
async fn loose_follows_ai_answer_without_forcing_search() {
    let _mode = use_loose_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("answer".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("주말에도 여는 약국은 응급의료포털에서 찾아보세요.".to_string());
    // '주말에 여는 약국 있어?'는 지도 질문이라 AI 답을 타지 않는다 (Python 규칙도 같음).
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["약은 보통 언제 먹는 게 좋아?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert!(body.tools_used.is_empty());
    assert!(body.reply.contains("응급의료포털"));
    assert_eq!(llm.plan_systems.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn place_question_answers_with_map_without_ai() {
    // 약국·병원 찾기는 AI 없이 지도로 답한다 (Python test_chat_place_map.py와 같음).
    let llm = ScriptMock::planning(vec![PlanSpec::Action("answer".to_string())]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["강남역 근처 약국 알려줘"]),
        &[],
        test_ctx(),
    )
    .await;
    let map = body.place_map.expect("지도 답장이 있어야 한다");
    assert_eq!(map.place, "강남역");
    assert_eq!(map.kinds, vec!["pharmacy".to_string()]);
    assert!(body.reply.contains("지도"), "{}", body.reply);
    assert!(!body.emergency);
    assert!(
        llm.plan_systems.lock().unwrap().is_empty(),
        "AI를 부르면 안 된다"
    );
}

#[tokio::test]
async fn loose_summary_is_written_by_ai() {
    let _mode = use_loose_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("rewrite_previous".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back(" vasculitis 간략 정리예요.".to_string());
    let messages = vec![
        ChatMessage {
            role: "user".to_string(),
            content: "혈관염 알려줘".to_string(),
        },
        ChatMessage {
            role: "assistant".to_string(),
            content: "혈관염은 혈관 벽에 염증이 생기는 병이에요.".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: "간략하게 알려줘".to_string(),
        },
    ];
    let (_, body) = run_chat(&llm, &messages, &[], test_ctx()).await;
    assert!(body.reply.contains("간략 정리예요"));
    let plans = llm.plan_systems.lock().unwrap();
    assert_eq!(plans.len(), 1);
    assert!(plans[0].contains("rewrite_previous"));
    let systems = llm.chat_systems.lock().unwrap();
    assert!(systems.last().unwrap().contains("[앞 답변]"));
}

#[tokio::test]
async fn loose_capability_question_goes_through_planner() {
    let _mode = use_loose_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("none".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["너 뭐 할 수 있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.tools_used.len(), 0);
    assert_eq!(body.reply, "확인해 드릴게요.");
    assert_eq!(llm.plan_systems.lock().unwrap().len(), 1);
    let systems = llm.chat_systems.lock().unwrap();
    assert!(systems.last().unwrap().contains("what you can do"));
}

#[tokio::test]
async fn loose_small_talk() {
    let _mode = use_loose_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("none".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let (_, body) = run_chat(&llm, &user_messages(&["심심하다"]), &[], test_ctx()).await;
    assert_eq!(body.reply, "확인해 드릴게요.");
    assert_eq!(llm.plan_systems.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn loose_lookup_failure_is_a_fact_for_ai() {
    let _mode = use_loose_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Query(
        "lookup_drug_label".to_string(),
        "가나정".to_string(),
    )]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("가나정은 아직 자료가 없어요.".to_string());
    let mut ctx = test_ctx();
    ctx.label = Arc::new(LabelHandle {
        fixed: Mutex::new(Some(LabelList {
            labels: vec![],
            failed: true,
        })),
    });
    ctx.web = Arc::new(WebHandle::Empty);
    let (_, body) = run_chat(&llm, &user_messages(&["가나정 부작용 알려줘"]), &[], ctx).await;
    assert!(
        !body
            .reply
            .contains(ufill::rules::chat_guard::audience::LOOKUP_FAILED_NOTE),
        "{}",
        body.reply
    );
    let systems = llm.chat_systems.lock().unwrap();
    assert!(systems.last().unwrap().contains("[식약처 조회 실패]"));
}

#[tokio::test]
async fn loose_meds_link_on_register_question() {
    let _mode = use_loose_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("none".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["내 약 등록은 어떻게 해?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(body.reply, "확인해 드릴게요.");
    assert_eq!(
        body.links
            .iter()
            .map(|l| l.page.as_str())
            .collect::<Vec<_>>(),
        vec!["medications"]
    );
}

// ---------- test_chat_cancelled.py ----------

#[tokio::test]
async fn cancelled_drug_note_comes_first() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("lookup_drug_label".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("효능은 이러이러해요.".to_string());
    let mut ctx = test_ctx();
    ctx.label = Arc::new(LabelHandle {
        fixed: Mutex::new(Some(LabelList {
            labels: vec![DrugLabel {
                product_name: "가나정(성분)".to_string(),
                company_name: "예시제약".to_string(),
                source: "식약처 의약품 제품 허가정보".to_string(),
                url: "https://example.com/x".to_string(),
                sections: vec![LabelSection {
                    section_type: "효능".to_string(),
                    body: "혈압을 낮춥니다.".to_string(),
                }],
                prescription: false,
                item_code: "x".to_string(),
                image_url: None,
                etc_otc: String::new(),
                narcotic: None,
                ingredients: vec![],
                updated_at: None,
                cancelled: "취하".to_string(),
                cancelled_date: Some("20240207".to_string()),
            }],
            failed: false,
        })),
    });
    let (_, body) = run_chat(&llm, &user_messages(&["가나정이 뭐야?"]), &[], ctx).await;
    assert!(
        body.reply.starts_with("가나정은 식약처 허가가 취하된 약이에요 (2024년 2월 7일). 지금 드시고 있다면 약사에게 확인해 주세요."),
        "{}",
        body.reply
    );
}

#[tokio::test]
async fn failed_label_lookup_stays_silent_without_data() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::broken();
    let mut ctx = test_ctx();
    let mut retriever = RetrieverHandle::new(mock_data::mock_drugs());
    retriever.empty_all = true;
    ctx.retriever = Arc::new(retriever);
    ctx.label = Arc::new(LabelHandle {
        fixed: Mutex::new(Some(LabelList {
            labels: vec![],
            failed: true,
        })),
    });
    ctx.web = Arc::new(WebHandle::Empty);
    let (_, body) = run_chat(&llm, &user_messages(&["가나정 부작용 알려줘"]), &[], ctx).await;
    assert_eq!(
        body.tools_used,
        vec!["우리 약 정보 검색", "식약처 약 설명서", "백과사전 검색"]
    );
    assert!(
        body.reply
            .starts_with(ufill::rules::chat_guard::audience::LOOKUP_FAILED_NOTE),
        "{}",
        body.reply
    );
    assert!(!body.reply.contains("찾은 자료가 없어요"));
    assert!(body.suggestions.is_empty() && body.sources.is_empty());
}

// ---------- test_chat_ingredients.py ----------

#[tokio::test]
async fn ingredient_question_uses_name_tools() {
    // 와파린·아스피린을 성분 이름으로 물어도 찾는다 (mock 성분 그대로).
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("check_interactions".to_string())]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["와파린이랑 아스피린 같이 먹어도 돼?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert!(body.steps[0].found);
    let systems = llm.chat_systems.lock().unwrap();
    assert!(
        systems.last().unwrap().contains("병용금기"),
        "{}",
        systems.last().unwrap()
    );
    assert!(
        systems.last().unwrap().contains("와파린"),
        "{}",
        systems.last().unwrap()
    );
    assert!(
        systems.last().unwrap().contains("아스피린"),
        "{}",
        systems.last().unwrap()
    );
}

#[tokio::test]
async fn repeated_interaction_tool_is_redirected() {
    // 질문 전체를 검색어로 쓰는 도구는 한 번만 부른다.
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![
        PlanSpec::Query("check_interactions".to_string(), "엘리퀴스".to_string()),
        PlanSpec::Query(
            "check_interactions".to_string(),
            "엘리퀴스 병용".to_string(),
        ),
        PlanSpec::Query("check_interactions".to_string(), "아픽사반".to_string()),
    ]);
    let (_, body) = run_chat(
        &llm,
        &user_messages(&["해열진통정이랑 같이 먹으면 안되는거있어?"]),
        &[],
        test_ctx(),
    )
    .await;
    assert_eq!(
        body.tools_used
            .iter()
            .filter(|t| t.as_str() == "같이 먹어도 되는지 확인")
            .count(),
        1
    );
}

#[tokio::test]
async fn repeated_whole_drug_tool_is_redirected() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![
        PlanSpec::Query("search_our_drugs".to_string(), "와파린".to_string()),
        PlanSpec::Query("search_our_drugs".to_string(), "와파린".to_string()),
    ]);
    let (_, body) = run_chat(&llm, &user_messages(&["와파린 알려줘"]), &[], test_ctx()).await;
    assert_eq!(body.tools_used, vec!["우리 약 정보 검색"]);
}

// ---------- test_chat_narcotic.py ----------

#[test]
fn label_result_marks_narcotic() {
    use ufill::services::chat_tools::labels::_label_result;
    let label = DrugLabel {
        product_name: "수면정".to_string(),
        company_name: "가".to_string(),
        source: "식약처 의약품 제품 허가정보".to_string(),
        url: "u".to_string(),
        sections: vec![LabelSection {
            section_type: "효능".to_string(),
            body: "불면증".to_string(),
        }],
        prescription: false,
        item_code: "x".to_string(),
        image_url: None,
        etc_otc: String::new(),
        narcotic: Some("향정".to_string()),
        ingredients: vec![],
        updated_at: None,
        cancelled: String::new(),
        cancelled_date: None,
    };
    assert!(
        _label_result(&[label], "수면정 뭐야?")
            .observation
            .contains("- 마약류 구분: 마약류(향정신성의약품) (식약처 허가정보)")
    );
    let plain = DrugLabel {
        product_name: "해열정".to_string(),
        company_name: "나".to_string(),
        source: "식약처 의약품 제품 허가정보".to_string(),
        url: "u".to_string(),
        sections: vec![LabelSection {
            section_type: "효능".to_string(),
            body: "열".to_string(),
        }],
        prescription: false,
        item_code: "y".to_string(),
        image_url: None,
        etc_otc: String::new(),
        narcotic: Some(String::new()),
        ingredients: vec![],
        updated_at: None,
        cancelled: String::new(),
        cancelled_date: None,
    };
    assert!(
        !_label_result(&[plain], "해열정 뭐야?")
            .observation
            .contains("마약류")
    );
}

// ---------- test_chat.py: 규칙 단위 ----------

#[test]
fn is_overview_only_for_whole_drug_questions() {
    assert!(is_overview("프라네어캡슐"));
    assert!(is_overview("타이레놀 뭐야?"));
    assert!(is_overview("판콜에이내복액, 타이레놀 각각 어떤 약이야?"));
    assert!(!is_overview("프라네어캡슐 부작용 알려줘"));
    assert!(!is_overview("타이레놀 먹으면 졸려?"));
}

#[test]
fn tidy_reply_drops_repeats_and_cut_tail() {
    let _mode = use_strict_rules();
    let raw =
        "가는 약이에요. 나는 약이에요.\n가는 약이에요. 다른 문장이에요. 이 약은 아졸계와 같은 전신";
    assert_eq!(
        tidy_reply(raw),
        "가는 약이에요.\n나는 약이에요.\n다른 문장이에요."
    );
    // 목록 항목·끝맺은 문장은 마침표가 없어도 남긴다
    assert_eq!(
        tidy_reply("흔한 부작용이에요.\n- 두통"),
        "흔한 부작용이에요.\n- 두통"
    );
    assert_eq!(tidy_reply("출혈이 생길 수 있어요"), "출혈이 생길 수 있어요");
    // 약 이름 없이 프롬프트 문구만 베낀 문장은 뺀다
    assert_eq!(
        tidy_reply("A약과 함께 복용하면 안 돼요. 확인된 경고가 없다."),
        "A약과 함께 복용하면 안 돼요."
    );
}

#[test]
fn tidy_reply_cuts_fabricated_user_turns() {
    // AI가 지어낸 '사용자:' 줄부터는 최종 답에 넣지 않는다.
    let _mode = use_strict_rules();
    let raw = "출혈이 생길 수 있어요.\n\n사용자: 이 약이 안전하나요?\n\n와파린은 일반적으로 안전하지만 주의해요.";
    assert_eq!(tidy_reply(raw), "출혈이 생길 수 있어요.");
}

#[test]
fn tidy_reply_keeps_tool_result_but_drops_cut_tail() {
    // 2026-12-16부터 옮겨 적은 도구 결과 줄은 빼지 않는다. 출력 한도에서 잘린 마지막 조각만 뺀다.
    let _mode = use_strict_rules();
    let raw = "목이 아프고 열이 날 때 쓰는 약으로 사리돈에이정이 있어요.\n\n\
        [증상으로 약 찾기] 식약처 e약은요에서 효능에 '인후통·발열'이 적힌 약 5개. \
        사리돈에이정: 이 약은 두통, 치통 등에 사용해요. 이브큐레이디연질캡슐: 이 약은 두통, 생";
    let out = tidy_reply(raw);
    assert!(out.starts_with("목이 아프고 열이 날 때 쓰는 약으로 사리돈에이정이 있어요."));
    assert!(out.contains("[증상으로 약 찾기]"));
    assert!(!out.ends_with("두통, 생"));
}

#[test]
fn partial_thought_reads_unfinished_json() {
    assert_eq!(_partial_thought("{\"thou"), None);
    assert_eq!(
        _partial_thought("{\"thought\": \"약을 찾"),
        Some(("약을 찾".to_string(), false))
    );
    assert_eq!(
        _partial_thought("{\"thought\": \"\\\"타이\\\" 찾기\", \"action\""),
        Some(("\"타이\" 찾기".to_string(), true))
    );
}

#[test]
fn visible_thought_shows_search_intent_only() {
    assert_eq!(
        _visible_thought("설명서에서 찾", false),
        Some("설명서에서".to_string())
    );
    assert_eq!(_visible_thought("정보가 없습니다 그래서", false), None);
    assert_eq!(
        _visible_thought("약을 찾아볼게요, 효능을 정리할게요.", true),
        Some("약을 찾아볼게요, 효능을 정리할게요.".to_string())
    );
}

// ---------- test_chat_correct.py: 계획·규칙 단위 ----------

#[test]
fn keyword_hints_cover_record_and_food_and_chitchat() {
    use ufill::services::chat::{keyword_hints, record_follow_up_hints};
    assert_eq!(
        keyword_hints("최근에 먹은 약 알려줘"),
        vec!["get_my_records".to_string()]
    );
    assert!(
        keyword_hints("와파린이랑 아스피린 같이 먹어도 돼?")
            .contains(&"check_interactions".to_string())
    );
    assert_eq!(keyword_hints("안녕하세요"), vec!["none".to_string()]);
    assert_eq!(
        record_follow_up_hints("무슨약이있어?", &["지금 먹는 약은 뭐야?".to_string()]),
        vec!["get_my_records".to_string()]
    );
    assert!(record_follow_up_hints("무슨약이있어?", &[]).is_empty());
}

#[test]
fn answer_length_prefers_whole_drug_in_loose_mode() {
    // Python과 같은 우선순위: whole_drug → overview_one/one → overview.
    use ufill::services::chat::plan::_answer_length;
    let _mode = use_loose_rules();
    let prompts = test_prompts();
    let got = _answer_length(&prompts, "타이레놀", false);
    assert!(got.contains("whole drug"), "{got}");
    let mut no_whole = test_prompts();
    no_whole.length_whole_drug = String::new();
    assert!(_answer_length(&no_whole, "타이레놀", true).contains("one-drug overview"));
    assert!(_answer_length(&no_whole, "타이레놀", false).contains("long overview"));
}

#[test]
fn record_follow_up_ignores_drug_names() {
    // 회귀: 앵커 없는 is_match는 모든 낱말을 true로 봐 약 이름 질문에도
    // 기록 힌트를 이어붙였다. Python fullmatch처럼 낱말 전체가 맞아야 한다.
    use ufill::services::chat::record_follow_up_hints;
    let earlier = ["지금 먹는 약은 뭐야?".to_string()];
    assert!(record_follow_up_hints("타이레놀이랑 와파린 같이 먹어도 돼?", &earlier).is_empty());
    assert!(record_follow_up_hints("아스피린 부작용 있어?", &earlier).is_empty());
}

#[test]
fn food_words_drop_interaction_hint() {
    use ufill::services::chat::keyword_hints;
    assert_eq!(
        keyword_hints("같이 먹으면 안되는 음식있어?"),
        vec!["lookup_drug_label".to_string()]
    );
    assert_eq!(
        keyword_hints("같이 먹으면 안되는 약은?"),
        vec!["check_interactions".to_string()]
    );
}

#[test]
fn decide_rules_cover_repair_and_repeat() {
    use ufill::services::chat::{decide, rule_next};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let llm = ScriptMock::planning(vec![PlanSpec::Broken, PlanSpec::Broken]);
        let turns = vec![ChatTurn {
            role: "user".to_string(),
            content: "와파린 알려줘".to_string(),
        }];
        let (events, (action, _, _, by_rule)) = decide(
            &llm,
            &test_prompts(),
            &turns,
            &[],
            &[],
            "와파린 알려줘",
            None,
            "",
        )
        .await
        .unwrap();
        assert_eq!(action, "search_our_drugs");
        assert!(by_rule);
        assert_eq!(llm.plan_systems.lock().unwrap().len(), 2);
        let _ = events;
        assert_eq!(rule_next(&[], &[]), "search_our_drugs");
        assert_eq!(
            rule_next(&[], &["get_my_records".to_string()]),
            "get_my_records"
        );
    });
}

#[test]
fn ai_query_keeps_drug_names_only_and_thought_has_no_conclusion() {
    use ufill::services::chat::decide;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let llm = ScriptMock::planning(vec![
            PlanSpec::Full {
                thought:
                    "콜라와 타이레놀 상호작용 정보가 없습니다. 따라서 안전하다고 볼 수 있습니다."
                        .to_string(),
                action: "lookup_drug_label".to_string(),
                query: "콜라 타이레놀 상호작용".to_string(),
            },
            PlanSpec::Action("answer".to_string()),
        ]);
        let turns = vec![ChatTurn {
            role: "user".to_string(),
            content: "타이레놀 콜라랑 먹어도 돼?".to_string(),
        }];
        let (_, (action, query, thought, _)) = decide(
            &llm,
            &test_prompts(),
            &turns,
            &[],
            &[],
            "타이레놀 콜라랑 먹어도 돼?",
            None,
            "",
        )
        .await
        .unwrap();
        assert_eq!(action, "lookup_drug_label");
        assert!(
            query == "콜라 타이레놀" || query == "타이레놀 콜라랑 먹어도 돼?",
            "{query}"
        );
        assert_eq!(thought, "'식약처 약 설명서' 도구로 찾아볼게요");
    });
}

#[tokio::test]
async fn agent_answers_usage_question_with_guide_and_link() {
    let _mode = use_strict_rules();
    let llm = ScriptMock::planning(vec![PlanSpec::Action("search_our_drugs".to_string())]);
    llm.chat_queue
        .lock()
        .unwrap()
        .push_back("확인해 드릴게요.".to_string());
    let (_, body) = run_chat(&llm, &user_messages(&["어떻게 등록해?"]), &[], test_ctx()).await;
    assert_eq!(body.reply, "확인해 드릴게요.");
    assert!(body.tools_used.is_empty());
    assert!(body.steps.is_empty());
    assert!(llm.plan_systems.lock().unwrap().is_empty());
    assert_eq!(
        body.links
            .iter()
            .map(|l| l.page.as_str())
            .collect::<Vec<_>>(),
        vec!["medications"]
    );
}

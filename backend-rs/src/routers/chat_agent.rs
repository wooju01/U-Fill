//! AI 채팅 본체 HTTP 경로. Python `routers/chat.py`의 대화 3종 대응이다.
//!
//! - `GET /api/v1/chat/models`: 고를 수 있는 채팅 모델 목록 (기본값이 맨 앞).
//! - `POST /api/v1/chat`: 최종 답변만 한 번에 (대화 기록을 화면이 보냄, 저장하지 않음).
//! - `POST /api/v1/chat/stream`: `ChatEvent`를 한 줄에 하나씩 (NDJSON, 저장하지 않음).
//!
//! 사진·WS·작업·기록은 범위 밖(각 담당 파일)이다.
//! 실서비스(`Llm`·`Embedding`·저장소)와 에이전트 코어(`services::chat`) 사이는
//! 이 파일의 얇은 어댑터로만 잇는다. 동기 도구 특성 안에서 비동기 저장소를
//! 부를 때는 `Handle::block_on`을 쓴다 (`routers::deps`와 같은 방식).

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{
    Extension, Json, Router,
    body::{Body, Bytes},
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::{
    auth::AuthContext,
    config::Settings,
    errors::{AppError, RequestId},
    llm_server,
    prompts::{
        ChatPrompts, PromptRegistry, load_from_dir, model_defaults, symptom_search::rewrite_schema,
    },
    providers::{
        drug_label::{DrugLabel, DrugLabelProvider, LabelList, make_drug_label},
        embedding::{Embedding, make_embedding},
        llm::{ChatTurn, Llm, make_llm},
        rerank::{Rerank, make_reranker},
        web_search::{NameSuggestion, WebResult, WebSearch, WebSearchProvider, make_web_search},
    },
    rag::retriever::{MockRetriever, Retriever as RagRetriever, SqlRetriever},
    repositories::{
        care_visits::{
            CareVisitsRepository, InMemoryCareVisitsRepository, SqlCareVisitsRepository,
        },
        date_memos::{DateMemosRepository, InMemoryDateMemosRepository, SqlDateMemosRepository},
        medications::{
            InMemoryMedicationsRepository, MedicationsRepository, SqlMedicationsRepository,
        },
    },
    rules::interaction_rules::InteractionRule,
    schemas::{
        care_visits::CareVisit,
        chat::{ChatEvent, ChatMessage, ChatModelOption, ChatModels, ChatRequest, ChatResponse},
        chat_history::{
            ConversationDeleted, ConversationDetail, ConversationList, ConversationRenamed,
        },
        common::default_disclaimer,
        date_memos::DateMemo,
        drugs::{DrugDetail, DrugSummary},
        medications::Medication,
        search::SearchHit,
    },
    services::{
        chat::{ChatEmbedder, ChatLlm, chat, chat_events},
        chat_tools::{
            ToolContext,
            base::{
                ComboTaboos, DrugSource as ChatDrugSource, LabelStore as ChatLabelStore, PlanLlm,
                QuestionPlan, Retriever as ChatRetriever, SaveIngredients, SectionEmbedder,
                SectionReranker, WebSearch as ChatWebSearch, make_ingredient_saver,
            },
        },
        mock_clients::{DrugCatalog, MockDrugCatalog},
        mock_data,
    },
    state::AppState,
};

/// SQL 실패를 잠깐 담아 두는 자리. 동기 특성이라 `Result`로 못 돌려준다.
#[derive(Debug, Default)]
pub(crate) struct ErrorSlot {
    inner: Mutex<Option<AppError>>,
}

impl ErrorSlot {
    fn put(&self, err: AppError) {
        *self.inner.lock().expect("잠금 오류") = Some(err);
    }

    pub(crate) fn take(&self) -> Option<AppError> {
        self.inner.lock().expect("잠금 오류").take()
    }
}

/// 동기 도구 특성 안에서 비동기 저장소·API를 돌리는 손잡이.
/// 핸들러가 `spawn_blocking` 안에서 `Handle::block_on`으로 서비스 전체를
/// 몰고 있어, 여기서 다시 `block_on`하면 죽는다 (중첩 불가). 그래서 새 OS
/// 스레드에서 `block_on`한다 — 어느 스레드에서 불려도 된다.
#[derive(Debug, Clone)]
struct Blocker {
    handle: Handle,
}

impl Blocker {
    fn of(handle: &Handle) -> Self {
        Self {
            handle: handle.clone(),
        }
    }

    fn block_on<'a, F, T>(&'a self, fut: F) -> T
    where
        F: std::future::Future<Output = T> + Send + 'a,
        T: Send + 'a,
    {
        std::thread::scope(|s| {
            s.spawn(|| self.handle.block_on(fut))
                .join()
                .expect("작업 스레드")
        })
    }
}

/// 실서비스 `Llm`을 에이전트 코어 자리에 끼운다.
pub(crate) struct LlmChat<'a>(pub(crate) &'a Llm);

impl ChatLlm for LlmChat<'_> {
    async fn chat_json_stream(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
    ) -> Result<Vec<String>, AppError> {
        // mock은 JSON 강제 답이 없어 빈 조각 → 호출 쪽이 규칙 기반으로 정한다.
        match self.0 {
            Llm::Mock => Ok(Vec::new()),
            Llm::Live(inner) => inner.chat_json_stream(system, turns, schema, None).await,
        }
    }

    fn chat_stream_parts(
        &self,
        system: &str,
        turns: &[ChatTurn],
        think: bool,
    ) -> impl std::future::Future<Output = Result<Vec<(String, String)>, AppError>> + Send {
        self.0.chat_stream_parts(system, turns, think)
    }

    fn chat(
        &self,
        system: &str,
        turns: &[ChatTurn],
    ) -> impl std::future::Future<Output = Result<String, AppError>> + Send {
        self.0.chat(system, turns)
    }

    fn chat_json(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
    ) -> impl std::future::Future<Output = Result<Option<Value>, AppError>> + Send {
        self.0.chat_json(system, turns, schema, None)
    }

    async fn chat_json_stream_parts(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
        max_tokens: u32,
    ) -> Result<Vec<(String, String)>, AppError> {
        match self.0 {
            Llm::Mock => Ok(Vec::new()),
            Llm::Live(inner) => {
                inner
                    .chat_json_stream_parts(system, turns, schema, Some(max_tokens))
                    .await
            }
        }
    }
}

/// 실서비스 `Embedding`을 에이전트 코어 자리에 끼운다 (`f32` → `f64`).
pub(crate) struct EmbedChat<'a>(pub(crate) &'a Embedding);

impl ChatEmbedder for EmbedChat<'_> {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f64>>, AppError> {
        Ok(self
            .0
            .embed(texts)
            .await?
            .into_iter()
            .map(|v| v.into_iter().map(f64::from).collect())
            .collect())
    }
}

/// 도구용 우리 약 검색. mock이면 예시 목록, 아니면 SQL(약 검색 데이터).
/// 임베딩 없이 이름으로만 찾으므로 (동기 도구 특성) 벡터 자리는 쓰지 않는다.
struct RetrieverChat {
    mock: Option<MockRetriever>,
    sql: Option<SqlRetriever>,
    handle: Blocker,
}

impl ChatRetriever for RetrieverChat {
    fn search_by_name(&self, query: &str, kind: Option<&str>, top_k: usize) -> Vec<SearchHit> {
        if let Some(inner) = &self.mock {
            return self
                .handle
                .block_on(RagRetriever::search_by_name(inner, query, kind, top_k))
                .unwrap_or_default();
        }
        if let Some(inner) = &self.sql {
            return self
                .handle
                .block_on(RagRetriever::search_by_name(inner, query, kind, top_k))
                .unwrap_or_default();
        }
        Vec::new()
    }
}

/// 도구용 웹 보충 검색. `make_web_search` 결과를 그대로 쓴다 (동기라 바로 간다).
struct WebChat(WebSearch);

impl ChatWebSearch for WebChat {
    fn search(&self, query: &str, max_results: usize) -> Vec<WebResult> {
        self.0.search(query, max_results)
    }

    fn suggest(&self, query: &str, limit: usize) -> Vec<NameSuggestion> {
        self.0.suggest(query, limit)
    }
}

/// 도구용 식약처 약 설명서. 비동기 제공자를 `Handle`로 묶는다.
struct LabelChat {
    inner: DrugLabelProvider,
    handle: Blocker,
}

impl ChatLabelStore for LabelChat {
    fn lookup(&self, query: &str, max_results: usize, need: &[String]) -> LabelList {
        self.handle
            .block_on(self.inner.lookup(query, max_results, need))
    }

    fn find_by_efficacy(&self, term: &str, max_results: usize) -> Vec<DrugLabel> {
        self.handle
            .block_on(self.inner.find_by_efficacy(term, max_results as i64))
    }

    fn ingredients_of(&self, item_code: &str) -> Option<Vec<String>> {
        match &self.inner {
            DrugLabelProvider::Mock => None,
            DrugLabelProvider::Live(client) => {
                self.handle.block_on(client.ingredients_of(item_code))
            }
        }
    }
}

/// 질문 정리용 LLM (증상 C 방식). 비동기 제공자를 `Blocker`로 묶는다.
/// 기본 채팅 모델로 정리한다 (mock 여부는 `MOCK_LLM` 설정이 정한다).
struct LlmPlan {
    inner: Arc<Llm>,
    handle: Blocker,
}

impl PlanLlm for LlmPlan {
    fn chat_json_think(&self, system: &str, content: &str) -> Option<QuestionPlan> {
        let schema = rewrite_schema();
        let turns = vec![ChatTurn::user(content)];
        let value = self
            .handle
            .block_on(
                self.inner
                    .chat_json_think(system, &turns, &schema, 128, None),
            )
            .ok()??;
        QuestionPlan::from_value(&value)
    }
}

/// 찾을 말 임베딩 (증상 C 방식). `MOCK_EMBEDDING` 설정이 mock·실물을 정한다.
struct EmbedSec {
    inner: Arc<Embedding>,
    handle: Blocker,
}

impl SectionEmbedder for EmbedSec {
    fn embed(&self, word: &str) -> Option<Vec<f64>> {
        let vectors = self
            .handle
            .block_on(self.inner.embed(&[word.to_string()]))
            .ok()?;
        vectors
            .into_iter()
            .next()
            .map(|v| v.into_iter().map(f64::from).collect())
    }
}

/// 리랭커 (증상 C 방식). 임베딩과 같은 라우터라 `MOCK_EMBEDDING`을 따른다.
struct RerankSec {
    inner: Arc<Rerank>,
    handle: Blocker,
}

impl SectionReranker for RerankSec {
    fn rerank(&self, query: &str, docs: &[String]) -> Option<Vec<f32>> {
        self.handle.block_on(self.inner.rerank(query, docs)).ok()
    }
}

/// 도구용 우리 약 데이터 + mock 예시 DUR 규칙. `DrugCatalog`을 동기 자리에 끼운다.
struct DrugsChat {
    inner: DrugCatalog,
    /// 약 데이터가 mock일 때만 참 (실제 DB면 예시 DUR 규칙을 쓰지 않는다).
    mock: bool,
    handle: Blocker,
}

impl ChatDrugSource for DrugsChat {
    fn get_drug(&self, drug_id: i64) -> Option<DrugDetail> {
        self.handle.block_on(self.inner.get_drug(drug_id)).ok()?
    }

    fn search_drugs(&self, kind: &str, query: &str) -> Vec<DrugSummary> {
        self.handle
            .block_on(self.inner.search_drugs(kind, query))
            .unwrap_or_default()
    }

    fn get_dur_rules(&self) -> Vec<InteractionRule> {
        if self.mock {
            return mock_data::mock_dur_rules();
        }
        Vec::new()
    }

    fn names_containing(&self, kind: &str, part: &str, limit: usize) -> Vec<String> {
        self.handle
            .block_on(self.inner.names_containing(kind, part, limit as i64))
            .unwrap_or_default()
    }
}

/// 도구용 복약 목록. 메모리면 잠그고, SQL이면 `Handle`로 묶는다.
/// SQL 실패는 자리에 남기고 기본값을 돌려준다 (호출 쪽이 500으로 바꾼다).
enum MedsChat {
    Mock(Arc<Mutex<InMemoryMedicationsRepository>>),
    Sql(SqlMedicationsRepository, Blocker, Arc<ErrorSlot>),
}

impl MedsChat {
    fn sql<T: Default>(slot: &Arc<ErrorSlot>, result: Result<T, crate::db::RepoError>) -> T {
        match result {
            Ok(value) => value,
            Err(_) => {
                slot.put(AppError::internal());
                T::default()
            }
        }
    }
}

impl MedicationsRepository for MedsChat {
    fn list(&self, user_id: &str) -> Vec<Medication> {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").list(user_id),
            Self::Sql(repo, handle, slot) => Self::sql(slot, handle.block_on(repo.list(user_id))),
        }
    }

    fn add(&mut self, med: Medication) -> Medication {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").add(med),
            Self::Sql(repo, handle, slot) => match handle.block_on(repo.add(med.clone())) {
                Ok(saved) => saved,
                Err(_) => {
                    slot.put(AppError::internal());
                    med
                }
            },
        }
    }

    fn get(&self, user_id: &str, med_id: i64) -> Option<Medication> {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").get(user_id, med_id),
            Self::Sql(repo, handle, slot) => {
                Self::sql(slot, handle.block_on(repo.get(user_id, med_id)))
            }
        }
    }

    fn update(&mut self, med: Medication) -> Medication {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").update(med),
            Self::Sql(repo, handle, slot) => match handle.block_on(repo.update(med.clone())) {
                Ok(saved) => saved,
                Err(_) => {
                    slot.put(AppError::internal());
                    med
                }
            },
        }
    }

    fn delete(&mut self, user_id: &str, med_id: i64) -> bool {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").delete(user_id, med_id),
            Self::Sql(repo, handle, slot) => {
                Self::sql(slot, handle.block_on(repo.delete(user_id, med_id)))
            }
        }
    }

    fn delete_by_date(&mut self, user_id: &str, dispense_date: &str) -> i64 {
        match self {
            Self::Mock(inner) => inner
                .lock()
                .expect("잠금 오류")
                .delete_by_date(user_id, dispense_date),
            Self::Sql(repo, handle, slot) => Self::sql(
                slot,
                handle.block_on(repo.delete_by_date(user_id, dispense_date)),
            ),
        }
    }

    fn delete_all(&mut self, user_id: &str) -> i64 {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").delete_all(user_id),
            Self::Sql(repo, handle, slot) => {
                Self::sql(slot, handle.block_on(repo.delete_all(user_id)))
            }
        }
    }

    fn next_id(&self) -> i64 {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").next_id(),
            Self::Sql(repo, handle, slot) => Self::sql(slot, handle.block_on(repo.next_id())),
        }
    }
}

/// 도구용 진찰기록. 실패 자리는 복약 목록과 같다.
enum VisitsChat {
    Mock(Arc<Mutex<InMemoryCareVisitsRepository>>),
    Sql(SqlCareVisitsRepository, Blocker, Arc<ErrorSlot>),
}

impl CareVisitsRepository for VisitsChat {
    fn list(&self, user_id: &str) -> Vec<CareVisit> {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").list(user_id),
            Self::Sql(repo, handle, slot) => {
                MedsChat::sql(slot, handle.block_on(repo.list(user_id)))
            }
        }
    }

    fn add(&mut self, visit: CareVisit) -> CareVisit {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").add(visit),
            Self::Sql(repo, handle, slot) => match handle.block_on(repo.add(visit.clone())) {
                Ok(saved) => saved,
                Err(_) => {
                    slot.put(AppError::internal());
                    visit
                }
            },
        }
    }

    fn get(&self, user_id: &str, visit_id: i64) -> Option<CareVisit> {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").get(user_id, visit_id),
            Self::Sql(repo, handle, slot) => {
                MedsChat::sql(slot, handle.block_on(repo.get(user_id, visit_id)))
            }
        }
    }

    fn update(&mut self, visit: CareVisit) -> CareVisit {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").update(visit),
            Self::Sql(repo, handle, slot) => match handle.block_on(repo.update(visit.clone())) {
                Ok(saved) => saved,
                Err(_) => {
                    slot.put(AppError::internal());
                    visit
                }
            },
        }
    }

    fn delete(&mut self, user_id: &str, visit_id: i64) -> bool {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").delete(user_id, visit_id),
            Self::Sql(repo, handle, slot) => {
                MedsChat::sql(slot, handle.block_on(repo.delete(user_id, visit_id)))
            }
        }
    }

    fn delete_by_date(&mut self, user_id: &str, visit_date: &str) -> i64 {
        match self {
            Self::Mock(inner) => inner
                .lock()
                .expect("잠금 오류")
                .delete_by_date(user_id, visit_date),
            Self::Sql(repo, handle, slot) => MedsChat::sql(
                slot,
                handle.block_on(repo.delete_by_date(user_id, visit_date)),
            ),
        }
    }

    fn delete_all(&mut self, user_id: &str) -> i64 {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").delete_all(user_id),
            Self::Sql(repo, handle, slot) => {
                MedsChat::sql(slot, handle.block_on(repo.delete_all(user_id)))
            }
        }
    }

    fn next_id(&self) -> i64 {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").next_id(),
            Self::Sql(repo, handle, slot) => MedsChat::sql(slot, handle.block_on(repo.next_id())),
        }
    }
}

/// 도구용 일자메모. 실패 자리는 복약 목록과 같다.
enum MemosChat {
    Mock(Arc<Mutex<InMemoryDateMemosRepository>>),
    Sql(SqlDateMemosRepository, Blocker, Arc<ErrorSlot>),
}

impl DateMemosRepository for MemosChat {
    fn list(&self, user_id: &str) -> Vec<DateMemo> {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").list(user_id),
            Self::Sql(repo, handle, slot) => {
                MedsChat::sql(slot, handle.block_on(repo.list(user_id)))
            }
        }
    }

    fn get(&self, user_id: &str, memo_date: &str) -> Option<DateMemo> {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").get(user_id, memo_date),
            Self::Sql(repo, handle, slot) => {
                MedsChat::sql(slot, handle.block_on(repo.get(user_id, memo_date)))
            }
        }
    }

    fn upsert(&mut self, memo: DateMemo) -> DateMemo {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").upsert(memo),
            Self::Sql(repo, handle, slot) => match handle.block_on(repo.upsert(memo.clone())) {
                Ok(saved) => saved,
                Err(_) => {
                    slot.put(AppError::internal());
                    memo
                }
            },
        }
    }

    fn delete(&mut self, user_id: &str, memo_date: &str) -> bool {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").delete(user_id, memo_date),
            Self::Sql(repo, handle, slot) => {
                MedsChat::sql(slot, handle.block_on(repo.delete(user_id, memo_date)))
            }
        }
    }

    fn delete_all(&mut self, user_id: &str) -> i64 {
        match self {
            Self::Mock(inner) => inner.lock().expect("잠금 오류").delete_all(user_id),
            Self::Sql(repo, handle, slot) => {
                MedsChat::sql(slot, handle.block_on(repo.delete_all(user_id)))
            }
        }
    }
}

/// `models.jsonc` 경로. 환경 변수 `MODELS_JSONC`가 있으면 그것을 쓰고,
/// 없으면 작업 폴더에서 위로 찾는다 (서버는 저장소 맨 위, 테스트는 `backend-rs/`에서 돈다).
fn models_path() -> PathBuf {
    if let Ok(path) = std::env::var("MODELS_JSONC") {
        return PathBuf::from(path);
    }
    for candidate in ["models.jsonc", "../models.jsonc", "../../models.jsonc"] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return path;
        }
    }
    PathBuf::from("models.jsonc")
}

/// 프롬프트 묶음 + 기본 채팅 모델 이름 + 파일 순서 모델 목록.
/// 등록되지 않은 모델은 호출 쪽이 `PROMPTS_NOT_FOUND`로 실패한다
/// (파이썬 `chat_model_parts`와 같다). 목록 순서는 파일 순서 그대로 둔다
/// (`/models` 응답 순서를 파이썬과 맞추기 위해, `BTreeMap` 순서가 아님).
pub(crate) fn registry() -> Result<(PromptRegistry, String, Vec<String>), AppError> {
    use crate::prompts::load_packs;
    let path = models_path();
    let registry = load_from_dir(&path)?;
    let (chat_default, _) = model_defaults(&path)?;
    let mut order = Vec::new();
    for (name, pack) in load_packs(&path)? {
        let chat = pack.get("chat").and_then(|v| v.as_bool()).unwrap_or(true);
        if chat && registry.prompts_for(&name).is_ok() {
            order.push(name);
        }
    }
    Ok((registry, chat_default, order))
}

/// 요청에 모델을 고르면 그 모델의 AI 연결·프롬프트, 아니면 기본 모델.
/// 답한 모델 이름도 함께 돌려준다 (답의 `extra.model`에 남긴다).
/// 고른 모델이 등록되지 않으면 질문을 저장하기 전에 `MODEL_NOT_FOUND`(422)로
/// 거절한다. 기본 모델 자체가 없으면 `PROMPTS_NOT_FOUND`(500)다
/// (파이썬 `chat_model_parts`와 같다).
pub(crate) fn model_parts(
    settings: &Settings,
    model: Option<&str>,
    registry: &PromptRegistry,
    chat_default: &str,
) -> Result<(Llm, ChatPrompts, String), AppError> {
    if let Some(name) = model {
        let prompts = registry.prompts_for(name).map_err(|_| {
            AppError::new(
                "MODEL_NOT_FOUND",
                format!("고를 수 없는 채팅 모델이에요: {name}"),
                422,
            )
        })?;
        return Ok((
            make_llm(settings, Some(name)),
            prompts.clone(),
            name.to_string(),
        ));
    }
    Ok((
        make_llm(settings, None),
        registry.prompts_for(chat_default)?.clone(),
        chat_default.to_string(),
    ))
}

/// 도구가 쓸 저장소·프로바이더를 묶는다. 검색어·질문 벡터는 서비스가 채운다.
/// SQL 실패는 `slot`에 남기고 호출 쪽이 500으로 바꾼다.
/// 실제 DUR 병용금기는 mock DB이거나 DUR 키가 없으면 두지 않는다 (mock 규칙만 쓴다).
#[allow(clippy::too_many_arguments)]
pub(crate) fn ctx_factory(
    state: AppState,
    handle: Handle,
    user_id: String,
    slot: Arc<ErrorSlot>,
) -> impl Fn(String, Vec<f64>) -> ToolContext {
    let mock_db = state.settings.is_mock("drug_db");
    let use_mock_db = state.use_mock_db();
    let pool = state.pool.clone();
    let mem = state.mem.clone();
    let web_max_results = state.settings.web_search_max_results as usize;
    let retriever = Arc::new(RetrieverChat {
        mock: mock_db.then(|| MockRetriever::new(mock_data::mock_drugs())),
        sql: (!mock_db).then(|| SqlRetriever::new(pool.clone().expect("SQL 풀이 있어야 한다"))),
        handle: Blocker::of(&handle),
    });
    let web = Arc::new(WebChat(make_web_search(&state.settings, &handle)));
    let label = Arc::new(LabelChat {
        inner: make_drug_label(&state.settings),
        handle: Blocker::of(&handle),
    });
    let catalog = if mock_db {
        DrugCatalog::Mock(MockDrugCatalog::new())
    } else {
        DrugCatalog::Sql(crate::repositories::drugs::SqlDrugsRepository::new(
            pool.clone().expect("SQL 풀이 있어야 한다"),
        ))
    };
    let drugs: Arc<dyn ChatDrugSource> = Arc::new(DrugsChat {
        inner: catalog,
        mock: mock_db,
        handle: Blocker::of(&handle),
    });
    let meds: Arc<dyn MedicationsRepository + Send + Sync> = Arc::new(if use_mock_db {
        MedsChat::Mock(mem.medications.clone())
    } else {
        MedsChat::Sql(
            SqlMedicationsRepository::new(pool.clone().expect("SQL 풀이 있어야 한다")),
            Blocker::of(&handle),
            slot.clone(),
        )
    });
    let visits: Option<Arc<dyn CareVisitsRepository + Send + Sync>> =
        Some(Arc::new(if use_mock_db {
            VisitsChat::Mock(mem.care_visits.clone())
        } else {
            VisitsChat::Sql(
                SqlCareVisitsRepository::new(pool.clone().expect("SQL 풀이 있어야 한다")),
                Blocker::of(&handle),
                slot.clone(),
            )
        }));
    let memos: Option<Arc<dyn DateMemosRepository + Send + Sync>> =
        Some(Arc::new(if use_mock_db {
            MemosChat::Mock(mem.date_memos.clone())
        } else {
            MemosChat::Sql(
                SqlDateMemosRepository::new(pool.expect("SQL 풀이 있어야 한다")),
                Blocker::of(&handle),
                slot.clone(),
            )
        }));
    let combo: Option<ComboTaboos> = None;
    // 증상 카드 성분 저장: mock DB면 `None`, 실DB면 저장 경로 (Python `make_ingredient_saver`).
    let save: Option<SaveIngredients> = if mock_db {
        None
    } else {
        // `pool`은 아래 `memos`에서 옮기므로 `state`에서 다시 빌린다.
        make_ingredient_saver(state.pool.clone(), &handle)
    };
    let client = mock_db.then(|| drugs.clone());
    // 증상 C 방식 자리: 질문 정리는 기본 채팅 모델, 임베딩·리랭커는 같은 라우터.
    // mock·실물은 각자 `MOCK_LLM`·`MOCK_EMBEDDING` 설정이 정한다.
    let plan_llm: Arc<dyn PlanLlm> = Arc::new(LlmPlan {
        inner: Arc::new(make_llm(&state.settings, None)),
        handle: Blocker::of(&handle),
    });
    let section_embedder: Arc<dyn SectionEmbedder> = Arc::new(EmbedSec {
        inner: Arc::new(make_embedding(&state.settings)),
        handle: Blocker::of(&handle),
    });
    let section_reranker: Arc<dyn SectionReranker> = Arc::new(RerankSec {
        inner: Arc::new(make_reranker(&state.settings)),
        handle: Blocker::of(&handle),
    });
    move |search_text: String, query_vector: Vec<f64>| ToolContext {
        retriever: retriever.clone(),
        web: web.clone(),
        label: label.clone(),
        client: client.clone(),
        my_meds: meds.clone(),
        user_id: user_id.clone(),
        search_text,
        query_vector,
        question: String::new(),
        last_question: String::new(),
        top_k: 3,
        web_max_results,
        drugs: Some(drugs.clone()),
        found_labels: Arc::new(Mutex::new(Vec::new())),
        unsure: Arc::new(Mutex::new(Vec::new())),
        combo_taboos: combo.clone(),
        care_visits: visits.clone(),
        date_memos: memos.clone(),
        db_lock: Arc::new(Mutex::new(())),
        llm: Some(plan_llm.clone()),
        embedder: Some(section_embedder.clone()),
        reranker: Some(section_reranker.clone()),
        save_ingredients: save.clone(),
        question_plan: Arc::new(Mutex::new(None)),
        my_drugs: Arc::new(Mutex::new(Vec::new())),
    }
}

/// 본문이 JSON이 아님. 파이썬 Starlette 래퍼와 같은 모양이다.
/// `ctx.error` 글자는 파서마다 달라 한 글자까지는 맞지 않는다 (원장에 적음).
fn json_invalid(raw: &[u8]) -> Value {
    let error = serde_json::from_slice::<Value>(raw)
        .unwrap_err()
        .to_string();
    json!({
        "type": "json_invalid",
        "loc": ["body", 1],
        "msg": "JSON decode error",
        "input": {},
        "ctx": {"error": error},
    })
}

/// 사전·인스턴스가 아님. 본문·대화 항목 자리에 쓴다.
fn model_attributes_type(loc: Value, input: Value) -> Value {
    json!({
        "type": "model_attributes_type",
        "loc": loc,
        "msg": "Input should be a valid dictionary or object to extract fields from",
        "input": input,
    })
}

/// 목록이 김. Pydantic `too_long`과 같은 모양이다.
fn list_too_long(loc: Value, input: Value, max: usize, actual: usize) -> Value {
    json!({
        "type": "too_long",
        "loc": loc,
        "msg": format!("List should have at most {max} items after validation, not {actual}"),
        "input": input,
        "ctx": {"field_type": "List", "max_length": max, "actual_length": actual},
    })
}

/// 목록이 아님.
fn list_type(loc: Value, input: Value) -> Value {
    json!({
        "type": "list_type",
        "loc": loc,
        "msg": "Input should be a valid list",
        "input": input,
    })
}

/// 문자열이 아님.
fn string_type(loc: Value, input: Value) -> Value {
    json!({
        "type": "string_type",
        "loc": loc,
        "msg": "Input should be a valid string",
        "input": input,
    })
}

/// 값 오류 (마지막 말이 사용자 질문이 아님). 파이썬 필드 검사기와 같은 모양이다.
fn last_is_user_error(messages: &Value, message: &str) -> Value {
    json!({
        "type": "value_error",
        "loc": ["body", "messages"],
        "msg": format!("Value error, {message}"),
        "input": messages.clone(),
        "ctx": {"error": message},
    })
}

use crate::validate as v;

/// 필수값 없음. 위치에 숫자가 들어갈 수 있어 여기서 만든다.
fn missing_at(loc: Value, input: Value) -> Value {
    json!({"type": "missing", "loc": loc, "msg": "Field required", "input": input})
}

/// 리터럴 값 아님. 위치에 숫자가 들어갈 수 있어 여기서 만든다.
fn literal_at(loc: Value, input: Value) -> Value {
    json!({
        "type": "literal_error",
        "loc": loc,
        "msg": "Input should be 'user' or 'assistant'",
        "input": input,
        "ctx": {"expected": "'user' or 'assistant'"},
    })
}

/// 문자열 길이 오류 한 줄. 위치에 숫자가 들어갈 수 있어 여기서 만든다.
fn string_len_error(loc: &Value, input: &Value, min: usize, max: usize, len: usize) -> Value {
    if len < min {
        let unit = if min == 1 { "character" } else { "characters" };
        json!({
            "type": "string_too_short",
            "loc": loc,
            "msg": format!("String should have at least {min} {unit}"),
            "input": input,
            "ctx": {"min_length": min},
        })
    } else {
        let unit = if max == 1 { "character" } else { "characters" };
        json!({
            "type": "string_too_long",
            "loc": loc,
            "msg": format!("String should have at most {max} {unit}"),
            "input": input,
            "ctx": {"max_length": max},
        })
    }
}

/// 문자열 필드 하나. 없음·형식·길이 순서로 본 뒤 값을 돌려준다.
fn check_text_field(
    loc: &Value,
    input: &Value,
    min: usize,
    max: usize,
    details: &mut Vec<Value>,
) -> Option<String> {
    match input {
        Value::String(raw) => {
            let len = raw.chars().count();
            if len < min || len > max {
                details.push(string_len_error(loc, input, min, max, len));
                None
            } else {
                Some(raw.clone())
            }
        }
        _ => {
            details.push(string_type(loc.clone(), input.clone()));
            None
        }
    }
}

/// 대화 항목 하나를 검사한다. 역할·본문을 순서대로 본다 (파이썬과 같은 순서).
fn check_message(item: &Value, index: usize, details: &mut Vec<Value>) -> Option<ChatMessage> {
    let loc_item = json!(["body", "messages", index]);
    let obj = match item {
        Value::Object(_) => item,
        _ => {
            details.push(model_attributes_type(loc_item, item.clone()));
            return None;
        }
    };
    let mut ok = true;
    let role = match obj.get("role") {
        None => {
            details.push(missing_at(
                json!(["body", "messages", index, "role"]),
                item.clone(),
            ));
            ok = false;
            String::new()
        }
        Some(Value::String(role)) if role == "user" || role == "assistant" => role.clone(),
        Some(other) => {
            details.push(literal_at(
                json!(["body", "messages", index, "role"]),
                other.clone(),
            ));
            ok = false;
            String::new()
        }
    };
    let content = match obj.get("content") {
        None => {
            details.push(missing_at(
                json!(["body", "messages", index, "content"]),
                item.clone(),
            ));
            ok = false;
            String::new()
        }
        Some(value) => {
            match check_text_field(
                &json!(["body", "messages", index, "content"]),
                value,
                1,
                2000,
                details,
            ) {
                Some(text) => text,
                None => {
                    ok = false;
                    String::new()
                }
            }
        }
    };
    if ok {
        Some(ChatMessage { role, content })
    } else {
        None
    }
}

/// 요청 본문을 읽는다. 파이썬 Pydantic 검사와 같은 순서·같은 `details`로 422를 낸다.
/// 순서: `messages` → `drug_names` → `model`. 길이 초과 목록은 항목 검사를 건너뛴다.
fn parse_chat_request(raw: &[u8]) -> Result<ChatRequest, AppError> {
    if raw.is_empty() {
        return Err(AppError::validation(json!([{
            "type": "missing",
            "loc": ["body"],
            "msg": "Field required",
            "input": null,
        }])));
    }
    let body: Value = match serde_json::from_slice(raw) {
        Ok(value) => value,
        Err(_) => return Err(AppError::validation(json!([json_invalid(raw)]))),
    };
    if !body.is_object() {
        return Err(AppError::validation(json!([model_attributes_type(
            json!(["body"]),
            body
        )])));
    }
    let mut details: Vec<Value> = Vec::new();
    // 대화 목록.
    let mut messages: Vec<crate::schemas::chat::ChatMessage> = Vec::new();
    let mut messages_ok = false;
    match body.get("messages") {
        None => {
            details.push(v::missing(v::bloc("messages"), body.clone()));
        }
        Some(Value::Array(items)) => {
            if items.is_empty() {
                use crate::validate::list_too_short;
                details.push(list_too_short(
                    v::bloc("messages"),
                    Value::Array(vec![]),
                    1,
                    0,
                ));
            } else if items.len() > 20 {
                details.push(list_too_long(
                    json!(["body", "messages"]),
                    Value::Array(items.clone()),
                    20,
                    items.len(),
                ));
            } else {
                let mut all_ok = true;
                for (i, item) in items.iter().enumerate() {
                    if check_message(item, i, &mut details).is_none() {
                        all_ok = false;
                    }
                }
                if all_ok {
                    messages = items
                        .iter()
                        .map(|item| crate::schemas::chat::ChatMessage {
                            role: item
                                .get("role")
                                .and_then(|r| r.as_str())
                                .unwrap_or_default()
                                .to_string(),
                            content: item
                                .get("content")
                                .and_then(|c| c.as_str())
                                .unwrap_or_default()
                                .to_string(),
                        })
                        .collect();
                    messages_ok = true;
                }
            }
        }
        Some(other) => {
            details.push(list_type(json!(["body", "messages"]), other.clone()));
        }
    }
    if messages_ok && messages.last().map(|m| m.role.as_str()) != Some("user") {
        details.push(last_is_user_error(
            body.get("messages").unwrap(),
            "마지막 메시지는 사용자 질문이어야 합니다.",
        ));
    }
    // 이번 질문의 약 이름들.
    let mut drug_names: Vec<String> = Vec::new();
    match body.get("drug_names") {
        None => {}
        Some(Value::Null) => {
            details.push(list_type(json!(["body", "drug_names"]), Value::Null));
        }
        Some(Value::Array(items)) => {
            if items.len() > 20 {
                details.push(list_too_long(
                    json!(["body", "drug_names"]),
                    Value::Array(items.clone()),
                    20,
                    items.len(),
                ));
            } else {
                for (i, item) in items.iter().enumerate() {
                    if let Some(name) = check_text_field(
                        &json!(["body", "drug_names", i]),
                        item,
                        1,
                        60,
                        &mut details,
                    ) {
                        drug_names.push(name);
                    }
                }
            }
        }
        Some(other) => {
            details.push(list_type(json!(["body", "drug_names"]), other.clone()));
        }
    }
    // 답할 채팅 모델.
    let mut model: Option<String> = None;
    match body.get("model") {
        None | Some(Value::Null) => {}
        Some(value) => {
            if let Some(name) =
                check_text_field(&json!(["body", "model"]), value, 1, 60, &mut details)
            {
                model = Some(name);
            }
        }
    }
    if let Some(err) = crate::validate::invalid_if_any(details) {
        return Err(err);
    }
    Ok(ChatRequest {
        messages,
        drug_names,
        model,
    })
}

/// 채팅에서 고를 수 있는 모델: 프롬프트가 등록된(팀이 시험한) 모델.
/// 기본값(`models.jsonc`)이 맨 앞. llama 서버 설정에 없는 모델은 고를 수 없다.
/// llama 서버에 묻지 못하면(5초 안에 답이 없음) '모름'으로 보고 모두 고를 수 있게 둔다.
async fn get_models(State(state): State<AppState>) -> Result<Json<ChatModels>, AppError> {
    let (registry, default, order) = registry()?;
    let served: Option<HashSet<String>> = if state.settings.is_mock("llm") {
        None
    } else {
        llm_server::served_models(&state.settings.llm_base_url).await
    };
    // 기본값이 맨 앞, 나머지는 파일 순서 (파이썬 안정 정렬과 같다).
    let mut ids: Vec<&str> = order.iter().map(String::as_str).collect();
    ids.sort_by_key(|id| (*id != default.as_str()) as u8);
    let models: Vec<ChatModelOption> = ids
        .into_iter()
        .map(|id| {
            let prompts = registry.prompts_for(id).expect("목록에 있는 모델");
            ChatModelOption {
                id: id.to_string(),
                label: if prompts.label.is_empty() {
                    id.to_string()
                } else {
                    prompts.label.clone()
                },
                available: served.as_ref().is_none_or(|s| s.contains(id)),
            }
        })
        .collect();
    Ok(Json(ChatModels {
        disclaimer: default_disclaimer(),
        models,
        default,
    }))
}

/// 사건 한 줄. `null`은 빼고 JSON으로 굳힌다 (파이썬 NDJSON 줄과 같다).
fn event_line(event: &ChatEvent) -> Result<String, AppError> {
    let mut text = serde_json::to_string(&crate::services::chat_jobs::event_json(event))
        .map_err(|_| AppError::internal())?;
    text.push('\n');
    Ok(text)
}

/// 처리 중 오류 한 줄. 응답을 이미 보내기 시작해서 상태 코드로 알릴 수 없을 때
/// 표준 오류 형식을 마지막 줄에 담는다 (파이썬 `_error_line`과 같다).
fn error_line(err: &AppError, request_id: &str) -> String {
    use crate::schemas::common::ErrorResponse;
    let event = ChatEvent {
        event_type: "error".to_string(),
        message: err.message.clone(),
        step: None,
        text: None,
        response: None,
        error: Some(ErrorResponse {
            code: err.code.to_string(),
            message: err.message.clone(),
            status: err.status as i64,
            request_id: request_id.to_string(),
            details: err.details.clone(),
        }),
    };
    event_line(&event).unwrap_or_else(|_| "{\"type\":\"error\"}\n".to_string())
}

/// 최종 답변만 한 번에 (대화 기록을 화면이 보냄, 저장하지 않음).
async fn post_chat(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    body: Bytes,
) -> Result<Json<ChatResponse>, AppError> {
    let body = parse_chat_request(&body)?;
    // 사용자별 채팅 제한 (WS와 합산: 분당 6건·동시 1건).
    let uid = auth.user.id.to_string();
    state.rate_limiter.check_user("chat", &uid, 6)?;
    let _chat_slot = state.rate_limiter.begin_chat(&uid)?;
    let handle = Handle::current();
    let slot = Arc::new(ErrorSlot::default());
    let factory = ctx_factory(
        state.clone(),
        handle.clone(),
        auth.user.id.to_string(),
        slot.clone(),
    );
    let (registry, chat_default, _) = registry()?;
    let (llm, prompts, _) = model_parts(
        &state.settings,
        body.model.as_deref(),
        &registry,
        &chat_default,
    )?;
    let embedder = make_embedding(&state.settings);
    let outcome = tokio::task::spawn_blocking(move || {
        handle.block_on(chat(
            &EmbedChat(&embedder),
            &LlmChat(&llm),
            &prompts,
            factory,
            &body.messages,
            &body.drug_names,
        ))
    })
    .await
    .map_err(|_| AppError::internal())??;
    if let Some(err) = slot.take() {
        return Err(err);
    }
    Ok(Json(outcome))
}

/// `ChatEvent`를 한 줄에 하나씩 (NDJSON, 저장하지 않음).
/// 사건을 다 만든 뒤에 흘려보낸다 (파이썬은 만드는 대로 보내지만 줄 내용은 같다).
async fn post_chat_stream(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Extension(request_id): Extension<RequestId>,
    body: Bytes,
) -> Result<Response, AppError> {
    let body = parse_chat_request(&body)?;
    // 사용자별 채팅 제한 (WS와 합산: 분당 6건·동시 1건).
    let uid = auth.user.id.to_string();
    state.rate_limiter.check_user("chat", &uid, 6)?;
    let _chat_slot = state.rate_limiter.begin_chat(&uid)?;
    let handle = Handle::current();
    let slot = Arc::new(ErrorSlot::default());
    let factory = ctx_factory(
        state.clone(),
        handle.clone(),
        auth.user.id.to_string(),
        slot.clone(),
    );
    let (registry, chat_default, _) = registry()?;
    let (llm, prompts, _) = model_parts(
        &state.settings,
        body.model.as_deref(),
        &registry,
        &chat_default,
    )?;
    let embedder = make_embedding(&state.settings);
    let outcome = tokio::task::spawn_blocking(move || {
        handle.block_on(chat_events(
            &EmbedChat(&embedder),
            &LlmChat(&llm),
            &prompts,
            factory,
            &body.messages,
            &body.drug_names,
        ))
    })
    .await
    .map_err(|_| AppError::internal());
    // 만드는 중에 실패해도 상태 코드로 알릴 수 없어 마지막 줄에 표준 오류로 담는다.
    // SQL 실패 자리는 파이썬처럼 예상 못한 오류로 같은 줄에 담는다.
    let out = match outcome {
        Ok(Ok(events)) => {
            if let Some(err) = slot.take() {
                error_line(&err, &request_id.0)
            } else {
                let mut out = String::new();
                for event in &events {
                    out.push_str(&event_line(event)?);
                }
                out
            }
        }
        Ok(Err(err)) => error_line(&err, &request_id.0),
        Err(_) => error_line(&AppError::internal(), &request_id.0),
    };
    let stream = futures_util::stream::iter(vec![Ok::<String, std::io::Error>(out)]);
    Response::builder()
        .header(header::CACHE_CONTROL, "no-cache")
        .header("X-Accel-Buffering", "no")
        .header(header::CONTENT_TYPE, "application/x-ndjson")
        .body(Body::from_stream(stream))
        .map_err(|_| AppError::internal())
        .map(IntoResponse::into_response)
}

/// 채팅 본체 3종. 사진 경로는 `routers::chat`에 있다.
/// 모델 목록도 전역 로그인 확인(`main.py`) 안에 있어 로그인이 필요하다.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/chat/models", get(get_models))
        .route("/api/v1/chat", post(post_chat))
        .route("/api/v1/chat/stream", post(post_chat_stream))
        .route("/api/v1/chat/conversations", get(list_conversations))
        .route(
            "/api/v1/chat/conversations/{conversation_id}",
            get(get_conversation)
                .patch(rename_conversation)
                .delete(delete_conversation),
        )
}

/// 대화 목록. 각 방이 지금 답을 만드는 중인지·사진을 분석하는 중인지 함께 둔다.
async fn list_conversations(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
) -> Result<Json<ConversationList>, AppError> {
    let history = super::chat_ws::history_of(&state);
    let items = history
        .list_conversations(auth.user.id, crate::repositories::chat_history::LIST_LIMIT)
        .await?;
    let jobs = &state.chat_jobs;
    let items = items
        .into_iter()
        .map(|mut c| {
            c.answering = jobs.running_in(c.id).is_some();
            c.waiting = jobs.photo_in(c.id);
            c
        })
        .collect();
    Ok(Json(ConversationList {
        disclaimer: default_disclaimer(),
        items,
    }))
}

/// 대화방 하나. 남의 대화방이거나 없으면 404다.
async fn get_conversation(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(conversation_id): Path<i64>,
) -> Result<Json<ConversationDetail>, AppError> {
    let history = super::chat_ws::history_of(&state);
    let Some(conversation) = history
        .get_conversation(auth.user.id, conversation_id)
        .await?
    else {
        return Err(AppError::not_found_msg("대화를 찾을 수 없어요."));
    };
    let messages = history.list_messages(conversation.id).await?;
    Ok(Json(ConversationDetail {
        disclaimer: default_disclaimer(),
        conversation,
        messages,
    }))
}

/// 대화 삭제. 없으면 404다.
async fn delete_conversation(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(conversation_id): Path<i64>,
) -> Result<Json<ConversationDeleted>, AppError> {
    let history = super::chat_ws::history_of(&state);
    if !history
        .delete_conversation(auth.user.id, conversation_id)
        .await?
    {
        return Err(AppError::not_found_msg("대화를 찾을 수 없어요."));
    }
    Ok(Json(ConversationDeleted {
        disclaimer: default_disclaimer(),
        id: conversation_id,
    }))
}

/// 정리한 제목. 앞뒤 공백·줄바꿈을 한 칸으로 모은다 (파이썬 `clean_title`과 같다).
fn clean_title(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 제목 변경. 앞뒤가 비거나 100자가 넘으면 422다.
async fn rename_conversation(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(conversation_id): Path<i64>,
    body: Bytes,
) -> Result<Json<ConversationRenamed>, AppError> {
    let title = parse_rename(&body)?;
    let history = super::chat_ws::history_of(&state);
    let Some(conversation) = history
        .rename_conversation(auth.user.id, conversation_id, &title)
        .await?
    else {
        return Err(AppError::not_found_msg("대화를 찾을 수 없어요."));
    };
    Ok(Json(ConversationRenamed {
        disclaimer: default_disclaimer(),
        conversation,
    }))
}

/// 제목 변경 본문. 파이썬 Pydantic 검사와 같은 순서·같은 `details`로 422를 낸다.
fn parse_rename(raw: &[u8]) -> Result<String, AppError> {
    if raw.is_empty() {
        return Err(AppError::validation(json!([{
            "type": "missing",
            "loc": ["body"],
            "msg": "Field required",
            "input": null,
        }])));
    }
    let body: Value = match serde_json::from_slice(raw) {
        Ok(value) => value,
        Err(_) => {
            return Err(AppError::validation(json!([{
                "type": "json_invalid",
                "loc": ["body", 1],
                "msg": "JSON decode error",
                "input": {},
                "ctx": {"error": serde_json::from_slice::<Value>(raw).unwrap_err().to_string()},
            }])));
        }
    };
    if !body.is_object() {
        return Err(AppError::validation(json!([{
            "type": "model_attributes_type",
            "loc": ["body"],
            "msg": "Input should be a valid dictionary or object to extract fields from",
            "input": body,
        }])));
    }
    let title = match body.get("title") {
        None => {
            return Err(AppError::validation(json!([{
                "type": "missing",
                "loc": ["body", "title"],
                "msg": "Field required",
                "input": body,
            }])));
        }
        Some(Value::String(raw)) => raw.clone(),
        Some(other) => {
            return Err(AppError::validation(json!([{
                "type": "string_type",
                "loc": ["body", "title"],
                "msg": "Input should be a valid string",
                "input": other,
            }])));
        }
    };
    // Pydantic `max_length`가 정리보다 먼저다 (긴 입력은 정리해도 200자를 넘을 수 있음).
    if title.chars().count() > 200 {
        return Err(AppError::validation(json!([{
            "type": "string_too_long",
            "loc": ["body", "title"],
            "msg": "String should have at most 200 characters",
            "input": title,
            "ctx": {"max_length": 200},
        }])));
    }
    let title = clean_title(&title);
    if title.is_empty() {
        return Err(AppError::validation(json!([{
            "type": "value_error",
            "loc": ["body", "title"],
            "msg": "Value error, 제목을 입력해 주세요.",
            "input": body.get("title").cloned().unwrap_or(Value::Null),
            "ctx": {"error": "제목을 입력해 주세요."},
        }])));
    }
    if title.chars().count() > 100 {
        return Err(AppError::validation(json!([{
            "type": "value_error",
            "loc": ["body", "title"],
            "msg": "Value error, 제목은 100자까지 쓸 수 있어요.",
            "input": body.get("title").cloned().unwrap_or(Value::Null),
            "ctx": {"error": "제목은 100자까지 쓸 수 있어요."},
        }])));
    }
    Ok(title)
}

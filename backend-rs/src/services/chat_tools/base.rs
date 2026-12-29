//! 도구가 받는 것(ToolContext)과 돌려주는 것(ToolResult), 도구 이름 상수.
//!
//! Python `services/chat_tools/base.py`의 대응이다.
//!
//! 달라진 점:
//! - `retriever`·`web`·`label`·`client` 자리는 새 동기 트레이트
//!   (`Retriever`·`WebSearch`·`LabelStore`·`DrugSource`)를 쓴다. 기존 Rust 쪽
//!   (`rag::retriever::Retriever`·`providers::web_search::WebSearchProvider`·
//!   `providers::drug_label::DrugLabelProvider`)은 비동기라 도구에서 바로 못 쓰고,
//!   호출 쪽을 파이썬 의미(동기 호출)에 맞췄다. 실제 배선(8단계 채팅 흐름)이
//!   끊어 받아 적응시키는 자리는 여기다.
//! - `my_meds`·`care_visits`·`date_memos`는 기존 동기 저장소 트레이트를 그대로 쓴다.
//! - 파이썬처럼 `retriever`·`web`·`label`·`my_meds`는 반드시 든다
//!   (파이썬도 위치 인자라 생략 불가 — 테스트가 `None`을 넣던 자리는 비어 있는
//!   척하는 가짜를 넣는다). `drugs`·`client`·`care_visits`·`date_memos`·
//!   `combo_taboos`만 `Option`이다.
//! - `found_labels`·`unsure`는 파이썬처럼 여러 도구가 같은 목록을 함께 쓰게
//!   `Arc<Mutex<…>>`로 받았다. `db_lock`도 `Arc<Mutex<()>>`다.
//! - `LOOSE_RULES`는 전역 `Mutex<bool>` + `set_loose_rules`로 바꿨다
//!   (파이썬은 모듈 상수 직접 대입, 테스트가 모드별로 바꾼다).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use regex::Regex;
use tracing::{info, warn};

use crate::providers::drug_label::{DrugLabel, LabelList};
use crate::providers::web_search::{NameSuggestion, WebResult, keywords, raw_word};
use crate::repositories::care_visits::CareVisitsRepository;
use crate::repositories::date_memos::DateMemosRepository;
use crate::repositories::drugs::{compact_name, has_inserted_letters};
use crate::repositories::medications::MedicationsRepository;
use crate::rules::interaction_rules::InteractionRule;
use crate::schemas::chat::{ChatSource, LabelSource, RecordSource, WebSource};
use crate::schemas::drugs::{DrugDetail, DrugSummary};
use crate::schemas::search::SearchHit;

// 채팅 기본 방식. AI가 판단하고 코드는 돕는다. 도구 고르기 안전망은 'AI 형식 오류'와
// '같은 검색·확인 반복'만 남기고, 나머지는 AI가 고른 대로 따른다. `False`면 예전
// 규칙 모드(되돌리기용). 파이썬 `LOOSE_RULES = True`와 같다.
static LOOSE_RULES: LazyLock<Mutex<bool>> = LazyLock::new(|| Mutex::new(true));

/// 실험 스위치를 부를 때마다 읽는다.
pub fn loose_rules() -> bool {
    *LOOSE_RULES.lock().expect("잠금 오류")
}

/// 테스트가 모드별로 바꾸는 자리 (파이썬의 모듈 상수 직접 대입과 같다).
pub fn set_loose_rules(value: bool) {
    *LOOSE_RULES.lock().expect("잠금 오류") = value;
}

/// 제품명 일치 검색 (임베딩 없이). 파이썬 `Retriever.search_by_name`과 같다.
pub trait Retriever: Send + Sync {
    fn search_by_name(&self, query: &str, kind: Option<&str>, top_k: usize) -> Vec<SearchHit>;

    /// 항목 조각 의미 검색 (증상 C 방식). 질문 벡터·항목(효능·부작용…)·개수·
    /// 일반의약품만·효능에 있어야 할 낱말들. 파이썬 `Retriever.search_section`과
    /// 같다. 지원하지 않으면 빈 목록 (기본 구현 — 예전 가짜가 그대로 돈다).
    fn search_section(
        &self,
        vector: &[f64],
        section: &str,
        limit: usize,
        otc_only: bool,
        efficacy_words: &[String],
    ) -> Vec<SearchHit> {
        let _ = (vector, section, limit, otc_only, efficacy_words);
        Vec::new()
    }
}

/// 웹 보충 검색. 파이썬 `WebSearchProvider.search`와 같다.
pub trait WebSearch: Send + Sync {
    fn search(&self, query: &str, max_results: usize) -> Vec<WebResult>;

    /// 질문의 약 이름이 오타일 때 비슷한 실제 약 이름. 지원하지 않거나 없으면 빈 목록.
    fn suggest(&self, query: &str, limit: usize) -> Vec<NameSuggestion> {
        let _ = (query, limit);
        Vec::new()
    }
}

/// 식약처 약 설명서. 파이썬 `DrugLabelProvider`와 같다.
pub trait LabelStore: Send + Sync {
    /// 질문에서 약 이름을 뽑아 찾는다. 실패하거나 없으면 빈 목록 + 실패 표시.
    /// `need`는 답에 필요한 항목('부작용' 등).
    fn lookup(&self, query: &str, max_results: usize, need: &[String]) -> LabelList;

    /// 효능 문장에 `term`이 들어간 약. 지원하지 않거나 실패하면 빈 목록.
    fn find_by_efficacy(&self, term: &str, max_results: usize) -> Vec<DrugLabel>;

    /// 품목기준코드의 주성분 이름들 (증상 카드 빈 성분 채우기).
    /// 파이썬 `DrugLabelProvider.ingredients_of`와 같다. 지원하지 않으면 `None`
    /// (기본 구현 — 카드에 '확인하지 못함'으로 쓴다).
    fn ingredients_of(&self, item_code: &str) -> Option<Vec<String>> {
        let _ = item_code;
        None
    }
}

/// 증상 C 방식의 질문 정리 (AI가 정한 종류·찾을 낱말·제형·약 종류).
/// 파이썬 `services/chat_tools/symptom.py::_Plan`과 같다.
#[derive(Debug, Clone, Default)]
pub struct QuestionPlan {
    /// `symptom`·`side_effect`·`caution`·`interaction`·`food`·`emergency`·
    /// `previous`·`drug`·`none` 중 하나.
    pub kind: String,
    /// 찾을 낱말 (없으면 빈 글 — 약 종류를 통째로 물을 때).
    pub keywords: String,
    /// `바르는`·`어린이` 또는 빈 글.
    pub form: String,
    /// 약 종류가 쓰이는 증상 ('콧물약' → 콧물). 없으면 빈 글.
    pub drug_type: String,
}

impl QuestionPlan {
    /// AI 질문 정리 JSON을 읽는다. 종류가 틀리면 `None`.
    /// 파이썬 `_ask_plan`의 형식 검사가 여기 있다.
    pub fn from_value(value: &serde_json::Value) -> Option<Self> {
        let kind = value.get("kind")?.as_str()?.to_string();
        if !matches!(
            kind.as_str(),
            "symptom"
                | "side_effect"
                | "caution"
                | "interaction"
                | "food"
                | "emergency"
                | "previous"
                | "drug"
                | "none"
        ) {
            return None;
        }
        let plain = |key: &str| {
            value
                .get(key)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        Some(Self {
            kind,
            keywords: plain("keywords"),
            form: plain("form"),
            drug_type: plain("drug_type"),
        })
    }
}

/// 질문 정리 LLM (증상 C 방식). 도구 안에서 동기 호출이라 비동기 제공자를
/// 묶은 자리를 받는다. 파이썬 `LLMProvider.chat_json_think` 중 질문 정리에
/// 쓰는 부분과 같다 (지시·질문만 넘기고 종류·낱말·제형·약 종류를 돌려받는다).
pub trait PlanLlm: Send + Sync {
    /// 질문 정리를 한다. 지원하지 않거나 형식이 틀리면 `None` (예전 방식으로).
    fn chat_json_think(&self, system: &str, content: &str) -> Option<QuestionPlan>;
}

/// 항목 조각 임베딩 (증상 C 방식). 파이썬 `EmbeddingProvider.embed` 중
/// 찾을 말 하나를 벡터로 바꾸는 부분과 같다.
pub trait SectionEmbedder: Send + Sync {
    /// 찾을 말을 벡터로. 실패하면 `None` (예전 방식으로).
    fn embed(&self, word: &str) -> Option<Vec<f64>>;
}

/// 리랭커 (증상 C 방식). 파이썬 `Reranker.rerank`와 같다.
pub trait SectionReranker: Send + Sync {
    /// 질문에 맞는 순서대로 점수. 실패하면 `None` (예전 방식으로).
    fn rerank(&self, query: &str, docs: &[String]) -> Option<Vec<f32>>;
}

/// 식약처에서 받은 성분을 품목기준코드로 DB에 저장 (따로 연 DB 세션).
/// 파이썬 `tool_context_factory`의 `save_ingredients`와 같다. mock DB면 `None`.
pub type SaveIngredients = Arc<dyn Fn(String, Vec<String>) + Send + Sync>;

/// 채팅 증상 카드가 식약처에서 받은 성분을 저장하는 함수 (품목기준코드, 성분).
/// 답 작업의 세션과 따로 두어, 답이 끝난 뒤 늦게 도착한 조회도 저장할 수 있다.
/// mock DB면 `None`. Python `dependencies.make_ingredient_saver`와 같다.
pub fn make_ingredient_saver(
    pool: Option<sqlx::PgPool>,
    handle: &tokio::runtime::Handle,
) -> Option<SaveIngredients> {
    let pool = pool?;
    let repo = crate::repositories::drugs::SqlDrugsRepository::new(pool);
    let handle = handle.clone();
    Some(Arc::new(move |code: String, names: Vec<String>| {
        // `Blocker` 자리: 동기 도구에서 새 OS 스레드로 `block_on`한다.
        let saved = std::thread::scope(|s| {
            s.spawn(|| handle.block_on(repo.set_ingredients_by_code(&code, &names)))
                .join()
        });
        match saved {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) => {
                info!("증상 카드 성분: 아직 저장되지 않은 약이라 성분을 넣지 못함")
            }
            Ok(Err(err)) => warn!("증상 카드 성분 저장 실패: {err}"),
            Err(_) => warn!("증상 카드 성분 저장 실패: 저장 스레드 실패"),
        }
    }))
}

/// 우리 약 데이터 + mock 예시 DUR 규칙 제공자. 파이썬 `DrugsRepository`와
/// `PublicDataClient`가 겹치는 자리(`get_drug`·`search_drugs` + `get_dur_rules`)다.
pub trait DrugSource: Send + Sync {
    fn get_drug(&self, drug_id: i64) -> Option<DrugDetail>;
    fn search_drugs(&self, kind: &str, query: &str) -> Vec<DrugSummary>;
    /// DUR 병용금기·효능군중복 예시 규칙. 실제 데이터면 빈 목록이다.
    fn get_dur_rules(&self) -> Vec<InteractionRule> {
        Vec::new()
    }
    /// 제품명에 글자가 그대로 들어 있는 약 이름 (오타 교정용). 지원하지 않으면 빈 목록.
    fn names_containing(&self, kind: &str, part: &str, limit: usize) -> Vec<String> {
        let _ = (kind, part, limit);
        Vec::new()
    }

    /// 약 번호의 성분을 DB에 저장 (증상 카드가 식약처에서 받아 채운 성분).
    /// 파이썬 `DrugsRepository.set_ingredients`와 같다. 지원하지 않으면 무시
    /// (기본 구현 — 저장소 쪽이 붙일 때까지 늦은 조회 저장은 버린다).
    fn set_ingredients(&self, drug_id: i64, names: Vec<String>) {
        let _ = (drug_id, names);
    }
}

/// 실제 DUR 병용금기 조회 (약 번호, 품목기준코드) → (상대 성분별 묶음, 전체 건수,
/// 일부만인지). 조회 실패는 `None` (파이썬은 예외를 잡아 빈 목록으로 둔다).
/// 상세 화면과 같은 함수: DB에 저장된 게 있으면 DB, 없으면 DUR API를 불러 저장한다.
pub type ComboTaboos = Arc<dyn Fn(i64, &str) -> Option<(Vec<ComboTaboo>, i64, bool)> + Send + Sync>;

/// DUR 병용금기 한 줄 (상대 성분·제품·사유). `rules::interaction_rules::Taboo`와 같다.
pub type ComboTaboo = crate::rules::interaction_rules::Taboo;

/// 도구 실행에 필요한 것. 질문 벡터는 미리 한 번만 만든다 (모델 교체 줄이기).
#[derive(Clone)]
pub struct ToolContext {
    pub retriever: Arc<dyn Retriever>,
    pub web: Arc<dyn WebSearch>,
    pub label: Arc<dyn LabelStore>,
    /// mock 예시 DUR 규칙 제공자. 약 데이터가 mock일 때만 있고, 실제 DB면 `None`
    /// (실제 병용금기는 `combo_taboos`).
    pub client: Option<Arc<dyn DrugSource>>,
    pub my_meds: Arc<dyn MedicationsRepository + Send + Sync>,
    /// 로그인한 사용자 id. 비어 있으면 로그인하지 않음 → 내 약 목록 없음.
    pub user_id: String,
    /// 이번 도구 호출의 검색어 (AI가 고른 약 이름, 없으면 최근 질문들).
    pub search_text: String,
    pub query_vector: Vec<f64>,
    /// 최근 사용자 질문들 그대로. 무엇을 물었는지(부작용·내 약 등) 판단할 때 쓴다.
    pub question: String,
    /// 마지막 질문 하나. 약 설명서에서 어느 항목(효능·부작용 등)을 넘길지 정할 때 쓴다.
    /// (최근 질문을 합치면 앞 질문 '탁센 뭐야?'의 '뭐야' 때문에 다음 약도 효능만 넘어간다.)
    pub last_question: String,
    pub top_k: usize,
    pub web_max_results: usize,
    /// 우리 약 데이터의 약 상세. 비우면 `client`를 쓴다 (mock은 둘이 같음).
    pub drugs: Option<Arc<dyn DrugSource>>,
    /// 식약처에서 찾은 설명서를 모아 둔다. 여러 약을 동시에 찾을 때도 같은 목록을
    /// 함께 쓴다 (`append`만 하므로 스레드끼리 섞여도 된다).
    pub found_labels: Arc<Mutex<Vec<DrugLabel>>>,
    /// 질문한 이름과 비슷하지만 그 약이라고 단정할 수 없는 약: (질문 낱말, 제품명).
    /// 답하지 않고 '혹시 이 약?'으로만 묻는다.
    pub unsure: Arc<Mutex<Vec<(String, String)>>>,
    /// 실제 DUR 병용금기 조회. 비우면 mock 규칙만 쓴다.
    pub combo_taboos: Option<ComboTaboos>,
    /// 내 정보의 진찰기록·일자메모 (날짜별 내 기록 조회용). 없으면 약 목록만 쓴다.
    pub care_visits: Option<Arc<dyn CareVisitsRepository + Send + Sync>>,
    pub date_memos: Option<Arc<dyn DateMemosRepository + Send + Sync>>,
    /// 우리 DB를 쓰는 도구는 이 잠금 안에서 하나씩 돈다 (`run_tool`).
    pub db_lock: Arc<Mutex<()>>,
    // 증상으로 약 찾기의 C 방식(AI가 질문 정리 → 우리 DB 그 항목에서 찾기 →
    // 리랭커). 하나라도 없으면 예전 방식(e약은요)만.
    pub llm: Option<Arc<dyn PlanLlm>>,
    pub embedder: Option<Arc<dyn SectionEmbedder>>,
    pub reranker: Option<Arc<dyn SectionReranker>>,
    /// 식약처에서 받은 성분을 품목기준코드로 DB에 저장 (따로 연 DB 세션 —
    /// 답이 끝난 뒤 늦게 온 조회도 저장할 수 있게). 비우면(mock DB·테스트)
    /// 늦은 조회는 버린다.
    pub save_ingredients: Option<SaveIngredients>,
    /// C 방식 질문 정리 결과를 한 질문 안에서 다시 쓰려고 담아 둔다
    /// (계획 앞에서 한 번 정리하면 도구가 다시 묻지 않음).
    pub question_plan: Arc<Mutex<Option<QuestionPlan>>>,
    /// 이번 질문에 '내 약·내 기록'이 보여 준 약: (이름, 우리 약 번호 또는 없음).
    /// 비어 있으면 내 약 도구를 부르지 않음. 있으면 증상 도구는 우리 약 데이터
    /// 전체가 아니라 이 약들의 설명서에서만 찾는다.
    pub my_drugs: Arc<Mutex<Vec<(String, Option<i64>)>>>,
}

impl ToolContext {
    /// 우리 약 데이터 저장소 (`drugs`가 없으면 `client`).
    pub fn drug_repo(&self) -> Option<Arc<dyn DrugSource>> {
        self.drugs.clone().or_else(|| self.client.clone())
    }

    /// 무엇을 물었는지 볼 때 쓰는 질문 전체.
    pub fn asked(&self) -> String {
        if self.question.is_empty() {
            self.search_text.clone()
        } else {
            self.question.clone()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ToolResult {
    /// AI에게 넘길 도구 결과 글. 비어 있으면 근거 없음.
    pub observation: String,
    pub sources: Vec<ChatSource>,
    pub label_sources: Vec<LabelSource>,
    pub web_sources: Vec<WebSource>,
    pub record_sources: Vec<RecordSource>,
    /// 찾은 약이 전문의약품인지 (식약처 허가정보).
    pub prescription: bool,
    /// 병용 규칙이 찾은 경고: ((약마다 이름 후보들), 사용자에게 보여 줄 경고 문장).
    /// AI가 빠뜨려도 답에 넣는다.
    pub warnings: Vec<(Vec<Vec<String>>, String)>,
    /// 증상으로 약 찾기: 답 아래에 규칙이 붙일 근거(효능 원문 목록)와 찾은 약 이름
    /// (AI 답에서 목록 밖의 약을 거른다).
    pub appendix: String,
    pub drug_names: Option<Vec<String>>,
    /// 내 약·내 기록: 답 아래에 붙인 약 목록(`appendix`)의 약 이름.
    pub record_names: Vec<String>,
    /// 허가가 끝난 약 안내 문장 (규칙이 답 맨 앞에 붙인다. AI에게는 넘기지 않는다).
    pub notices: Vec<String>,
    /// 식약처가 제때 답하지 않아 없는 약인지 알 수 없음.
    pub lookup_failed: bool,
    /// 증상 도구가 효능이 아닌 항목(부작용·주의사항·상호작용) 글에서 찾았으면
    /// 그 항목 이름 — 답 지시를 그 항목 전용으로 바꾼다.
    pub symptom_section: String,
    /// 증상(효능) 질문의 약별 카드 ((약 이름, 카드 글), …) — 답을 약마다 따로
    /// 쓸 때 그 약 카드만 AI에게 준다.
    pub symptom_cards: Vec<(String, String)>,
    /// 약 종류의 부작용을 물었을 때('감기약 부작용이 뭐야') 그 약 종류 낱말 —
    /// 약마다 쓰는 답 지시에 '증상이 아니라 부작용 질문'을 붙인다.
    pub symptom_focus: String,
}

impl ToolResult {
    /// 결과 글 하나로 만든다.
    pub fn new(observation: impl Into<String>) -> Self {
        Self {
            observation: observation.into(),
            ..Default::default()
        }
    }

    pub fn from_web(&self) -> bool {
        !self.web_sources.is_empty()
    }
}

/// 동물을 말했을 때만 동물용 약을 찾는다. `rules::chat_guard`와 같은 목록이다.
pub use crate::rules::chat_guard::audience::ANIMAL_WORDS as _ANIMAL_WORDS;

// 이름 뒤에 이것만 붙으면 같은 약으로 본다: 염·수화물 표기 + 방출·코팅 표기 + 제형
// ('타이레놀' → 타이레놀정, '탁센' → 탁센연질캡슐).
static _SAME_REST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "^(?:[가-힣]{1,5}산염|염산염|나트륨|칼륨|칼슘|마그네슘|[가-힣]?수화물|무수물)*\
         (?:연질|경질|장용|서방|속방|지속|구강붕해|구강|속붕|츄어블|필름코팅|코팅|건조|현탁|내복|외용|점안|점비|주사|\
         이알|에스알|씨알|엑스알|엑스엘|오디티|오디|er|sr|cr|xr|xl|odt|od)*\
         (?:정제|정|캡슐제|캡슐|캅셀|시럽|세립|과립|산|액|현탁액|연고|크림|겔|로션|패치|패취|플라스타|플라스터|주|필름|츄정|환)?$",
    )
    .expect("고정 정규식")
});
/// Python `(?:정|캡슐|시럽|과립|액)(?=\d|$)`와 같다. `regex`는 전방탐색을 못 써서
/// '뒤에 숫자·끝' 자리는 직접 확인하고, 돌려주는 것은 제형 글자만이다.
fn _form_end(word: &str) -> Option<String> {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("(정|캡슐|시럽|과립|액)").expect("고정 정규식"));
    RE.find_iter(word).find_map(|m| {
        let rest = &word[m.end()..];
        if rest.is_empty() || rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            Some(m.as_str().to_string())
        } else {
            None
        }
    })
}
static _DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new("\\d").expect("고정 정규식"));
static _PAREN_INNER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("\\(([^)]*)\\)").expect("고정 정규식"));

fn _squeeze(name: &str) -> String {
    static SQUEEZE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("[\\s\\-·]+").expect("고정 정규식"));
    SQUEEZE.replace_all(name, "").to_lowercase()
}

/// 질문에 적은 이름과 비슷하지만 그 약이라고 단정할 수 없는 제품이면 그 질문 낱말.
/// 질문한 약이 맞으면 `None`.
///
/// '알비스'·'알비스정'이라고 물었을 때 '알비스톨정'은 이름에 다른 글자가 더 있는
/// 다른 약이다 (사용자 결정: 확정해서 답하지 않는다). 질문 낱말 뒤에 제형·함량·염만
/// 붙었거나, 성분 이름으로 물었으면 질문한 약으로 본다. AI가 적은 검색어는 믿지
/// 않고 질문만 본다.
pub fn unsure_word(ctx: &ToolContext, product: &str, ingredients: &[String]) -> Option<String> {
    let asked = ctx.asked();
    let texts = [ctx.last_question.as_str(), asked.as_str()];
    let mut words: Vec<String> = Vec::new();
    for t in &texts {
        for w in keywords(t, 5) {
            if w.chars().count() >= 2 && !words.contains(&w) {
                words.push(w);
            }
        }
    }
    // 조사처럼 보여 떼인 끝 글자도 본다 ('판콜에이가' → '판콜에').
    let mut raws: Vec<String> = Vec::new();
    for t in &texts {
        for w in &words {
            for x in [w.clone(), raw_word(t, w)] {
                let s = _squeeze(&x);
                if !raws.contains(&s) {
                    raws.push(s);
                }
            }
        }
    }
    let name = _squeeze(&compact_name(product));
    let mut inner_parts: Vec<String> = _PAREN_INNER
        .captures_iter(product)
        .map(|c| c[1].to_string())
        .collect();
    inner_parts.extend(ingredients.iter().cloned());
    let inner = _squeeze(&inner_parts.join(" "));
    if raws.iter().any(|w| inner.contains(w)) {
        return None;
    }
    let mut unsure: Option<String> = None;
    for word in &words {
        let w = _squeeze(word);
        let mut cands: Vec<String> = vec![w.clone()];
        cands.extend(raws.iter().cloned());
        let mut seen: Vec<String> = Vec::new();
        for r in cands {
            if !r.starts_with(&w) {
                continue;
            }
            let chars: Vec<char> = r.chars().collect();
            for n in w.chars().count()..=chars.len() {
                let raw: String = chars[..n].iter().collect();
                if seen.contains(&raw) {
                    continue;
                }
                seen.push(raw.clone());
                if let Some(at) = name.find(&raw) {
                    let mut rest = name[at + raw.len()..].to_string();
                    // '타이레놀 콜드에스'처럼 나눠 적은 나머지 낱말은 질문에 있는 말이다.
                    for other in &raws {
                        if !other.starts_with(&w) {
                            rest = rest.replace(other, "");
                        }
                    }
                    let head = _DIGIT.splitn(&rest, 2).next().unwrap_or("");
                    if _SAME_REST.is_match(head) {
                        return None;
                    }
                }
            }
        }
        let bare = _DIGIT.splitn(&name, 2).next().unwrap_or("");
        let form = _form_end(&w);
        if unsure.is_none()
            && (name.starts_with(&w)
                || (form.as_deref().is_some_and(|f| bare.ends_with(f))
                    && has_inserted_letters(word, product)))
        {
            let t = texts
                .iter()
                .find(|t| t.contains(word.as_str()))
                .copied()
                .unwrap_or("");
            unsure = Some(raw_word(t, word));
        }
    }
    unsure
}

/// 답의 근거로 쓰면 안 되는 제품인지. 그런 제품은 `ctx.unsure`에 모아
/// '혹시 이 약?'으로 묻는 데 쓴다.
pub fn is_other_drug(ctx: &ToolContext, product: &str, ingredients: &[String]) -> bool {
    match unsure_word(ctx, product, ingredients) {
        None => false,
        Some(word) => {
            let hit = (
                word,
                _DIGIT
                    .splitn(&compact_name(product), 2)
                    .next()
                    .unwrap_or("")
                    .to_string(),
            );
            let mut unsure = ctx.unsure.lock().expect("잠금 오류");
            if !unsure.contains(&hit) {
                unsure.push(hit);
            }
            true
        }
    }
}

// 이름 후보마다 받아 올 수 (질문에 나오지 않은 약을 거르고도 남게 넉넉히).
pub const _NAME_POOL: usize = 10;

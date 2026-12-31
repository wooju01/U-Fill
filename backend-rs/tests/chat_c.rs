//! 증상 C 방식 테스트 (가짜 부품, 네트워크·DB 없음).
//!
//! dev `backend/tests/test_symptom_c.py`의 핵심만 옮겼다: C top-pick·기준선
//! 자르기, 제형 좁힘, 약 종류 통째로 묻기, 앞 답 약 비교, 내 약에서 찾기,
//! 항목 원문 줄.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use chrono::NaiveDate;

use ufill::providers::drug_label::{DrugLabel, LabelList};
use ufill::providers::web_search::{NameSuggestion, WebResult};
use ufill::repositories::medications::InMemoryMedicationsRepository;
use ufill::schemas::drugs::{DrugDetail, DrugSection};
use ufill::schemas::search::SearchHit;
use ufill::services::chat_tools::base::{
    DrugSource, LabelStore, PlanLlm, QuestionPlan, Retriever, SectionEmbedder, SectionReranker,
    ToolContext, WebSearch, set_loose_rules,
};
use ufill::services::chat_tools::{find_drugs_by_symptom, previous_drugs_result, question_kind};

static TEST_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn lock_loose() -> std::sync::MutexGuard<'static, ()> {
    let guard = TEST_LOCK.lock().expect("잠금 오류");
    set_loose_rules(true);
    guard
}

struct FakePlanLlm {
    plan: Option<QuestionPlan>,
    calls: Mutex<usize>,
}

impl PlanLlm for FakePlanLlm {
    fn chat_json_think(&self, _system: &str, _content: &str) -> Option<QuestionPlan> {
        *self.calls.lock().expect("잠금 오류") += 1;
        self.plan.clone()
    }
}

struct FakeEmbed;
impl SectionEmbedder for FakeEmbed {
    fn embed(&self, _word: &str) -> Option<Vec<f64>> {
        Some(vec![0.0; 8])
    }
}

struct FakeReranker {
    keyword: String,
    scores: Option<Vec<f32>>,
    queries: Mutex<Vec<String>>,
}

impl SectionReranker for FakeReranker {
    fn rerank(&self, query: &str, docs: &[String]) -> Option<Vec<f32>> {
        self.queries
            .lock()
            .expect("잠금 오류")
            .push(query.to_string());
        if let Some(scores) = &self.scores {
            return Some(scores.iter().take(docs.len()).copied().collect());
        }
        Some(
            docs.iter()
                .map(|d| {
                    if !self.keyword.is_empty() && d.contains(&self.keyword) {
                        1.0
                    } else {
                        0.0
                    }
                })
                .collect(),
        )
    }
}

#[derive(Default)]
struct Seen {
    otc_only: bool,
    section: String,
    efficacy_words: Vec<String>,
}

struct FakeRetriever {
    hits: Vec<SearchHit>,
    seen: Mutex<Seen>,
}

impl Retriever for FakeRetriever {
    fn search_by_name(&self, _query: &str, _kind: Option<&str>, top_k: usize) -> Vec<SearchHit> {
        self.hits.iter().take(top_k).cloned().collect()
    }

    fn search_section(
        &self,
        _vector: &[f64],
        section: &str,
        limit: usize,
        otc_only: bool,
        efficacy_words: &[String],
    ) -> Vec<SearchHit> {
        let mut seen = self.seen.lock().expect("잠금 오류");
        seen.otc_only = otc_only;
        seen.section = section.to_string();
        seen.efficacy_words = efficacy_words.to_vec();
        self.hits.iter().take(limit).cloned().collect()
    }
}

struct FakeDrugs {
    map: HashMap<i64, DrugDetail>,
}

impl DrugSource for FakeDrugs {
    fn get_drug(&self, drug_id: i64) -> Option<DrugDetail> {
        self.map.get(&drug_id).cloned()
    }

    fn search_drugs(&self, _kind: &str, _query: &str) -> Vec<ufill::schemas::drugs::DrugSummary> {
        Vec::new()
    }
}

struct FakeLabel;
impl LabelStore for FakeLabel {
    fn lookup(&self, _query: &str, _max_results: usize, _need: &[String]) -> LabelList {
        LabelList::default()
    }

    fn find_by_efficacy(&self, _term: &str, _max_results: usize) -> Vec<DrugLabel> {
        Vec::new()
    }
}

struct EmptyWeb;
impl WebSearch for EmptyWeb {
    fn search(&self, _query: &str, _max_results: usize) -> Vec<WebResult> {
        Vec::new()
    }

    fn suggest(&self, _query: &str, _limit: usize) -> Vec<NameSuggestion> {
        Vec::new()
    }
}

fn hit(name: &str, body: &str) -> SearchHit {
    hit_id(name.chars().count() as i64, name, body)
}

fn hit_id(id: i64, name: &str, body: &str) -> SearchHit {
    SearchHit {
        drug_id: id,
        kind: "human".to_string(),
        product_name: name.to_string(),
        section_type: "효능".to_string(),
        snippet: body.to_string(),
        score: 0.5,
        source: "식약처 e약은요".to_string(),
        match_: "semantic".to_string(),
        permit_status: None,
    }
}

fn detail(id: i64, name: &str, sections: &[(&str, &str)]) -> DrugDetail {
    DrugDetail {
        id,
        kind: "human".to_string(),
        product_name: name.to_string(),
        company_name: Some("(예시)제약".to_string()),
        item_code: None,
        image_url: None,
        etc_otc: None,
        permit_status: None,
        narcotic_kind: None,
        ingredients: vec!["(예시)성분".to_string()],
        efficacy_group: None,
        sections: sections
            .iter()
            .map(|(t, b)| DrugSection {
                section_type: t.to_string(),
                body: b.to_string(),
                source: "식약처 e약은요".to_string(),
            })
            .collect(),
        source: "식약처 e약은요".to_string(),
        updated_at: NaiveDate::from_ymd_opt(2026, 1, 1).expect("고정 날짜"),
    }
}

fn plan(kind: &str, keywords: &str, form: &str, drug_type: &str) -> QuestionPlan {
    QuestionPlan {
        kind: kind.to_string(),
        keywords: keywords.to_string(),
        form: form.to_string(),
        drug_type: drug_type.to_string(),
    }
}

struct Fakes {
    retriever: Arc<FakeRetriever>,
    reranker: Arc<FakeReranker>,
}

fn c_ctx(
    plan: Option<QuestionPlan>,
    hits: Vec<SearchHit>,
    scores: Option<Vec<f32>>,
    keyword: &str,
    details: Vec<DrugDetail>,
) -> (ToolContext, Fakes, Arc<FakePlanLlm>) {
    let llm = Arc::new(FakePlanLlm {
        plan,
        calls: Mutex::new(0),
    });
    let reranker = Arc::new(FakeReranker {
        keyword: keyword.to_string(),
        scores,
        queries: Mutex::new(Vec::new()),
    });
    let retriever = Arc::new(FakeRetriever {
        hits,
        seen: Mutex::new(Seen::default()),
    });
    let map: HashMap<i64, DrugDetail> = details.into_iter().map(|d| (d.id, d)).collect();
    let ctx = ToolContext {
        retriever: retriever.clone(),
        web: Arc::new(EmptyWeb),
        label: Arc::new(FakeLabel),
        client: None,
        my_meds: Arc::new(InMemoryMedicationsRepository::new()),
        user_id: "1".to_string(),
        search_text: "두통".to_string(),
        query_vector: Vec::new(),
        question: "머리 아파".to_string(),
        last_question: "머리 아파".to_string(),
        top_k: 3,
        web_max_results: 3,
        drugs: Some(Arc::new(FakeDrugs { map })),
        found_labels: Arc::new(Mutex::new(Vec::new())),
        unsure: Arc::new(Mutex::new(Vec::new())),
        combo_taboos: None,
        care_visits: None,
        date_memos: None,
        db_lock: Arc::new(Mutex::new(())),
        llm: Some(llm.clone()),
        embedder: Some(Arc::new(FakeEmbed)),
        reranker: Some(reranker.clone()),
        save_ingredients: None,
        question_plan: Arc::new(Mutex::new(None)),
        my_drugs: Arc::new(Mutex::new(Vec::new())),
    };
    (
        ctx,
        Fakes {
            retriever,
            reranker,
        },
        llm,
    )
}

#[test]
fn c_finds_top_drug_by_section_and_reranker() {
    let _guard = lock_loose();
    let hits = vec![
        hit("코감기정(예시)", "이 약은 콧물에 사용합니다."),
        hit("두통정(예시)", "이 약은 두통에 사용합니다."),
    ];
    let (ctx, _, _) = c_ctx(
        Some(plan("symptom", "두통", "", "")),
        hits,
        None,
        "두통",
        vec![],
    );
    let result = find_drugs_by_symptom(&ctx);
    assert_eq!(
        result.drug_names,
        Some(vec!["두통정(예시)".to_string()]) // 리랭커 점수 0인 약은 뺌
    );
    assert!(
        result.observation.contains("'두통'과 잘 맞는 약"),
        "{}",
        result.observation
    );
    assert_eq!(result.sources[0].product_name, "두통정(예시)");
}

#[test]
fn c_sends_phrase_to_reranker_and_drops_far_below_top() {
    let _guard = lock_loose();
    // 리랭커에는 낱말 하나가 아니라 '○○에 쓰는 약'으로 보내고,
    // 증상 질문은 1등 점수의 70% 밑은 뺀다.
    let hits = vec![
        hit("수면정(예시)", "불면증에 사용"),
        hit("보조정(예시)", "진정에 사용"),
        hit("각성정(예시)", "졸음에 사용"),
    ];
    let (ctx, fakes, _) = c_ctx(
        Some(plan("symptom", "불면", "", "")),
        hits,
        Some(vec![0.888, 0.78, 0.532]),
        "",
        vec![],
    );
    let result = find_drugs_by_symptom(&ctx);
    assert_eq!(
        fakes.reranker.queries.lock().expect("잠금 오류").as_slice(),
        ["불면에 쓰는 약"]
    );
    assert_eq!(
        result.drug_names,
        Some(vec!["수면정(예시)".to_string(), "보조정(예시)".to_string()])
    );

    // 부작용은 낱말 그대로.
    let (ctx, fakes, _) = c_ctx(
        Some(plan("side_effect", "졸림", "", "")),
        vec![hit("수면정(예시)", "불면증에 사용")],
        Some(vec![0.9]),
        "",
        vec![detail(
            "수면정(예시)".chars().count() as i64,
            "수면정(예시)",
            &[("부작용", "졸림이 나타날 수 있습니다.")],
        )],
    );
    let _ = find_drugs_by_symptom(&ctx);
    assert_eq!(
        fakes.reranker.queries.lock().expect("잠금 오류").as_slice(),
        ["졸림"]
    );
}

#[test]
fn c_falls_back_when_top_score_is_tiny() {
    let _guard = lock_loose();
    let (ctx, _, _) = c_ctx(
        Some(plan("symptom", "불면", "", "")),
        vec![hit("수면정(예시)", "불면증에 사용")],
        Some(vec![0.005]),
        "",
        vec![],
    );
    // C가 기준선 밑이라 예전 방식으로 가고, e약은요도 비어 결과 없음.
    assert!(find_drugs_by_symptom(&ctx).observation.is_empty());
}

#[test]
fn c_filters_by_form() {
    let _guard = lock_loose();
    let hits = vec![
        hit("가려움정(예시)", "가려움에 사용"),
        hit("가려움연고(예시)", "가려움에 사용"),
    ];
    let (ctx, _, _) = c_ctx(
        Some(plan("symptom", "가려움", "바르는", "")),
        hits,
        None,
        "가려움",
        vec![],
    );
    assert_eq!(
        find_drugs_by_symptom(&ctx).drug_names,
        Some(vec!["가려움연고(예시)".to_string()])
    );
}

#[test]
fn c_symptom_search_asks_only_otc_drugs() {
    let _guard = lock_loose();
    // 증상에 먹을 약은 일반의약품만 찾는다. 부작용 질문('졸린 약 뭐 있어?')은 모든 약.
    let hits = vec![hit("두통정(예시)", "이 약은 두통에 사용합니다.")];
    let (ctx, fakes, _) = c_ctx(
        Some(plan("symptom", "두통", "", "")),
        hits.clone(),
        None,
        "두통",
        vec![],
    );
    let _ = find_drugs_by_symptom(&ctx);
    assert!(fakes.retriever.seen.lock().expect("잠금 오류").otc_only);

    let (ctx, fakes, _) = c_ctx(
        Some(plan("side_effect", "졸음", "", "")),
        hits,
        None,
        "",
        vec![detail(
            "두통정(예시)".chars().count() as i64,
            "두통정(예시)",
            &[("부작용", "졸음이 나타날 수 있습니다.")],
        )],
    );
    let _ = find_drugs_by_symptom(&ctx);
    assert!(!fakes.retriever.seen.lock().expect("잠금 오류").otc_only);
}

#[test]
fn c_does_not_search_for_food_or_emergency() {
    let _guard = lock_loose();
    for kind in ["food", "emergency", "previous", "drug", "none"] {
        let (ctx, _, _) = c_ctx(Some(plan(kind, "", "", "")), Vec::new(), None, "", vec![]);
        let result = find_drugs_by_symptom(&ctx);
        assert!(
            result.observation.contains("찾지 않았음"),
            "{kind}: {}",
            result.observation
        );
        assert!(result.drug_names.is_none());
    }
}

#[test]
fn c_side_effect_of_a_drug_type_searches_only_that_type() {
    let _guard = lock_loose();
    // '콧물약 먹으면 졸려?' → 효능에 '콧물'이 적힌 약 중에서 졸음 부작용.
    let hits = vec![hit("코감기정(예시)", "졸음이 나타날 수 있습니다.")];
    let id = "코감기정(예시)".chars().count() as i64;
    let (ctx, fakes, _) = c_ctx(
        Some(plan("side_effect", "졸음", "", "콧물")),
        hits,
        Some(vec![1.0]),
        "",
        // 약 종류 거르기에 효능이 필요해 두 점수 모두 1.0이 되게 같은 글자로 둔다.
        vec![detail(
            id,
            "코감기정(예시)",
            &[
                ("효능", "콧물에 사용합니다."),
                ("부작용", "졸음이 나타날 수 있습니다."),
            ],
        )],
    );
    let result = find_drugs_by_symptom(&ctx);
    assert_eq!(
        fakes
            .retriever
            .seen
            .lock()
            .expect("잠금 오류")
            .efficacy_words,
        vec!["콧물".to_string()]
    );
    assert!(fakes.retriever.seen.lock().expect("잠금 오류").otc_only);
    assert_eq!(result.drug_names, Some(vec!["코감기정(예시)".to_string()]));
    assert!(
        result
            .appendix
            .contains("효능에 '콧물'이(가) 적힌 일반의약품의 부작용 글"),
        "{}",
        result.appendix
    );

    // 증상 질문은 찾을 말이 곧 효능이라 거르지 않는다.
    let (ctx, fakes, _) = c_ctx(
        Some(plan("symptom", "콧물", "", "콧물")),
        vec![hit("코감기정(예시)", "콧물에 사용합니다.")],
        None,
        "콧물",
        vec![],
    );
    let _ = find_drugs_by_symptom(&ctx);
    assert!(
        fakes
            .retriever
            .seen
            .lock()
            .expect("잠금 오류")
            .efficacy_words
            .is_empty()
    );

    // 그 종류에서 맞는 약이 없으면 다른 약으로 채우지 않고 사실만.
    let (ctx, _, _) = c_ctx(
        Some(plan("side_effect", "졸음", "", "콧물")),
        Vec::new(),
        None,
        "",
        vec![],
    );
    let result = find_drugs_by_symptom(&ctx);
    assert!(
        result.observation.contains("찾지 못했음"),
        "{}",
        result.observation
    );
    assert!(result.drug_names.is_none());
}

#[test]
fn c_side_effect_passes_only_where_the_word_is_written() {
    let _guard = lock_loose();
    // 부작용 질문은 약마다 부작용 글 전체가 아니라 찾을 말이 적힌 곳만 원문으로.
    let long = "심계항진, 빈맥, 부정맥, 얼굴창백, 저혈압을 수반한 심혈관 허탈, 경련, 진정, 졸음, 편두통, 두통";
    let (gid, nid) = (101, 102);
    let hits = vec![
        hit_id(gid, "가약(예시)", long),
        hit_id(nid, "나약(예시)", "입마름, 두통, 불면, 무기력"),
    ];
    let (ctx, _, _) = c_ctx(
        Some(plan("side_effect", "졸음", "", "")),
        hits,
        Some(vec![0.6, 0.5]),
        "",
        vec![
            detail(gid, "가약(예시)", &[("부작용", long)]),
            detail(
                nid,
                "나약(예시)",
                &[("부작용", "입마름, 두통, 불면, 무기력")],
            ),
        ],
    );
    let result = find_drugs_by_symptom(&ctx);
    assert!(
        result
            .observation
            .contains("가약(예시): 부작용에 적혀 있음"),
        "{}",
        result.observation
    );
    assert!(result.observation.contains("졸음"));
    assert!(
        !result.observation.contains("심계항진"),
        "{}",
        result.observation
    );
    assert!(
        result
            .observation
            .contains("나약(예시): 부작용 글에 '졸음' 낱말은 없음"),
        "{}",
        result.observation
    );
}

#[test]
fn c_drug_type_question_without_keywords_passes_cards() {
    let _guard = lock_loose();
    // '감기약 부작용이 뭐야' — 약 종류를 통째로 물으면 효능으로 찾아 카드로 답한다.
    let hits = vec![
        hit("감기정(예시)", "감기의 여러 증상 완화"),
        hit("코감기정(예시)", "감기로 인한 콧물"),
    ];
    let (ctx, fakes, _) = c_ctx(
        Some(plan("side_effect", "", "", "감기")),
        hits,
        Some(vec![0.9, 0.8]),
        "",
        vec![],
    );
    let result = find_drugs_by_symptom(&ctx);
    assert_eq!(
        fakes.retriever.seen.lock().expect("잠금 오류").section,
        "효능"
    );
    assert!(fakes.retriever.seen.lock().expect("잠금 오류").otc_only);
    assert_eq!(
        fakes
            .retriever
            .seen
            .lock()
            .expect("잠금 오류")
            .efficacy_words,
        vec!["감기".to_string()]
    );
    assert_eq!(
        fakes.reranker.queries.lock().expect("잠금 오류").as_slice(),
        ["감기에 쓰는 약"]
    );
    assert_eq!(result.drug_names.as_ref().map(Vec::len), Some(2));
    assert!(result.symptom_section.is_empty());
    assert_eq!(result.symptom_cards.len(), 2);
    assert_eq!(result.symptom_focus, "side_effect:감기");
}

#[test]
fn c_caches_question_plan() {
    let _guard = lock_loose();
    let (ctx, _, llm) = c_ctx(
        Some(plan("symptom", "두통", "", "")),
        Vec::new(),
        None,
        "",
        vec![],
    );
    assert_eq!(question_kind(&ctx), Some("symptom".to_string()));
    assert_eq!(question_kind(&ctx), Some("symptom".to_string()));
    // 같은 질문에서 두 번째는 AI를 다시 부르지 않는다.
    assert_eq!(*llm.calls.lock().expect("잠금 오류"), 1);
}

#[test]
fn previous_drugs_result_gives_every_drug() {
    let _guard = lock_loose();
    // 우리 약 검색은 첫 약 하나만 넘겨 비교를 못 했음 → 앞 답의 약마다 요점을 넘긴다.
    let drugs = vec![
        detail(
            1,
            "가정(예시)",
            &[
                ("효능", "속쓰림에 사용합니다."),
                ("부작용", "변비가 생길 수 있습니다."),
            ],
        ),
        detail(
            2,
            "나정(예시)",
            &[
                ("효능", "속쓰림에 사용합니다."),
                ("부작용", "설사가 생길 수 있습니다."),
            ],
        ),
    ];
    let hits = vec![hit_id(1, "가정(예시)", ""), hit_id(2, "나정(예시)", "")];
    let (ctx, _, _) = c_ctx(None, hits, None, "", drugs);
    let result = previous_drugs_result(
        &ctx,
        &[
            "가정(예시)".to_string(),
            "나정(예시)".to_string(),
            "없는정".to_string(),
        ],
    );
    assert!(
        result.observation.contains("[가정(예시)]"),
        "{}",
        result.observation
    );
    assert!(result.observation.contains("변비"));
    assert!(result.observation.contains("[나정(예시)]"));
    assert!(result.observation.contains("설사"));
    assert!(
        result
            .observation
            .contains("[없는정] 우리 약 데이터에서 찾지 못함")
    );
    let names: Vec<&str> = result
        .sources
        .iter()
        .map(|s| s.product_name.as_str())
        .collect();
    assert!(names.contains(&"가정(예시)") && names.contains(&"나정(예시)"));
}

#[test]
fn previous_drugs_result_splits_caution_and_keeps_usage() {
    let _guard = lock_loose();
    // '그중에 아이도 먹을 수 있는 건?' — 나이 기준은 사용법에 있어 넘기고,
    // 주의사항은 금지·상의로 나눈다.
    let caution = format!(
        "만 7세 이하의 어린이는 복용하지 마십시오. {} 이 약을 복용하기 전에 임부는 의사와 상의하십시오.",
        "가".repeat(30)
    );
    let drugs = vec![detail(
        1,
        "가정(예시)",
        &[
            ("효능", "설사에 사용합니다."),
            (
                "사용법",
                "만 15세 이상 1회 2정, 만 8세 이상~15세 미만 1회 1정 복용합니다.",
            ),
            ("주의사항", &caution),
        ],
    )];
    let (ctx, _, _) = c_ctx(None, vec![hit_id(1, "가정(예시)", "")], None, "", drugs);
    let obs = previous_drugs_result(&ctx, &["가정(예시)".to_string()]).observation;
    // 사용법은 limit 0이라 통째로 넘긴다 (dev `_PREVIOUS_SECTIONS` 그대로).
    assert!(
        obs.contains("- 사용법: 만 15세 이상 1회 2정, 만 8세 이상~15세 미만 1회 1정 복용합니다."),
        "{obs}"
    );
    assert!(
        obs.contains("- 주의사항(먹으면 안 되는 사람):") && obs.contains("만 7세 이하"),
        "{obs}"
    );
    assert!(
        obs.contains("- 주의사항(먹기 전에 상의할 사람):")
            && obs.contains("임부는 의사와 상의하십시오."),
        "{obs}"
    );
}

#[test]
fn c_my_drugs_path_checks_only_my_drugs() {
    let _guard = lock_loose();
    // '내가 먹는 약 중에 졸리게 하는 거 있어?' — 내 약 설명서에서만 찾는다.
    let id = "가약(예시)".chars().count() as i64;
    let (mut ctx, _, _) = c_ctx(
        Some(plan("side_effect", "졸음", "", "")),
        Vec::new(),
        None,
        "",
        vec![detail(
            id,
            "가약(예시)",
            &[("부작용", "졸음이 나타날 수 있습니다.")],
        )],
    );
    *ctx.my_drugs.lock().expect("잠금 오류") = vec![
        ("가약(예시)".to_string(), Some(id)),
        ("없는약".to_string(), None),
    ];
    ctx.search_text = "졸린 약".to_string();
    ctx.question = "내가 먹는 약 중에 졸리게 하는 거 있어?".to_string();
    ctx.last_question = "내가 먹는 약 중에 졸리게 하는 거 있어?".to_string();
    let result = find_drugs_by_symptom(&ctx);
    assert!(
        result.observation.contains("[내 약에서 찾음]"),
        "{}",
        result.observation
    );
    assert!(
        result.observation.contains("- 가약(예시): 적혀 있음"),
        "{}",
        result.observation
    );
    assert!(
        result.observation.contains("없는약"),
        "{}",
        result.observation
    );
    assert!(result.drug_names.is_none());
}

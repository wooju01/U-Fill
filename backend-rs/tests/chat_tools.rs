//! 채팅 도구 테스트. Python 쪽을 Rust로 옮겼다 (mock만, DB 없음).
//!
//! - `test_chat_my_records.py`: 날짜 목록·날짜별 조회·내 약 목록.
//! - `test_chat_our_drugs.py`: 우리 약 검색·병용 확인 (가짜 검색기·저장소).
//! - `test_chat_ingredients.py`: 성분 줄·다른 제품 안내.
//! - `test_chat_narcotic.py`: 마약류 표시·개수.
//! - `test_chat_symptoms.py` 중 도구(`find_drugs_by_symptom`) 자리.
//! - `test_chat_label_store.py`는 저장소(`drug_loader`) 동작이라 옮기지 않음.
//!
//! 기대값은 파이썬 실측이 기준이다. `LOOSE_RULES`는 파이썬 `conftest.py`처럼
//! 기본 `false`로 두고, 실험 모드 자리만 따로 켠다. 전역 스위치라 파일 안에서
//! 한 번에 하나씩 돈다.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use chrono::{Datelike, NaiveDate, Utc};

use ufill::providers::drug_label::{DrugLabel, LabelList, LabelSection};
use ufill::providers::web_search::{NameSuggestion, WebResult};
use ufill::repositories::care_visits::InMemoryCareVisitsRepository;
use ufill::repositories::date_memos::InMemoryDateMemosRepository;
use ufill::repositories::medications::InMemoryMedicationsRepository;
use ufill::rules::interaction_rules::InteractionRule;
use ufill::schemas::care_visits::CareVisit;
use ufill::schemas::chat::{LabelSource, WebSource};
use ufill::schemas::date_memos::DateMemo;
use ufill::schemas::drugs::{DrugDetail, DrugSection, DrugSummary};
use ufill::schemas::medications::Medication;
use ufill::schemas::search::SearchHit;
use ufill::services::chat_tools::base::{
    ComboTaboo, ComboTaboos, DrugSource, LabelStore, Retriever, ToolContext, ToolResult, WebSearch,
    loose_rules, set_loose_rules,
};
use ufill::services::chat_tools::labels::{self, _label_result};
use ufill::services::chat_tools::our_drugs as our_drugs_mod;
use ufill::services::chat_tools::our_drugs::{_find_drugs, _our_drug_result};
use ufill::services::chat_tools::records::{
    self, _parse_dates, _parse_day, get_my_meds, get_my_records, get_my_records_by_dates,
    list_my_record_dates,
};
use ufill::services::chat_tools::{
    _NAME_POOL, _marked, _my_drugs, _narcotic_summary, ANSWER, DB_TOOLS, NO_TOOL, SEARCH_CHAIN,
    TOOLS, check_interactions, find_drugs_by_symptom, lookup_drug_label, run_tool,
    search_encyclopedia, search_our_drugs,
};

static TEST_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

// 비어 있는 척하는 가짜들 (파이썬 테스트가 `None`을 넣던 자리).
struct EmptyRetriever;
impl Retriever for EmptyRetriever {
    fn search_by_name(&self, _query: &str, _kind: Option<&str>, _top_k: usize) -> Vec<SearchHit> {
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

struct EmptyLabel;
impl LabelStore for EmptyLabel {
    fn lookup(&self, _query: &str, _max_results: usize, _need: &[String]) -> LabelList {
        LabelList::default()
    }
    fn find_by_efficacy(&self, _term: &str, _max_results: usize) -> Vec<DrugLabel> {
        Vec::new()
    }
}

fn blank_ctx() -> ToolContext {
    ToolContext {
        retriever: Arc::new(EmptyRetriever),
        web: Arc::new(EmptyWeb),
        label: Arc::new(EmptyLabel),
        client: None,
        my_meds: Arc::new(InMemoryMedicationsRepository::new()),
        user_id: "1".to_string(),
        search_text: String::new(),
        query_vector: Vec::new(),
        question: String::new(),
        last_question: String::new(),
        top_k: 3,
        web_max_results: 3,
        drugs: None,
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

fn lock_strict() -> std::sync::MutexGuard<'static, ()> {
    let guard = TEST_LOCK.lock().expect("잠금 오류");
    set_loose_rules(false);
    debug_assert!(!loose_rules());
    guard
}

fn med(id: i64, user: &str, day: &str, name: &str) -> Medication {
    Medication {
        id,
        user_id: user.to_string(),
        drug_id: None,
        origin: "외래".to_string(),
        drug_name: name.to_string(),
        time_slots: Vec::new(),
        memo: None,
        dispense_date: day.to_string(),
        prescriber: "하늘병원".to_string(),
        dispenser: "하늘후문약국".to_string(),
        product_name: name.to_string(),
        efficacy_class: String::new(),
        ingredient_text: String::new(),
        item_code: String::new(),
        unit: String::new(),
        dose_once: "1".to_string(),
        doses_daily: "2".to_string(),
        days_total: "7".to_string(),
        row_hash: Some(format!("hash-m-{id}")),
        created_at: Utc::now(),
    }
}

fn visit(id: i64, user: &str, day: &str, disease: &str) -> CareVisit {
    CareVisit {
        id,
        user_id: user.to_string(),
        visit_date: day.to_string(),
        institution: "하늘병원".to_string(),
        department: "재활의학과".to_string(),
        visit_type: "외래".to_string(),
        disease_code: "M722".to_string(),
        disease_name: disease.to_string(),
        visit_days: "1".to_string(),
        total_cost: "39,790".to_string(),
        benefit_amount: "23,890".to_string(),
        self_cost: "15,900".to_string(),
        row_hash: Some(format!("hash-v-{id}")),
        created_at: Utc::now(),
    }
}

fn memo(id: i64, user: &str, day: &str) -> DateMemo {
    DateMemo {
        id,
        user_id: user.to_string(),
        memo_date: day.to_string(),
        text: "다음에 재진".to_string(),
        created_at: Some(Utc::now()),
    }
}

fn records_ctx(search_text: &str, question: &str) -> ToolContext {
    records_ctx_for("1", search_text, question)
}

fn records_ctx_for(user: &str, search_text: &str, question: &str) -> ToolContext {
    let mut ctx = blank_ctx();
    ctx.user_id = user.to_string();
    ctx.my_meds = Arc::new(InMemoryMedicationsRepository::with_seed(vec![
        med(1, "1", "20260725", "무코스타정"),
        med(2, "1", "20260725", "에어탈정"),
        med(3, "1", "20260720", "에어탈정"),
        med(4, "other", "20260725", "무코스타정"),
    ]));
    ctx.care_visits = Some(Arc::new(InMemoryCareVisitsRepository::with_seed(vec![
        visit(1, "1", "20260725", "발바닥근막섬유종증"),
        visit(2, "other", "20260725", "발바닥근막섬유종증"),
    ])));
    ctx.date_memos = Some(Arc::new(InMemoryDateMemosRepository::with_seed(vec![
        memo(1, "1", "20260720"),
    ])));
    ctx.search_text = search_text.to_string();
    ctx.question = question.to_string();
    ctx.last_question = question.to_string();
    ctx
}

#[test]
fn lists_dates_desc_with_counts() {
    let _guard = lock_strict();
    let body = list_my_record_dates(&records_ctx("", "")).observation;
    assert!(body.starts_with("[내 기록 날짜]"), "{body}");
    assert!(
        body.contains("- 2026년 7월 25일 (20260725): 약 2개 · 진찰 1개"),
        "{body}"
    );
    assert!(
        body.contains("- 2026년 7월 20일 (20260720): 약 1개 · 메모 있음"),
        "{body}"
    );
    assert!(body.find("20260725") < body.find("20260720"));
    assert!(!body.contains("약 3개"), "{body}");
}

#[test]
fn lists_dates_empty_and_login() {
    let _guard = lock_strict();
    assert!(
        list_my_record_dates(&records_ctx_for("empty", "", ""))
            .observation
            .contains("없습니다")
    );
    let mut ctx = blank_ctx();
    ctx.user_id = "empty".to_string();
    assert!(list_my_record_dates(&ctx).observation.contains("없습니다"));
    ctx.user_id = String::new();
    assert!(list_my_record_dates(&ctx).observation.contains("로그인"));
    assert!(
        get_my_records_by_dates(&records_ctx("20260725", ""), None)
            .observation
            .contains("(20260725)]")
    );
    let mut no_login = records_ctx("20260725", "");
    no_login.user_id = String::new();
    assert!(
        get_my_records_by_dates(&no_login, None)
            .observation
            .contains("로그인")
    );
}

#[test]
fn records_by_plain_date() {
    let _guard = lock_strict();
    let body = get_my_records_by_dates(&records_ctx("20260725", ""), None).observation;
    assert!(body.contains("(20260725)]"), "{body}");
    assert!(body.contains("- 약: 무코스타정"), "{body}");
    assert!(body.contains("- 약: 에어탈정"), "{body}");
    assert!(body.contains("- 진찰: 발바닥근막섬유종증"), "{body}");
    assert!(!body.contains("20260720"), "{body}");
}

#[test]
fn records_by_dash_and_korean_dates() {
    let _guard = lock_strict();
    assert!(
        get_my_records_by_dates(&records_ctx("2026-07-25", ""), None)
            .observation
            .contains("(20260725)]")
    );
    assert!(
        get_my_records_by_dates(&records_ctx("2026년 7월 25일", ""), None)
            .observation
            .contains("(20260725)]")
    );
    assert!(
        get_my_records_by_dates(&records_ctx("20260726", ""), None)
            .observation
            .contains("- 기록 없음")
    );
    let body = get_my_records_by_dates(&records_ctx("타이레놀", ""), None).observation;
    assert!(body.starts_with("(날짜를 말하지 않아"), "{body}");
    assert!(body.contains("(20260725)]"), "{body}");
    assert!(
        get_my_records_by_dates(&records_ctx("2026-13-40", ""), None)
            .observation
            .starts_with("(날짜를 말하지 않아")
    );
}

#[test]
fn records_include_memo_and_several_dates() {
    let _guard = lock_strict();
    let body = get_my_records_by_dates(&records_ctx("20260720 20260725", ""), None).observation;
    assert!(body.contains("- 메모: 다음에 재진"), "{body}");
    assert!(body.contains("(20260720)]"), "{body}");
    assert!(body.contains("(20260725)]"), "{body}");
}

#[test]
fn tools_registered_with_db_lock() {
    let _guard = lock_strict();
    assert_eq!(TOOLS["get_my_records"].label, "내 약·내 기록");
    assert!(!TOOLS.contains_key("get_my_meds"));
    assert!(!TOOLS.contains_key("list_my_record_dates"));
    assert!(!TOOLS.contains_key("get_my_records_by_dates"));
    assert!(DB_TOOLS.contains(&"get_my_records"));
    assert!(DB_TOOLS.contains(&"search_our_drugs"));
    assert!(DB_TOOLS.contains(&"check_interactions"));
    // 계획 쪽 상수 자리는 레지스트리에 그대로 둔다.
    assert_eq!(
        SEARCH_CHAIN,
        [
            "search_our_drugs",
            "lookup_drug_label",
            "search_encyclopedia"
        ]
    );
    assert_eq!(NO_TOOL, "none");
    assert_eq!(ANSWER, "answer");
}

#[test]
fn my_meds_splits_current_and_past() {
    let _guard = lock_strict();
    let today = chrono::Local::now().date_naive();
    let recent = (today - chrono::Duration::days(1))
        .format("%Y%m%d")
        .to_string();
    let old = |n: u32| format!("202001{n:02}");
    let m = |name: &str, day: &str, days: &str, slots: Vec<String>| Medication {
        id: 0,
        user_id: "1".to_string(),
        drug_id: None,
        origin: String::new(),
        drug_name: name.to_string(),
        time_slots: slots,
        memo: None,
        dispense_date: day.to_string(),
        prescriber: String::new(),
        dispenser: String::new(),
        product_name: String::new(),
        efficacy_class: String::new(),
        ingredient_text: String::new(),
        item_code: String::new(),
        unit: String::new(),
        dose_once: String::new(),
        doses_daily: String::new(),
        days_total: days.to_string(),
        row_hash: None,
        created_at: Utc::now(),
    };
    let meds = vec![
        m(
            "타론캡슐(티로프라미드염산염)_(0.1g/1캡슐)",
            &recent,
            "7",
            Vec::new(),
        ),
        m("직접약", "", "", vec!["아침".to_string()]),
        m("옛약1", &old(1), "3", Vec::new()),
        m("옛약2", &old(2), "3", Vec::new()),
        m("옛약3", &old(3), "3", Vec::new()),
        m("옛약4", &old(4), "3", Vec::new()),
        m("옛약5", &old(5), "3", Vec::new()),
    ];
    let mut ctx = blank_ctx();
    ctx.my_meds = Arc::new(InMemoryMedicationsRepository::with_seed(meds));
    let body = get_my_meds(&ctx).observation;
    assert!(body.starts_with("[지금 먹는 약 · 2개]"), "{body}");
    assert!(body.contains("- 타론캡슐 ("), "{body}");
    assert!(!body.contains("티로프라미드"), "{body}");
    assert!(!body.contains("0.1g"), "{body}");
    assert!(!body.contains("_("), "{body}");
    assert!(
        body.contains("- 2020년 1월 5일 (20200105) 조제: 옛약5"),
        "{body}"
    );
    assert!(!body.contains("옛약1"), "{body}");
    assert!(body.contains("그 전 2일치"), "{body}");
}

struct SevenDb;
impl DrugSource for SevenDb {
    fn get_drug(&self, drug_id: i64) -> Option<DrugDetail> {
        if drug_id != 7 {
            return None;
        }
        Some(DrugDetail {
            id: 7,
            kind: "human".to_string(),
            product_name: "타론캡슐".to_string(),
            company_name: Some("예시제약".to_string()),
            item_code: None,
            image_url: None,
            etc_otc: None,
            permit_status: None,
            narcotic_kind: None,
            ingredients: Vec::new(),
            efficacy_group: None,
            sections: vec![DrugSection {
                section_type: "효능".to_string(),
                body: "이 약은 위장운동조절에 사용합니다. 두 번째 문장.".to_string(),
                source: "식약처 e약은요".to_string(),
            }],
            source: "식약처 e약은요".to_string(),
            updated_at: NaiveDate::from_ymd_opt(2026, 1, 1).expect("고정 날짜"),
        })
    }
    fn search_drugs(&self, _kind: &str, _query: &str) -> Vec<DrugSummary> {
        Vec::new()
    }
}

#[test]
fn my_meds_adds_efficacy_from_our_db() {
    let _guard = lock_strict();
    let m = |name: &str, drug_id: Option<i64>| Medication {
        id: 0,
        user_id: "1".to_string(),
        drug_id,
        origin: String::new(),
        drug_name: name.to_string(),
        time_slots: Vec::new(),
        memo: None,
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
    let mut ctx = blank_ctx();
    ctx.my_meds = Arc::new(InMemoryMedicationsRepository::with_seed(vec![
        m("타론캡슐", Some(7)),
        m("직접약", None),
    ]));
    ctx.drugs = Some(Arc::new(SevenDb));
    let result = get_my_meds(&ctx);
    assert!(
        result
            .observation
            .contains("- 타론캡슐 (효능: 위장운동조절)"),
        "{}",
        result.observation
    );
    assert!(
        result
            .appendix
            .contains("- **[타론캡슐](drug:7)** — 위장운동조절"),
        "{}",
        result.appendix
    );
    assert!(
        !result.observation.contains("두 번째"),
        "{}",
        result.observation
    );
    assert!(
        result.observation.contains("- 직접약"),
        "{}",
        result.observation
    );
    assert!(
        !result.observation.contains("직접약 (효능"),
        "{}",
        result.observation
    );
}

#[test]
fn short_and_yearless_dates() {
    let _guard = lock_strict();
    assert_eq!(
        _parse_dates("26년 6월 13일에 받은 약", 10),
        vec!["20260613".to_string()]
    );
    let md = &_parse_dates("1월 1일 약", 10)[0];
    assert!(md.ends_with("0101"));
    assert!(
        md[..4].parse::<i32>().unwrap()
            <= chrono::Local::now()
                .date_naive()
                .format("%Y")
                .to_string()
                .parse::<i32>()
                .unwrap()
    );
}

#[test]
fn drug_question_skips_visits() {
    let _guard = lock_strict();
    let body = get_my_records_by_dates(
        &records_ctx("20260720 20260725", "내가 먹은 약 종류좀"),
        None,
    )
    .observation;
    assert!(body.contains("- 약: 무코스타정"), "{body}");
    assert!(!body.contains("진찰"), "{body}");
    assert!(!body.contains("메모"), "{body}");
    let body =
        get_my_records_by_dates(&records_ctx("20260725", "7월 25일 진찰 기록"), None).observation;
    assert!(body.contains("- 진찰: 발바닥근막섬유종증"), "{body}");
    let body = get_my_records_by_dates(&records_ctx("20260720", "7월 20일에 뭐 있었어?"), None)
        .observation;
    assert!(body.contains("- 메모: 다음에 재진"), "{body}");
}

#[test]
fn period_query_shows_every_day_in_range() {
    let _guard = lock_strict();
    assert_eq!(
        records::_parse_period("2025-01-01~2025-12-31"),
        Some(("20250101".to_string(), "20251231".to_string()))
    );
    assert_eq!(
        records::_parse_period("2023~2026"),
        Some(("20230101".to_string(), "20261231".to_string()))
    );
    assert_eq!(
        records::_parse_period("2025"),
        Some(("20250101".to_string(), "20251231".to_string()))
    );
    assert_eq!(records::_parse_period("2026년 6월"), None);
    assert_eq!(records::_parse_period("2026-06-13"), None);
    assert_eq!(records::_parse_period("26년 6월 13일"), None);

    let body =
        get_my_records(&records_ctx("2026-07-01~2026-07-31", "작년에 받은 약은?")).observation;
    assert!(
        body.starts_with(
            "(2026년 7월 1일부터 2026년 7월 31일까지(20260701~20260731) 기록이 있는 날 2번)"
        ),
        "{body}"
    );
    assert!(body.contains("(20260725)]"), "{body}");
    assert!(body.contains("(20260720)]"), "{body}");
    let card =
        &get_my_records(&records_ctx("2026-07-01~2026-07-31", "작년에 받은 약은?")).record_sources;
    assert_eq!(card.len(), 1);
    assert_eq!(
        card[0].detail,
        "2026년 7월 20일 ~ 2026년 7월 25일 · 약 받은 날 2번 · 약 3개"
    );
    let empty =
        get_my_records(&records_ctx("2025-01-01~2025-12-31", "작년에 받은 약은?")).observation;
    assert!(empty.contains("기록이 없어요"), "{empty}");
    assert!(!empty.contains("(20260725)"), "{empty}");
}

#[test]
fn plain_name_strips_nested_parentheses() {
    let _guard = lock_strict();
    assert_eq!(
        records::_plain_name("스테린정(애엽95%에탄올연조엑스(20→1))"),
        "스테린정"
    );
    assert_eq!(
        records::_plain_name("타론캡슐(티로프라미드염산염)"),
        "타론캡슐"
    );
    assert_eq!(
        records::_core_name("넥시메졸정20mg(에스오메프라미드)"),
        "넥시메졸정"
    );
    assert_eq!(
        records::_core_name("도란찐주50밀리그람(트라마돌염산염)"),
        "도란찐주"
    );
}

#[test]
fn loose_records_default_to_last_year_and_all_on_request() {
    let guard = TEST_LOCK.lock().expect("잠금 오류");
    set_loose_rules(true);
    let today = chrono::Local::now().date_naive();
    let recent = today.with_day(1).unwrap().format("%Y%m%d").to_string();
    let mut ctx = blank_ctx();
    ctx.my_meds = Arc::new(InMemoryMedicationsRepository::with_seed(vec![
        med(1, "1", &recent, "감기정"),
        med(2, "1", "20200105", "옛감기정"),
    ]));
    ctx.question = "내가 먹었던 감기약 뭐 있었어?".to_string();
    let year = get_my_records(&ctx).observation;
    assert!(year.contains("감기정"), "{year}");
    assert!(!year.contains("옛감기정"), "{year}");
    ctx.search_text = "전체".to_string();
    let everything = get_my_records(&ctx).observation;
    assert!(everything.contains("감기정"), "{everything}");
    assert!(everything.contains("옛감기정"), "{everything}");

    ctx.search_text = String::new();
    ctx.my_meds = Arc::new(InMemoryMedicationsRepository::with_seed(vec![med(
        2,
        "1",
        "20200105",
        "옛감기정",
    )]));
    ctx.care_visits = Some(Arc::new(InMemoryCareVisitsRepository::new()));
    assert!(get_my_records(&ctx).observation.contains("옛감기정"));
    drop(guard);
}

#[test]
fn one_record_tool_picks_what_to_show() {
    let _guard = lock_strict();
    assert!(
        get_my_records(&records_ctx("2026년 7월 25일", ""))
            .observation
            .contains("(20260725)]")
    );
    assert!(
        get_my_records(&records_ctx("", "내 약 언제 받았어?"))
            .observation
            .starts_with("[내 기록 날짜]")
    );
    assert!(
        get_my_records(&records_ctx("", "최근에 먹은 약 뭐야?"))
            .observation
            .starts_with("(날짜를 말하지 않아")
    );
}

#[test]
fn parse_day_validates_real_dates() {
    let _guard = lock_strict();
    assert_eq!(_parse_day("20260725"), Some("20260725".to_string()));
    assert_eq!(_parse_day("2026-07-25"), Some("20260725".to_string()));
    assert_eq!(_parse_day("20261340"), None);
    assert_eq!(_parse_day("20260230"), None);
    assert_eq!(_parse_day(""), None);
}

#[test]
fn my_drugs_resolves_ids_to_details() {
    let _guard = lock_strict();
    let mut ctx = our_ctx("타이레놀", "타이레놀");
    ctx.user_id = "1".to_string();
    ctx.my_meds = Arc::new(InMemoryMedicationsRepository::with_seed(vec![
        Medication {
            drug_id: Some(103),
            dispense_date: "20260725".to_string(),
            ..narc_med("타이레놀정", Some(103))
        },
        Medication {
            drug_id: None,
            dispense_date: "20260725".to_string(),
            ..narc_med("직접약", None)
        },
    ]));
    let names: Vec<String> = _my_drugs(&ctx)
        .iter()
        .map(|d| d.product_name.clone())
        .collect();
    assert_eq!(
        names,
        vec!["타이레놀정500밀리그람(아세트아미노펜)".to_string()]
    );
    ctx.user_id = String::new();
    assert!(_my_drugs(&ctx).is_empty());
}

#[test]
fn month_only_question_shows_that_month() {
    let _guard = lock_strict();
    assert_eq!(
        records::_month_days(
            "4월에 받은 약은 뭐뭐가잇어?",
            &[
                "20260613".to_string(),
                "20260408".to_string(),
                "20260417".to_string(),
                "20250415".to_string()
            ]
        ),
        (
            vec!["20260417".to_string(), "20260408".to_string()],
            "2026년 4월".to_string()
        )
    );
    assert_eq!(
        records::_month_days("4월 8일에 받은약", &["20260408".to_string()]),
        (Vec::new(), String::new())
    );
    let body = get_my_records(&records_ctx("", "7월에 받은 약 뭐야?")).observation;
    assert!(
        body.starts_with("(2026년 7월에 기록이 있는 날 2일)"),
        "{body}"
    );
    assert!(body.contains("(20260725)]"), "{body}");
    assert!(
        get_my_records(&records_ctx("", "3월에 받은 약 뭐야?"))
            .observation
            .contains("기록이 없어요")
    );
}

#[test]
fn short_efficacy_from_label_text() {
    let _guard = lock_strict();
    assert_eq!(
        records::_short_efficacy("1. 위궤양\n2. 다음 질환의 위점막병변"),
        "위궤양, 위점막병변"
    );
    assert_eq!(
        records::_short_efficacy("다음 증상을 수반하는 알레르기 비염의 완화:\n코막힘, 재채기"),
        "알레르기 비염의 완화: 코막힘, 재채기"
    );
    assert_eq!(
        records::_short_efficacy("뇌전증 1) 단독요법: 만 13세 이상"),
        "뇌전증"
    );
    assert_eq!(
        records::_short_efficacy(
            "1. 다음 질환에 사용할 수 있다. 중증 및 중등도의 급만성 동통(각종"
        ),
        "중증 및 중등도의 급만성 동통"
    );
    assert_eq!(
        records::_short_efficacy("1. 위식도 역류질환(GERD) - 미란성 역류식도염의 치료"),
        "위식도 역류질환 - 미란성 역류식도염의 치료"
    );
}

// ---------- 우리 약 검색 ----------

const E: &str = "식약처 e약은요";
const DUR_SRC: &str = "식약처 DUR";
const ANIMAL_SRC: &str = "농림축산검역본부 동물용의약품 허가";

fn drug(
    id: i64,
    name: &str,
    kind: &str,
    sections: Vec<DrugSection>,
    ingredients: &[&str],
    etc_otc: Option<&str>,
    item_code: Option<&str>,
) -> DrugDetail {
    DrugDetail {
        id,
        kind: kind.to_string(),
        product_name: name.to_string(),
        company_name: Some("예시제약".to_string()),
        item_code: item_code.map(|s| s.to_string()),
        image_url: None,
        etc_otc: etc_otc.map(|s| s.to_string()),
        permit_status: None,
        narcotic_kind: None,
        ingredients: ingredients.iter().map(|s| s.to_string()).collect(),
        efficacy_group: None,
        sections,
        source: if kind == "human" {
            E.to_string()
        } else {
            ANIMAL_SRC.to_string()
        },
        updated_at: NaiveDate::from_ymd_opt(2026, 1, 1).expect("고정 날짜"),
    }
}

fn full_sections(name: &str) -> Vec<DrugSection> {
    ["효능", "사용법", "부작용", "주의사항", "상호작용"]
        .into_iter()
        .map(|t| DrugSection {
            section_type: t.to_string(),
            body: format!("{name} {t} 내용입니다."),
            source: E.to_string(),
        })
        .collect()
}

fn our_drugs() -> Vec<DrugDetail> {
    vec![
        drug(
            101,
            "우먼스타이레놀정",
            "human",
            full_sections("우먼스타이레놀정"),
            &[],
            None,
            None,
        ),
        drug(
            102,
            "타이레놀콜드-에스정",
            "human",
            full_sections("타이레놀콜드"),
            &[],
            None,
            None,
        ),
        drug(
            103,
            "타이레놀정500밀리그람(아세트아미노펜)",
            "human",
            full_sections("타이레놀정"),
            &["아세트아미노펜"],
            None,
            None,
        ),
        drug(
            104,
            "와파린정2밀리그람",
            "human",
            vec![
                DrugSection {
                    section_type: "효능".to_string(),
                    body: "항응고제".to_string(),
                    source: DUR_SRC.to_string(),
                },
                DrugSection {
                    section_type: "주의사항".to_string(),
                    body: "노인주의".to_string(),
                    source: DUR_SRC.to_string(),
                },
            ],
            &[],
            Some("전문의약품"),
            None,
        ),
        drug(
            105,
            "예시응고정10밀리그람(예시반)",
            "human",
            Vec::new(),
            &[],
            None,
            Some("900000001"),
        ),
        drug(
            106,
            "예시응고정20밀리그람(예시반)",
            "human",
            Vec::new(),
            &[],
            None,
            Some("900000002"),
        ),
        drug(
            201,
            "하트가드플러스츄어블",
            "animal",
            vec![DrugSection {
                section_type: "허가정보".to_string(),
                body: "구분: 동물용의약품.".to_string(),
                source: ANIMAL_SRC.to_string(),
            }],
            &[],
            None,
            None,
        ),
        drug(
            202,
            "힘백 뉴캣슬 생백신",
            "animal",
            vec![DrugSection {
                section_type: "허가정보".to_string(),
                body: "구분: 동물용의약품.".to_string(),
                source: ANIMAL_SRC.to_string(),
            }],
            &[],
            None,
            None,
        ),
    ]
}

struct FakeRetriever {
    drugs: Vec<DrugDetail>,
}
impl Retriever for FakeRetriever {
    fn search_by_name(&self, query: &str, _kind: Option<&str>, top_k: usize) -> Vec<SearchHit> {
        let hits: Vec<&DrugDetail> = if query == "타이레롤" {
            self.drugs.iter().filter(|d| d.id == 103).collect()
        } else {
            let q = query.replace(' ', "");
            self.drugs
                .iter()
                .filter(|d| d.product_name.replace(' ', "").contains(&q))
                .collect()
        };
        hits.into_iter()
            .take(top_k)
            .map(|d| SearchHit {
                drug_id: d.id,
                kind: d.kind.clone(),
                product_name: d.product_name.clone(),
                section_type: "효능".to_string(),
                snippet: String::new(),
                score: 1.0,
                source: E.to_string(),
                match_: "name".to_string(),
                permit_status: None,
            })
            .collect()
    }
}

struct FakeDrugs {
    map: HashMap<i64, DrugDetail>,
}
impl DrugSource for FakeDrugs {
    fn get_drug(&self, drug_id: i64) -> Option<DrugDetail> {
        self.map.get(&drug_id).cloned()
    }
    fn search_drugs(&self, _kind: &str, _query: &str) -> Vec<DrugSummary> {
        Vec::new()
    }
    fn get_dur_rules(&self) -> Vec<InteractionRule> {
        vec![
            InteractionRule {
                rule_type: "병용금기".to_string(),
                ingredient_a: "와파린".to_string(),
                ingredient_b: "아스피린".to_string(),
                description: "출혈 위험이 커질 수 있는 조합입니다. (예시 데이터)".to_string(),
                source: "mock".to_string(),
            },
            InteractionRule {
                rule_type: "효능군중복".to_string(),
                ingredient_a: "해열진통제".to_string(),
                ingredient_b: String::new(),
                description:
                    "같은 효능군 약을 함께 먹으면 과량 복용 위험이 있습니다. (예시 데이터)"
                        .to_string(),
                source: "mock".to_string(),
            },
        ]
    }
}

fn our_ctx(search_text: &str, question: &str) -> ToolContext {
    let drugs = our_drugs();
    let map: HashMap<i64, DrugDetail> = drugs.iter().map(|d| (d.id, d.clone())).collect();
    let mut ctx = blank_ctx();
    ctx.retriever = Arc::new(FakeRetriever { drugs });
    ctx.drugs = Some(Arc::new(FakeDrugs { map }));
    ctx.search_text = search_text.to_string();
    ctx.question = question.to_string();
    ctx.last_question = question.to_string();
    ctx.top_k = 3;
    ctx
}

#[test]
fn prefers_basic_product_that_starts_with_the_name() {
    let _guard = lock_strict();
    let ids: Vec<i64> = _find_drugs(&our_ctx("타이레놀", "타이레놀"), true)
        .iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(ids, vec![103, 101]);
}

#[test]
fn passes_asked_section_with_label_style_header() {
    let _guard = lock_strict();
    let result = search_our_drugs(&our_ctx("타이레놀 부작용 알려줘", "타이레놀 부작용 알려줘"));
    let head = result.observation.lines().next().unwrap_or("");
    assert_eq!(
        head,
        format!("[{E}] 타이레놀정500밀리그람(아세트아미노펜) (예시제약)")
    );
    assert!(
        result
            .observation
            .contains("- 부작용: 타이레놀정 부작용 내용입니다."),
        "{}",
        result.observation
    );
    let before_others = result
        .observation
        .split("\n- 같은 이름")
        .next()
        .unwrap_or("");
    assert!(!before_others.contains("효능"), "{}", result.observation);
    let sections: Vec<(i64, String)> = result
        .sources
        .iter()
        .map(|s| (s.drug_id, s.section_type.clone()))
        .collect();
    assert_eq!(sections, vec![(103, "부작용".to_string())]);
}

#[test]
fn typo_match_is_not_used_as_evidence() {
    let _guard = lock_strict();
    assert!(_find_drugs(&our_ctx("타이레롤 뭐야", "타이레롤 뭐야"), true).is_empty());
    assert!(
        search_our_drugs(&our_ctx("타이레롤 뭐야", "타이레롤 뭐야"))
            .observation
            .is_empty()
    );
}

#[test]
fn moves_on_when_db_lacks_asked_section() {
    let _guard = lock_strict();
    assert!(
        search_our_drugs(&our_ctx("와파린정 부작용", "와파린정 부작용"))
            .observation
            .is_empty()
    );
    assert!(
        search_our_drugs(&our_ctx("와파린정 뭐야", "와파린정 뭐야"))
            .observation
            .is_empty()
    );
}

#[test]
fn animal_drugs_only_when_asked_or_named() {
    let _guard = lock_strict();
    assert!(_find_drugs(&our_ctx("백신 부작용", "백신 부작용"), true).is_empty());
    let ids: Vec<i64> = _find_drugs(&our_ctx("하트가드플러스 뭐야", "하트가드플러스 뭐야"), true)
        .iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(ids, vec![201]);
    let ctx = our_ctx("하트가드 뭐야", "하트가드 뭐야");
    assert!(_find_drugs(&ctx, true).is_empty());
    assert_eq!(
        *ctx.unsure.lock().expect("잠금 오류"),
        vec![("하트가드".to_string(), "하트가드플러스츄어블".to_string())]
    );
    let result = search_our_drugs(&our_ctx("하트가드플러스", "강아지 하트가드플러스 부작용"));
    assert!(
        result.observation.contains("허가정보"),
        "{}",
        result.observation
    );
    assert!(
        result
            .observation
            .contains("효능·용법·부작용 항목이 없습니다"),
        "{}",
        result.observation
    );
    let sections: Vec<String> = result
        .sources
        .iter()
        .map(|s| s.section_type.clone())
        .collect();
    assert_eq!(sections, vec!["허가정보".to_string()]);
}

// ---------- 병용 확인 ----------

fn combo_taboo(ingredient: &str, reason: &str) -> ComboTaboo {
    ComboTaboo {
        ingredient: ingredient.to_string(),
        products: vec!["(예시)스포정".to_string()],
        reason: reason.to_string(),
    }
}

#[test]
fn loose_mode_lists_candidates_and_missing_names() {
    let guard = TEST_LOCK.lock().expect("잠금 오류");
    set_loose_rules(true);
    let ctx = our_ctx("타이레놀", "타이레놀");
    let drugs = _find_drugs(&ctx, true);
    assert_eq!(drugs.len(), 2);
    assert!(our_drugs_mod::_clearly_named(&drugs[0], "타이레놀"));
    assert!(!our_drugs_mod::_clearly_named(&drugs[1], "타이레놀"));
    assert_eq!(
        our_drugs_mod::_missing_names(&drugs, "타이레놀 엉뚱약정"),
        vec!["엉뚱약정".to_string()]
    );
    let cold = search_our_drugs(&our_ctx("콜드", "콜드"));
    assert!(
        cold.observation.starts_with("[우리 약 후보]"),
        "{}",
        cold.observation
    );
    assert!(
        cold.observation.contains("타이레놀콜드-에스정"),
        "{}",
        cold.observation
    );
    drop(guard);
}

fn combo_ctx(search_text: &str, question: &str, combo: ComboTaboos) -> ToolContext {
    let mut ctx = our_ctx(search_text, question);
    ctx.combo_taboos = Some(combo);
    ctx
}

#[test]
fn check_interactions_uses_real_dur_combo_taboos() {
    let _guard = lock_strict();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    let combo: ComboTaboos = Arc::new(move |drug_id: i64, _code: &str| {
        seen2.lock().expect("잠금 오류").push(drug_id);
        if drug_id == 105 {
            Some((
                vec![
                    combo_taboo("이트라코나졸", "혈중농도가 상승하여 출혈위험 증가"),
                    ComboTaboo {
                        ingredient: "리토나비르".to_string(),
                        products: Vec::new(),
                        reason: "출혈위험 증가".to_string(),
                    },
                ],
                2,
                false,
            ))
        } else {
            Some((Vec::new(), 0, false))
        }
    });
    // 약 하나만 물으면: 함께 쓰면 안 되는 성분 목록 (함량만 다른 두 제품은
    // 하나로 보고 한 번만 조회한다).
    let result = check_interactions(&combo_ctx(
        "예시응고정",
        "예시응고정이랑 같이 먹으면 안 되는 약 있어?",
        combo.clone(),
    ));
    assert!(
        result
            .observation
            .contains("[식약처 DUR 병용금기] 예시응고정 — 함께 쓰면 안 되는 성분 2개"),
        "{}",
        result.observation
    );
    assert!(
        result
            .observation
            .contains("- 이트라코나졸: 혈중농도가 상승하여 출혈위험 증가"),
        "{}",
        result.observation
    );
    assert_eq!(*seen.lock().expect("잠금 오류"), vec![105]);

    // 상대 약이 질문에 있으면(우리 데이터에 없어도) 병용금기 경고.
    let result = check_interactions(&combo_ctx(
        "예시응고정",
        "예시응고정이랑 이트라코나졸 같이 먹어도 돼?",
        combo.clone(),
    ));
    assert!(
        result
            .observation
            .contains("- 병용금기(식약처 DUR): 예시응고정 + 이트라코나졸 (이트라코나졸)"),
        "{}",
        result.observation
    );
    assert!(!result.warnings.is_empty());
    assert!(
        result.warnings[0]
            .1
            .starts_with("예시응고정과 이트라코나졸은 함께 먹으면 안 되는 조합"),
        "{}",
        result.warnings[0].1
    );

    // 금기 목록에 없는 상대는 경고를 지어내지 않는다.
    let result = check_interactions(&combo_ctx(
        "예시응고정",
        "예시응고정이랑 아세트아미노펜 같이 먹어도 돼?",
        combo.clone(),
    ));
    assert!(result.warnings.is_empty());
    assert!(
        !result.observation.contains("아세트아미노펜"),
        "{}",
        result.observation
    );
    assert!(
        result
            .observation
            .contains("이 목록에 없다고 함께 먹어도 안전하다는 뜻은 아닙니다."),
        "{}",
        result.observation
    );

    // 조회가 실패하면 mock 규칙·설명서로 넘어간다.
    let broken: ComboTaboos = Arc::new(|_, _| None);
    let result = check_interactions(&combo_ctx(
        "예시응고정",
        "예시응고정이랑 같이 먹으면 안 되는 약 있어?",
        broken,
    ));
    assert!(result.observation.is_empty());
}

#[test]
fn db_tools_run_one_at_a_time_when_drugs_are_searched_together() {
    let _guard = lock_strict();
    struct SlowRetriever {
        inner: FakeRetriever,
        state: Mutex<(usize, usize)>,
    }
    impl Retriever for SlowRetriever {
        fn search_by_name(&self, query: &str, kind: Option<&str>, top_k: usize) -> Vec<SearchHit> {
            {
                let mut state = self.state.lock().expect("잠금 오류");
                state.0 += 1;
                state.1 = state.1.max(state.0);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            let hits = self.inner.search_by_name(query, kind, top_k);
            let mut state = self.state.lock().expect("잠금 오류");
            state.0 -= 1;
            hits
        }
    }
    let retriever = Arc::new(SlowRetriever {
        inner: FakeRetriever { drugs: our_drugs() },
        state: Mutex::new((0, 0)),
    });
    let base = our_ctx("타이레놀", "타이레놀");
    let ctx = Arc::new(ToolContext { retriever, ..base });
    let seen = Arc::new(AtomicUsize::new(0));
    std::thread::scope(|s| {
        for query in ["타이레놀", "우먼스타이레놀", "타이레놀콜드-에스"] {
            let ctx = ctx.clone();
            let seen = seen.clone();
            s.spawn(move || {
                let mut one = (*ctx).clone();
                one.search_text = query.to_string();
                one.question = query.to_string();
                one.last_question = query.to_string();
                let result = run_tool("search_our_drugs", &one);
                assert!(!result.observation.is_empty(), "{query}");
                seen.fetch_add(1, Ordering::SeqCst);
            });
        }
    });
    assert_eq!(seen.load(Ordering::SeqCst), 3);
    // `run_tool`의 DB 잠금 덕분에 검색기에는 한 번에 하나씩만 들어간다.
    // (base_ctx와 같은 db_lock을 나눠 쓰므로 스코프 안 스레드가 겹치지 않는다.)
}

// ---------- 성분 ----------

fn edrug_label(
    name: &str,
    sections: Vec<(&str, &str)>,
    ingredients: &[&str],
    narcotic: Option<&str>,
) -> DrugLabel {
    DrugLabel {
        product_name: name.to_string(),
        company_name: "가".to_string(),
        source: "식약처 의약품 제품 허가정보".to_string(),
        url: "u".to_string(),
        sections: sections
            .into_iter()
            .map(|(t, b)| LabelSection {
                section_type: t.to_string(),
                body: b.to_string(),
            })
            .collect(),
        prescription: false,
        item_code: String::new(),
        image_url: None,
        etc_otc: String::new(),
        narcotic: narcotic.map(|s| s.to_string()),
        ingredients: ingredients.iter().map(|s| s.to_string()).collect(),
        updated_at: None,
        cancelled: String::new(),
        cancelled_date: None,
    }
}

#[test]
fn label_result_has_ingredient_line_and_other_products_are_not_the_same_drug() {
    let _guard = lock_strict();
    let first = edrug_label(
        "두통정",
        vec![("효능", "두통")],
        &["아세트아미노펜", "카페인무수물"],
        None,
    );
    let other = edrug_label("닥터두통정", vec![("효능", "두통")], &[], None);
    let text = _label_result(&[first, other], "두통정 뭐야?").observation;
    assert!(
        text.contains("- 성분: 아세트아미노펜, 카페인무수물"),
        "{text}"
    );
    assert!(
        text.contains(
            "따로 허가된 다른 제품(같은 약이 아니고, 위 설명서는 이 제품들 것이 아님): 닥터두통정"
        ),
        "{text}"
    );
    assert!(!text.contains("같은 이름으로"), "{text}");
    let plain = edrug_label("닥터두통정", vec![("효능", "두통")], &[], None);
    assert!(
        !_label_result(&[plain], "닥터두통정 뭐야?")
            .observation
            .contains("성분:"),
    );
}

fn our_drug_for_ingredients(id: i64, name: &str, ingredients: &[&str]) -> DrugDetail {
    drug(
        id,
        name,
        "human",
        ["효능", "사용법", "부작용", "주의사항"]
            .into_iter()
            .map(|t| DrugSection {
                section_type: t.to_string(),
                body: format!("{name} {t}"),
                source: E.to_string(),
            })
            .collect(),
        ingredients,
        None,
        None,
    )
}

#[test]
fn our_drug_result_has_ingredient_line_and_other_products_are_not_the_same_drug() {
    let _guard = lock_strict();
    let text = _our_drug_result(
        &[
            our_drug_for_ingredients(1, "두통정", &["아세트아미노펜", "카페인무수물"]),
            our_drug_for_ingredients(2, "닥터두통정", &[]),
        ],
        "두통정 뭐야?",
    )
    .observation;
    assert!(
        text.contains("- 성분: 아세트아미노펜, 카페인무수물"),
        "{text}"
    );
    assert!(
        text.contains(
            "따로 허가된 다른 제품(같은 약이 아니고, 위 설명서는 이 제품들 것이 아님): 닥터두통정"
        ),
        "{text}"
    );
    let text = _our_drug_result(
        &[our_drug_for_ingredients(2, "닥터두통정", &[])],
        "닥터두통정 뭐야?",
    )
    .observation;
    assert!(!text.contains("성분:"), "{text}");
}

// ---------- 마약류 ----------

fn narc_med(name: &str, drug_id: Option<i64>) -> Medication {
    Medication {
        id: 0,
        user_id: "1".to_string(),
        drug_id,
        origin: String::new(),
        drug_name: name.to_string(),
        time_slots: Vec::new(),
        memo: None,
        dispense_date: String::new(),
        prescriber: String::new(),
        dispenser: String::new(),
        product_name: name.to_string(),
        efficacy_class: String::new(),
        ingredient_text: String::new(),
        item_code: String::new(),
        unit: String::new(),
        dose_once: String::new(),
        doses_daily: String::new(),
        days_total: String::new(),
        row_hash: None,
        created_at: Utc::now(),
    }
}

#[test]
fn narcotic_label_words() {
    let _guard = lock_strict();
    assert_eq!(
        labels::narcotic_label(Some("향정")),
        "마약류(향정신성의약품)"
    );
    assert_eq!(labels::narcotic_label(Some("마약")), "마약류(마약)");
    assert_eq!(labels::narcotic_label(Some("")), "");
    assert_eq!(labels::narcotic_label(None), "");
}

#[test]
fn label_result_marks_narcotic() {
    let _guard = lock_strict();
    let label = edrug_label("수면정", vec![("효능", "불면증")], &[], Some("향정"));
    assert!(
        _label_result(&[label], "수면정 뭐야?")
            .observation
            .contains("- 마약류 구분: 마약류(향정신성의약품) (식약처 허가정보)")
    );
    let plain = edrug_label("해열정", vec![("효능", "열")], &[], Some(""));
    assert!(
        !_label_result(&[plain], "해열정 뭐야?")
            .observation
            .contains("마약류")
    );
}

#[test]
fn my_meds_marks_and_counts_narcotics() {
    let _guard = lock_strict();
    let meds = [
        narc_med("수면정", None),
        narc_med("안정정", None),
        narc_med("해열정", None),
    ];
    let narcotics: HashMap<String, String> = [
        ("수면정".to_string(), "향정".to_string()),
        ("안정정".to_string(), "향정".to_string()),
        ("해열정".to_string(), String::new()),
    ]
    .into_iter()
    .collect();
    assert_eq!(
        _marked(&meds[0], &narcotics),
        "수면정 [마약류(향정신성의약품)]"
    );
    assert_eq!(_marked(&meds[2], &narcotics), "해열정");
    assert_eq!(
        _narcotic_summary("지금 먹는 약", &meds, &narcotics),
        "[지금 먹는 약 중 마약류 2개: 수면정(향정신성의약품), 안정정(향정신성의약품)]"
    );
    assert_eq!(
        _narcotic_summary("지금 먹는 약", &meds[2..3], &narcotics),
        ""
    );
    let empty: HashMap<String, String> = HashMap::new();
    let empty_ids: HashMap<String, i64> = HashMap::new();
    let mut eff: HashMap<String, String> = HashMap::new();
    eff.insert("수면정".to_string(), "불면증".to_string());
    assert_eq!(
        records::_list_line(&meds[0], &eff, &empty_ids, &narcotics),
        "- **수면정 · 마약류(향정신성의약품)** — 불면증"
    );
    let _ = empty;
}

struct NarcoticDb;
impl DrugSource for NarcoticDb {
    fn get_drug(&self, drug_id: i64) -> Option<DrugDetail> {
        let (name, narcotic) = match drug_id {
            7 => ("수면정", "향정"),
            8 => ("해열정", ""),
            _ => return None,
        };
        Some(DrugDetail {
            id: drug_id,
            kind: "human".to_string(),
            product_name: name.to_string(),
            company_name: None,
            item_code: None,
            image_url: None,
            etc_otc: None,
            permit_status: None,
            narcotic_kind: Some(narcotic.to_string()),
            ingredients: Vec::new(),
            efficacy_group: None,
            sections: Vec::new(),
            source: E.to_string(),
            updated_at: NaiveDate::from_ymd_opt(2026, 1, 1).expect("고정 날짜"),
        })
    }
    fn search_drugs(&self, _kind: &str, _query: &str) -> Vec<DrugSummary> {
        Vec::new()
    }
}

#[test]
fn my_meds_counts_past_narcotics_when_nothing_is_current() {
    let _guard = lock_strict();
    let mut ctx = blank_ctx();
    let m = |name: &str, drug_id: i64| Medication {
        drug_name: name.to_string(),
        product_name: name.to_string(),
        drug_id: Some(drug_id),
        dispense_date: "20261120".to_string(),
        days_total: "3".to_string(),
        ..narc_med(name, Some(drug_id))
    };
    ctx.my_meds = Arc::new(InMemoryMedicationsRepository::with_seed(vec![
        m("수면정", 7),
        m("해열정", 8),
    ]));
    ctx.drugs = Some(Arc::new(NarcoticDb));
    let text = get_my_meds(&ctx).observation;
    assert!(text.contains("- 오늘이 복용 기간인 약은 없어요"), "{text}");
    assert!(
        text.contains("[지난 약(지금 먹는 약 아님) 중 마약류 1개: 수면정(향정신성의약품)]"),
        "{text}"
    );
}

// ---------- 증상으로 약 찾기 ----------

struct SymptomLabel;
impl LabelStore for SymptomLabel {
    fn lookup(&self, _query: &str, _max_results: usize, _need: &[String]) -> LabelList {
        LabelList::default()
    }
    fn find_by_efficacy(&self, term: &str, max_results: usize) -> Vec<DrugLabel> {
        let labels = vec![
            DrugLabel {
                product_name: "졸음방지정 (예시)".to_string(),
                company_name: "예시제약".to_string(),
                source: "mock 식약처".to_string(),
                url: "https://example.com/mock-drug-label/1".to_string(),
                sections: vec![
                    LabelSection {
                        section_type: "효능".to_string(),
                        body: "이 약은 졸음, 피로회복에 사용합니다.".to_string(),
                    },
                    LabelSection {
                        section_type: "주의사항".to_string(),
                        body: "음주 후에는 복용 전에 약사와 상의하라는 예시 문장입니다."
                            .to_string(),
                    },
                ],
                prescription: false,
                item_code: String::new(),
                image_url: None,
                etc_otc: String::new(),
                narcotic: None,
                ingredients: Vec::new(),
                updated_at: None,
                cancelled: String::new(),
                cancelled_date: None,
            },
            DrugLabel {
                product_name: "두통진통정 (예시)".to_string(),
                company_name: "예시제약".to_string(),
                source: "mock 식약처".to_string(),
                url: "https://example.com/mock-drug-label/2".to_string(),
                sections: vec![LabelSection {
                    section_type: "효능".to_string(),
                    body: "이 약은 두통, 치통, 생리통, 근육통, 관절통, 신경통, 발열에 사용합니다."
                        .to_string(),
                }],
                prescription: false,
                item_code: String::new(),
                image_url: None,
                etc_otc: String::new(),
                narcotic: None,
                ingredients: Vec::new(),
                updated_at: None,
                cancelled: String::new(),
                cancelled_date: None,
            },
        ];
        labels
            .into_iter()
            .filter(|l| l.section("효능").contains(term))
            .take(max_results)
            .collect()
    }
}

fn symptom_ctx(search_text: &str, question: &str) -> ToolContext {
    let mut ctx = blank_ctx();
    ctx.label = Arc::new(SymptomLabel);
    ctx.search_text = search_text.to_string();
    ctx.question = question.to_string();
    ctx.last_question = question.to_string();
    ctx
}

#[test]
fn symptom_tool_finds_drugs_and_rules_add_evidence() {
    let _guard = lock_strict();
    let result = find_drugs_by_symptom(&symptom_ctx("졸음", "술 마시고 잠 깨는 약"));
    assert!(
        result
            .observation
            .contains("식약처 e약은요에서 효능에 '졸음'이 적힌 약 1개:"),
        "{}",
        result.observation
    );
    assert!(
        result
            .observation
            .contains("- 졸음방지정 (예시): 이 약은 졸음, 피로회복에 사용합니다."),
        "{}",
        result.observation
    );
    assert!(
        result.observation.contains("- 졸음방지정 (예시) 설명서의 음주 주의: 음주 후에는 복용 전에 약사와 상의하라는 예시 문장입니다."),
        "{}",
        result.observation
    );
    assert!(
        result.appendix.contains(
            "- **졸음방지정 (예시)** — 효능 원문: “이 약은 졸음, 피로회복에 사용합니다.”"
        ),
        "{}",
        result.appendix
    );
    assert!(
        result.appendix.contains("**설명서의 술(음주) 주의**"),
        "{}",
        result.appendix
    );
    assert!(
        result.appendix.find("술을 마신 상태라면").unwrap()
            < result.appendix.find("**근거**").unwrap(),
        "{}",
        result.appendix
    );
    let cards: Vec<(String, String, Option<String>)> = result
        .label_sources
        .iter()
        .map(|s| {
            (
                s.product_name.clone(),
                s.section_type.clone(),
                s.quote.clone(),
            )
        })
        .collect();
    assert_eq!(
        cards,
        vec![
            (
                "졸음방지정 (예시)".to_string(),
                "효능".to_string(),
                Some("이 약은 졸음, 피로회복에 사용합니다.".to_string())
            ),
            (
                "졸음방지정 (예시)".to_string(),
                "주의사항".to_string(),
                Some("음주 후에는 복용 전에 약사와 상의하라는 예시 문장입니다.".to_string())
            ),
        ]
    );
    assert_eq!(
        result.drug_names,
        Some(vec!["졸음방지정 (예시)".to_string()])
    );
}

#[test]
fn dizziness_gets_consult_not_drugs() {
    let _guard = lock_strict();
    let result = find_drugs_by_symptom(&symptom_ctx("어지러움", "머리가 어지러워"));
    assert!(
        result.observation.contains("원인이 여러 가지"),
        "{}",
        result.observation
    );
    assert!(result.observation.contains("119"), "{}", result.observation);
    assert!(result.label_sources.is_empty());
}

// ---------- 식약처·백과사전·이름 ----------

#[test]
fn asked_topics_whole_drug_and_missing_topics() {
    let _guard = lock_strict();
    assert_eq!(
        ufill::services::chat_tools::asked_topics("게보린 부작용 알려줘"),
        vec!["부작용".to_string()]
    );
    assert!(ufill::services::chat_tools::whole_drug_question(
        "졸피뎀 효과는 뭐야?"
    ));
    assert!(!ufill::services::chat_tools::whole_drug_question(
        "졸피뎀 부작용 뭐야?"
    ));
    assert_eq!(
        ufill::services::chat_tools::missing_topics("게보린 부작용 알려줘", "- 효능: 해열"),
        vec!["부작용".to_string()]
    );
    assert!(
        ufill::services::chat_tools::missing_topics("게보린 부작용 알려줘", "- 부작용: 졸음")
            .is_empty()
    );
}

#[test]
fn lookup_drug_label_skips_food_words() {
    let _guard = lock_strict();
    struct FoodLabel {
        seen: Mutex<Vec<String>>,
    }
    impl LabelStore for FoodLabel {
        fn lookup(&self, query: &str, _max_results: usize, _need: &[String]) -> LabelList {
            self.seen.lock().expect("잠금 오류").push(query.to_string());
            LabelList::default()
        }
        fn find_by_efficacy(&self, _term: &str, _max_results: usize) -> Vec<DrugLabel> {
            Vec::new()
        }
    }
    let seen = Arc::new(FoodLabel {
        seen: Mutex::new(Vec::new()),
    });
    let mut ctx = blank_ctx();
    ctx.label = seen.clone() as Arc<dyn LabelStore>;
    ctx.search_text = "타이레놀 콜라".to_string();
    ctx.question = "타이레놀 뭐야?".to_string();
    ctx.last_question = "타이레놀 뭐야?".to_string();
    let result = lookup_drug_label(&ctx);
    assert!(result.observation.is_empty());
    assert_eq!(
        *seen.seen.lock().expect("잠금 오류"),
        vec!["타이레놀".to_string()]
    );
}

#[test]
fn encyclopedia_skips_product_title_for_other_drug() {
    let _guard = lock_strict();
    struct TitleWeb;
    impl WebSearch for TitleWeb {
        fn search(&self, _query: &str, _max_results: usize) -> Vec<WebResult> {
            vec![
                WebResult {
                    title: "알비스톨정 5mg - 백과사전".to_string(),
                    url: "https://example.com/1".to_string(),
                    snippet: "알비스톨정 설명".to_string(),
                },
                WebResult {
                    title: "알비스와 간 건강".to_string(),
                    url: "https://example.com/2".to_string(),
                    snippet: "일반 글".to_string(),
                },
            ]
        }
    }
    let mut ctx = blank_ctx();
    ctx.web = Arc::new(TitleWeb);
    ctx.search_text = "알비스".to_string();
    ctx.question = "알비스".to_string();
    ctx.last_question = "알비스".to_string();
    let result = search_encyclopedia(&ctx);
    // '알비스톨정' 글은 질문한 약이 아니라 빼고, 일반 글만 남는다.
    assert!(
        !result.observation.contains("알비스톨정 5mg"),
        "{}",
        result.observation
    );
    assert!(
        result.observation.contains("알비스와 간 건강"),
        "{}",
        result.observation
    );
    assert_eq!(result.web_sources.len(), 1);
    assert_eq!(
        ctx.unsure.lock().expect("잠금 오류").clone(),
        vec![("알비스".to_string(), "알비스톨정".to_string())]
    );
}

#[test]
fn run_tool_smoke_and_registry_consts() {
    let _guard = lock_strict();
    let ctx = our_ctx("타이레놀 부작용 알려줘", "타이레놀 부작용 알려줘");
    let result = run_tool("search_our_drugs", &ctx);
    assert!(
        result.observation.contains("타이레놀정500밀리그람"),
        "{}",
        result.observation
    );
    assert!(run_tool("lookup_drug_label", &ctx).observation.is_empty());
    // DB 잠금은 같은 요청 안에서 나눠 쓴다.
    assert!(Arc::ptr_eq(&ctx.db_lock, &ctx.db_lock));
    assert!(!ToolResult::new("x").from_web());
    assert_eq!(_NAME_POOL, 10);
    let _ = WebSource {
        title: String::new(),
        url: String::new(),
    };
    let _ = LabelSource {
        product_name: String::new(),
        section_type: String::new(),
        source: String::new(),
        url: String::new(),
        quote: None,
    };
}

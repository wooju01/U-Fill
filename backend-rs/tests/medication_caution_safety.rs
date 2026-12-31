//! 복용 주의 SQL 카탈로그 포팅: 저장 읽기·pending·메시지.
//!
//! mock 기반만 둔다 (실서버·실키·네트워크 금지). Python
//! `tests/test_medication_cautions.py`의 서비스 판정과 같은 메시지를 본다.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use ufill::repositories::medications::{InMemoryMedicationsRepository, MedicationsRepository};
use ufill::schemas::medications::Medication;
use ufill::services::medication_cautions::{
    EfficacyRead, FactRead, LimitsRead, Safety, SafetySource, TaboosRead, check_combinations,
    check_medications, check_medications_with,
};
use ufill::services::mock_clients::{DrugCatalog, MockDrugCatalog};
use ufill::services::repos::Medications;

fn med(
    id: i64,
    name: &str,
    dispense: &str,
    days: &str,
    dose_once: &str,
    doses_daily: &str,
    unit: &str,
) -> Medication {
    Medication {
        id,
        user_id: "1".to_string(),
        drug_id: None,
        origin: String::new(),
        drug_name: name.to_string(),
        time_slots: vec![],
        memo: None,
        dispense_date: dispense.to_string(),
        prescriber: String::new(),
        dispenser: String::new(),
        product_name: name.to_string(),
        efficacy_class: String::new(),
        ingredient_text: String::new(),
        item_code: String::new(),
        unit: unit.to_string(),
        dose_once: dose_once.to_string(),
        doses_daily: doses_daily.to_string(),
        days_total: days.to_string(),
        row_hash: None,
        created_at: chrono::Utc::now(),
    }
}

fn setup(names: Vec<Medication>) -> (Medications, DrugCatalog) {
    let mut mem = InMemoryMedicationsRepository::new();
    for m in names {
        mem.add(m);
    }
    (
        Medications::Mock(Arc::new(Mutex::new(mem))),
        DrugCatalog::Mock(MockDrugCatalog::new()),
    )
}

fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

fn code(day: NaiveDate) -> String {
    day.format("%Y%m%d").to_string()
}

#[tokio::test]
async fn 네가지주의가_파이썬과_같은_메시지() {
    let last = today();
    let (repo, catalog) = setup(vec![
        med(
            1,
            "해열진통정 500mg (예시)",
            &code(last - chrono::Duration::days(7)),
            "5",
            "3",
            "3",
            "1정",
        ),
        med(
            2,
            "종합감기시럽 (예시)",
            &code(last - chrono::Duration::days(5)),
            "5",
            "1",
            "3",
            "10mL/포",
        ),
        med(
            3,
            "수면정 (예시)",
            &code(last - chrono::Duration::days(29)),
            "30",
            "1",
            "1",
            "1정",
        ),
    ]);
    let body = check_medications(&repo, &catalog, "1").await.unwrap();
    let found: HashMap<_, _> = body
        .cautions
        .iter()
        .map(|c| (c.caution_type.as_str(), c))
        .collect();
    assert_eq!(
        found.keys().cloned().collect::<HashSet<_>>(),
        HashSet::from(["over_dose", "long_use", "narcotic", "same_ingredient"])
    );
    assert_eq!(found["over_dose"].basis, "하루 5,460mg · 기준 4,000mg");
    assert_eq!(found["over_dose"].source, "식약처 DUR 용량주의");
    assert!(
        found["over_dose"]
            .message
            .starts_with("하루에 먹는 양이 기준보다 많을 수 있어요. 약사와 확인해 보세요.")
    );
    assert_eq!(found["long_use"].basis, "이어서 30일 · 기준 28일");
    assert_eq!(found["long_use"].source, "식약처 DUR 투여기간주의");
    assert!(found["narcotic"].title.contains("향정신성의약품"));
    assert_eq!(
        found["same_ingredient"].source,
        "성분 비교 (식약처 허가정보)"
    );
    assert!(
        found["same_ingredient"]
            .message
            .contains("약사와 확인해 보세요.")
    );
    assert_eq!(body.med_count, 3);
    assert!(body.pending.is_empty());
}

#[tokio::test]
async fn 모르는약은_확인못함으로_죽지않음() {
    let (repo, catalog) = setup(vec![med(
        1,
        "없는약정",
        &code(today()),
        "3",
        "1",
        "3",
        "1정",
    )]);
    let body = check_medications(&repo, &catalog, "1").await.unwrap();
    assert!(body.cautions.is_empty());
    assert_eq!(body.unchecked.len(), 1);
    assert_eq!(
        body.unchecked[0].reason,
        "식약처 허가정보에서 찾지 못했어요."
    );
}

#[tokio::test]
async fn 용량모르면_확인못함으로() {
    let (repo, catalog) = setup(vec![med(
        1,
        "종합감기시럽 (예시)",
        &code(today()),
        "3",
        "",
        "",
        "",
    )]);
    let body = check_medications(&repo, &catalog, "1").await.unwrap();
    assert_eq!(body.unchecked.len(), 1);
    assert_eq!(
        body.unchecked[0].reason,
        "1회 양이나 하루 횟수를 알 수 없어 하루 용량은 확인하지 못했어요."
    );
}

#[tokio::test]
async fn 사람약아니면_건너뜀() {
    let mut m = med(
        1,
        "반려견 구충정 (예시)",
        &code(today()),
        "3",
        "1",
        "1",
        "1정",
    );
    m.drug_id = Some(11);
    let (repo, catalog) = setup(vec![m]);
    let body = check_medications(&repo, &catalog, "1").await.unwrap();
    assert!(body.cautions.is_empty());
    assert_eq!(body.unchecked.len(), 1);
    assert_eq!(
        body.unchecked[0].reason,
        "사람 약이 아니라 확인하지 않았어요."
    );
}

/// 전부 받는 중: 죽지 않고 pending으로 알린다.
struct AllPending;

impl SafetySource for AllPending {
    async fn find(&self, _: &str, _: &str, _: &str) -> FactRead {
        FactRead::Pending
    }
    async fn limits(&self) -> LimitsRead {
        LimitsRead::Pending
    }
    async fn combo_taboos(&self, _: &str) -> TaboosRead {
        TaboosRead::Pending
    }
    async fn efficacy_groups(&self, _: &str) -> EfficacyRead {
        EfficacyRead::Pending
    }
}

#[tokio::test]
async fn 받는중이면_pending으로_죽지않음() {
    let (repo, catalog) = setup(vec![med(
        1,
        "수면정 (예시)",
        &code(today()),
        "3",
        "1",
        "1",
        "1정",
    )]);
    let body = check_medications_with(&repo, &catalog, &AllPending, "1")
        .await
        .unwrap();
    assert_eq!(body.pending, vec!["수면정 (예시)".to_string()]);
    assert!(body.unchecked.is_empty());
    assert!(body.cautions.is_empty());
}

/// 기준 조회 실패: 아는 약도 기준 없음으로 알린다.
struct LimitsMissing;

impl SafetySource for LimitsMissing {
    async fn find(&self, insurance: &str, item: &str, name: &str) -> FactRead {
        Safety::Mock.find(insurance, item, name).await
    }
    async fn limits(&self) -> LimitsRead {
        LimitsRead::Missing
    }
    async fn combo_taboos(&self, item_code: &str) -> TaboosRead {
        Safety::Mock.combo_taboos(item_code).await
    }
    async fn efficacy_groups(&self, item_code: &str) -> EfficacyRead {
        Safety::Mock.efficacy_groups(item_code).await
    }
}

#[tokio::test]
async fn 기준없으면_확인못함으로() {
    let (repo, catalog) = setup(vec![med(
        1,
        "수면정 (예시)",
        &code(today()),
        "3",
        "1",
        "1",
        "1정",
    )]);
    let body = check_medications_with(&repo, &catalog, &LimitsMissing, "1")
        .await
        .unwrap();
    assert_eq!(body.unchecked.len(), 1);
    assert_eq!(
        body.unchecked[0].reason,
        "하루 용량·투여기간 기준을 불러오지 못했어요."
    );
}

#[tokio::test]
async fn 병용금기는_같은날만() {
    let last = today();
    let pair = vec![
        med(
            1,
            "항응고정 (예시)",
            &code(last - chrono::Duration::days(5)),
            "5",
            "",
            "",
            "",
        ),
        med(
            2,
            "소염진통정 (예시)",
            &code(last - chrono::Duration::days(1)),
            "3",
            "",
            "",
            "",
        ),
    ];
    let (repo, catalog) = setup(pair);
    let body = check_combinations(&repo, &catalog, "1").await.unwrap();
    assert_eq!(body.cautions.len(), 1);
    assert_eq!(body.cautions[0].caution_type, "taboo");
    assert!(
        body.cautions[0]
            .message
            .ends_with("의사나 약사에게 꼭 확인하세요.")
    );

    let apart = vec![
        med(
            1,
            "항응고정 (예시)",
            &code(last - chrono::Duration::days(20)),
            "3",
            "",
            "",
            "",
        ),
        med(
            2,
            "소염진통정 (예시)",
            &code(last - chrono::Duration::days(1)),
            "3",
            "",
            "",
            "",
        ),
    ];
    let (repo, catalog) = setup(apart);
    let body = check_combinations(&repo, &catalog, "1").await.unwrap();
    assert!(body.cautions.is_empty());
}

#[tokio::test]
async fn 효능군중복은_같은날만() {
    let last = today();
    let (repo, catalog) = setup(vec![
        med(
            1,
            "해열진통정 500mg (예시)",
            &code(last - chrono::Duration::days(5)),
            "5",
            "",
            "",
            "",
        ),
        med(
            2,
            "종합감기시럽 (예시)",
            &code(last - chrono::Duration::days(3)),
            "5",
            "",
            "",
            "",
        ),
    ]);
    let body = check_combinations(&repo, &catalog, "1").await.unwrap();
    assert_eq!(
        body.cautions
            .iter()
            .map(|c| c.caution_type.as_str())
            .collect::<Vec<_>>(),
        vec!["same_efficacy"]
    );
}

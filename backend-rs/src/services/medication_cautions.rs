//! 내 정보 '복용 주의'. Python `services/medication_cautions.py`의 대응이다.
//!
//! 최근 한 달 동안 하루라도 먹은 약에서 확인할 점을 찾는다 (AI는 쓰지 않음).
//! 판정은 규칙(하루 용량·투여기간, 조합)대로, 근거는 저장된 안전자료
//! (`StoredDrugSafety`: 30일 FRESH·24시간 NOT_FOUND·최대 4번)나 mock 자료다.
//! 받는 중인 약은 pending으로 알리고 기다리지 않는다. 키·자료가 없어도
//! 죽지 않고 확인 못 함(unchecked)·pending으로 알린다.
//!
//! 경고가 없어도 '안전하다'고 하지 않고, 확인하지 못한 약과 기준이 없는 약을 따로 알린다.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::NaiveDate;

use crate::{
    errors::AppError,
    providers::drug_safety::DrugFact as ProviderFact,
    repositories::drugs::compact_name,
    rules::{
        intake_limits::{
            DOSE_SOURCE, Dose, Limit, MedUse, PERIOD_SOURCE, Strength, parse_dose,
            route_of_product, same_day_groups,
        },
        interaction_rules::{
            DUR_DUPLICATE_NOTE, DUR_DUPLICATE_SOURCE, DuplicateHit, MedItem, SameIngredientHit,
            Taboo, find_group_duplicates, find_same_ingredients, find_taboo_hits,
        },
    },
    schemas::drugs::ComboTaboo,
    schemas::medication_cautions::{
        Caution, CautionCase, MedicationCautionsResponse, UncheckedDrug,
    },
    schemas::medications::Medication,
    services::{
        drug_safety_store::{ReadMiss, StoredDrugSafety},
        mock_clients::{DrugCatalog, SafetyClient},
        mock_data,
        repos::Medications,
    },
};

/// 주의 기간 (오늘 포함 30일).
const WINDOW_DAYS: i64 = 30;

/// 약사와 확인해 보세요.
const ASK: &str = "약사와 확인해 보세요.";
/// 식약처 허가정보 출처 표기.
const PERMIT_SOURCE: &str = "식약처 의약품 제품 허가정보";
/// 성분 비교 출처 표기 (Python과 같은 문장).
const SAME_INGREDIENT_SOURCE: &str = "성분 비교 (식약처 허가정보)";
/// 카탈로그에 없는 약.
const NOT_FOUND: &str = "식약처 허가정보에서 찾지 못했어요.";
/// 조회 실패 (Python `LOOKUP_FAILED`와 같은 문장).
const LOOKUP_FAILED: &str = "식약처가 제때 답하지 않아 확인하지 못했어요.";
/// 기준 목록 조회 실패 (Python과 같은 문장).
const LIMITS_FAILED: &str = "하루 용량·투여기간 기준을 불러오지 못했어요.";
/// 1회 양·횟수 모름.
const NO_DOSE: &str = "1회 양이나 하루 횟수를 알 수 없어 하루 용량은 확인하지 못했어요.";
/// 함량 모름.
const NO_STRENGTH: &str = "함량을 알 수 없어 하루 용량은 확인하지 못했어요.";
/// 염 표기 다름.
const UNSURE_SALT: &str = "성분 표기가 기준과 달라 하루 용량을 정확히 견주지 못했어요.";
/// 병용금기·효능군 조회 실패.
const COMBO_FAILED: &str = "병용금기·효능군을 확인하지 못했어요.";
/// 사람 약 아님.
const NOT_HUMAN: &str = "사람 약이 아니라 확인하지 않았어요.";

/// 마약류 구분별 (표시 이름, 안내 문장). Python `_NARCOTIC`과 같은 문장.
fn narcotic_kind(kind: &str) -> (String, String) {
    match kind {
        "향정" => (
            "향정신성의약품".to_string(),
            "의존이 생길 수 있어 나라에서 관리하는 약이에요. 처방받은 양과 기간을 지키고, 스스로 끊지 말고 의사와 상의하세요.".to_string(),
        ),
        "마약" => (
            "마약".to_string(),
            "의존이 생길 수 있어 나라에서 엄격히 관리하는 약이에요. 처방받은 양과 기간을 지키고, 스스로 끊지 말고 의사와 상의하세요.".to_string(),
        ),
        "한외마약" => (
            "한외마약".to_string(),
            "마약 성분이 적은 양 들어 있지만 마약류로는 관리하지 않는 약이에요. 정해진 양과 기간을 지켜 드세요.".to_string(),
        ),
        other => (other.to_string(), format!("나라에서 따로 관리하는 약이에요. {ASK}")),
    }
}

/// 복용 한 건과 그 제품의 식약처 자료.
struct Taken {
    /// 복용 기록 (같은 품목이면 key가 품목코드다).
    use_: MedUse,
    /// 품목코드·성분 함량·마약 구분. 못 찾은 약은 `None`이다.
    fact: Option<Fact>,
}

/// 제품 자료 한 건.
#[derive(Clone)]
struct Fact {
    item_code: String,
    strengths: Vec<Strength>,
    narcotic: String,
    /// 이름만으로는 함량이 여러 가지라 하나로 정하지 못함. 용량은 쓰지 않고 성분·마약류만 쓴다.
    strength_unknown: bool,
}

impl Fact {
    fn of_provider(fact: ProviderFact) -> Self {
        Self {
            item_code: fact.item_code,
            strengths: fact.strengths,
            narcotic: fact.narcotic,
            strength_unknown: fact.strength_unknown,
        }
    }

}

/// 제품 찾기 한 건의 읽기 결과 (Python `_look_up`의 저장·`_PENDING`·실패 구분).
pub enum FactRead {
    /// 찾음.
    Hit(ProviderFact),
    /// 저장에 없고 조회도 못 찾음 (Python: `None` 반환).
    Miss,
    /// 뒤에서 받는 중 (Python `_PENDING`).
    Pending,
    /// 조회 실패 (Python: 예외 → `LOOKUP_FAILED`).
    Failed,
}

/// 기준 목록 읽기 결과.
pub enum LimitsRead {
    /// 기준 목록.
    Hit(Vec<Limit>),
    /// 뒤에서 받는 중.
    Pending,
    /// 없거나 실패 (Python: `found.get("")`이 목록이 아님).
    Missing,
}

/// 병용금기 읽기 결과.
pub enum TaboosRead {
    /// 품목코드의 병용금기.
    Hit(Vec<ComboTaboo>),
    /// 뒤에서 받는 중.
    Pending,
    /// 없거나 실패.
    Missing,
}

/// 효능군 읽기 결과.
pub enum EfficacyRead {
    /// 품목코드의 효능군 이름들.
    Hit(Vec<String>),
    /// 뒤에서 받는 중.
    Pending,
    /// 없거나 실패.
    Missing,
}

/// 안전자료 읽기 자리. mock(예시)과 저장된 자료(`StoredDrugSafety`)를 같은 모양으로 쓴다.
///
/// Python `DrugSafetyProvider` 자리에 둔다: 조회 실패는 `Failed`·`Missing`으로
/// 알리고, 뒤에서 받는 중이면 `Pending`으로 알린다. 호출부는 어느 경우에도
/// 죽지 않고 unchecked·pending으로 알린다.
pub trait SafetySource {
    /// 보험코드 → 품목기준코드 → 제품명 순서로 한 건을 찾는다.
    async fn find(&self, insurance_code: &str, item_code: &str, name: &str) -> FactRead;
    /// 하루 용량·투여기간 기준 목록.
    async fn limits(&self) -> LimitsRead;
    /// 품목코드의 병용금기.
    async fn combo_taboos(&self, item_code: &str) -> TaboosRead;
    /// 품목코드의 효능군 이름들.
    async fn efficacy_groups(&self, item_code: &str) -> EfficacyRead;
    /// 전에 실패한 조회를 다시 시도할 수 있게 한다 (mock은 아무 일도 하지 않는다).
    fn forget_failures(&self) {}
}

/// 안전자료. mock이면 예시 자료, 저장이면 DB에 남긴 식약처 자료를 쓴다.
pub enum Safety<'a> {
    /// 예시 자료 (`SafetyClient`·`mock_data`).
    Mock,
    /// DB에 남기고 뒤에서 받는다 (Python `StoredDrugSafety`).
    Stored(&'a Arc<StoredDrugSafety>),
}

fn mock_provider_fact(item_code: &str, name: &str) -> Option<ProviderFact> {
    mock_data::mock_safety_facts()
        .into_iter()
        .find(|(code, pname, _, _)| code == item_code || pname == name)
        .map(|(code, pname, strengths, kind)| ProviderFact {
            item_code: code,
            product_name: pname,
            strengths: strengths
                .into_iter()
                .map(|(sname, mg, pers, scode)| Strength {
                    name: sname,
                    amount_mg: Some(mg),
                    pers,
                    code: scode,
                    as_name: String::new(),
                    as_mg: None,
                })
                .collect(),
            narcotic: kind.unwrap_or_default(),
            strength_unknown: false,
        })
}

fn mock_taboos(item_code: &str) -> Vec<ComboTaboo> {
    SafetyClient::combo_taboos(item_code)
        .into_iter()
        .map(|(ingredient, reason)| ComboTaboo {
            ingredient,
            ingredient_en: None,
            reason,
            products: Vec::new(),
        })
        .collect()
}

impl SafetySource for Safety<'_> {
    async fn find(&self, insurance_code: &str, item_code: &str, name: &str) -> FactRead {
        let _ = insurance_code;
        match self {
            Self::Mock => match mock_provider_fact(item_code, name) {
                Some(fact) => FactRead::Hit(fact),
                None => FactRead::Miss,
            },
            Self::Stored(stored) => match stored.find(insurance_code, item_code, name).await {
                Ok(Some(fact)) => FactRead::Hit(fact),
                Ok(None) => FactRead::Miss,
                Err(ReadMiss::Pending) => FactRead::Pending,
                Err(ReadMiss::Failed(_)) => FactRead::Failed,
            },
        }
    }

    async fn limits(&self) -> LimitsRead {
        match self {
            Self::Mock => LimitsRead::Hit(SafetyClient::limits()),
            Self::Stored(stored) => match stored.limits().await {
                Ok(limits) => LimitsRead::Hit(limits),
                Err(ReadMiss::Pending) => LimitsRead::Pending,
                Err(ReadMiss::Failed(_)) => LimitsRead::Missing,
            },
        }
    }

    async fn combo_taboos(&self, item_code: &str) -> TaboosRead {
        match self {
            Self::Mock => TaboosRead::Hit(mock_taboos(item_code)),
            Self::Stored(stored) => match stored.combo_taboos(item_code).await {
                Ok(taboos) => TaboosRead::Hit(taboos),
                Err(ReadMiss::Pending) => TaboosRead::Pending,
                Err(ReadMiss::Failed(_)) => TaboosRead::Missing,
            },
        }
    }

    async fn efficacy_groups(&self, item_code: &str) -> EfficacyRead {
        match self {
            Self::Mock => EfficacyRead::Hit(SafetyClient::efficacy_groups(item_code)),
            Self::Stored(stored) => match stored.efficacy_groups(item_code).await {
                Ok(groups) => EfficacyRead::Hit(groups),
                Err(ReadMiss::Pending) => EfficacyRead::Pending,
                Err(ReadMiss::Failed(_)) => EfficacyRead::Missing,
            },
        }
    }

    fn forget_failures(&self) {
        if let Self::Stored(stored) = self {
            stored.forget_failures();
        }
    }
}

/// 모은 복용 기록 (기간 안 약·이어 먹은 날을 셀 예전 약까지·확인 못 한 약·기준 목록).
/// 확인 못한 약은 (제품 키, 내용) 순서대로 둔다. 같은 제품이면 먼저 나온 것을 둔다.
struct Collected {
    taken: Vec<Taken>,
    everything: Vec<Taken>,
    unchecked: Vec<(String, UncheckedDrug)>,
    pending: Vec<String>,
    limits: LimitsRead,
}

/// 복용 시작일. 읽을 수 없으면 `None`이다.
fn start_of(med: &Medication) -> Option<NaiveDate> {
    let digits: String = med
        .dispense_date
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    NaiveDate::parse_from_str(digits.get(..8).unwrap_or(""), "%Y%m%d").ok()
}

/// 복용 기록을 판정용 값으로 바꾼다.
fn med_use_of(
    key: String,
    name: String,
    start: Option<NaiveDate>,
    days: i64,
    dose: Option<Dose>,
    strengths: Vec<Strength>,
) -> MedUse {
    MedUse {
        key,
        name,
        start,
        days,
        dose,
        strengths,
    }
}

/// 저장된 자료 읽기 (Python `_collect`). 제품 정보는 기간 안의 약만 조회하고,
/// 예전 약은 같은 제품이면 그 정보를 함께 쓴다.
/// 받는 중인 약은 pending, 못 찾은 약·실패한 조회는 unchecked로 알리고 죽지 않는다.
async fn collect_with<S: SafetySource>(
    repo: &Medications,
    catalog: &DrugCatalog,
    safety: &S,
    user_id: &str,
    first: NaiveDate,
    last: NaiveDate,
    with_limits: bool,
) -> Result<Collected, AppError> {
    let mut uses: Vec<MedUse> = Vec::new();
    // key → (심평원 보험코드, 품목기준코드, 이름). 순서는 먼저 나온 약부터 둔다.
    let mut queries: HashMap<String, (String, String, String)> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut unchecked: Vec<(String, UncheckedDrug)> = Vec::new();
    for med in repo.list(user_id).await? {
        let name = if med.drug_name.is_empty() {
            med.product_name.clone()
        } else {
            med.drug_name.clone()
        };
        let start = start_of(&med);
        if start.is_none() && !med.dispense_date.trim().is_empty() {
            continue; // 날짜를 읽을 수 없는 기록 (복용 요약과 같이 세지 않음)
        }
        let raw: String = med
            .days_total
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        let days = raw.parse::<i64>().unwrap_or(1).clamp(1, 3650);
        let key = compact_name(&name);
        let dose = parse_dose(
            &med.dose_once,
            &med.doses_daily,
            &med.unit,
            med.memo.as_deref().unwrap_or(""),
            med.time_slots.len(),
        );
        let use_ = med_use_of(key.clone(), name.clone(), start, days, dose, Vec::new());
        if use_.in_window(&first, &last) && !queries.contains_key(&key) {
            let drug = if let Some(id) = med.drug_id {
                catalog
                    .get_drug(id)
                    .await
                    .map_err(|_| AppError::internal())?
            } else {
                None
            };
            if drug.as_ref().is_some_and(|d| d.kind != "human") {
                push_unchecked(
                    &mut unchecked,
                    key.clone(),
                    UncheckedDrug {
                        name,
                        reason: NOT_HUMAN.to_string(),
                    },
                );
                continue;
            }
            queries.insert(
                key.clone(),
                (
                    med.item_code.trim().to_string(),
                    drug.as_ref()
                        .and_then(|d| d.item_code.clone())
                        .unwrap_or_default(),
                    name,
                ),
            );
            order.push(key);
        }
        uses.push(use_);
    }

    // 저장된 자료 읽기. 받는 중이면 pending, 실패한 것은 결과에 없다 (Python `_look_up`).
    let mut facts: HashMap<String, ProviderFact> = HashMap::new();
    let mut pending: Vec<String> = Vec::new();
    for key in &order {
        let (insurance, item_code, name) = &queries[key];
        match safety.find(insurance, item_code, name).await {
            FactRead::Hit(fact) => {
                facts.insert(key.clone(), fact);
            }
            FactRead::Miss => {
                push_unchecked(
                    &mut unchecked,
                    key.clone(),
                    UncheckedDrug {
                        name: name.clone(),
                        reason: NOT_FOUND.to_string(),
                    },
                );
            }
            FactRead::Pending => {
                pending.push(name.clone());
            }
            FactRead::Failed => {
                push_unchecked(
                    &mut unchecked,
                    key.clone(),
                    UncheckedDrug {
                        name: name.clone(),
                        reason: LOOKUP_FAILED.to_string(),
                    },
                );
            }
        }
    }
    let limits = if with_limits && !queries.is_empty() {
        safety.limits().await
    } else {
        LimitsRead::Missing
    };

    // 이름이 달라도(보험코드로 찾은 이름·사진에서 읽은 이름) 같은 품목이면 한 제품으로 본다.
    // 함량을 하나로 정하지 못한 약(`strength_unknown`)은 용량을 쓰지 않고 성분·마약류만 쓴다.
    let by_code: HashMap<String, Fact> = facts
        .values()
        .map(|f| (f.item_code.clone(), Fact::of_provider(f.clone())))
        .collect();
    let merged = crate::rules::intake_limits::arrange(
        &uses
            .into_iter()
            .map(|use_| {
                let fact = facts.get(&use_.key);
                let strengths = fact.map(|f| f.strengths.clone()).unwrap_or_default();
                let dose = match fact {
                    Some(f) if f.strength_unknown => None,
                    _ => use_.dose.clone(),
                };
                med_use_of(
                    fact.map(|f| f.item_code.clone())
                        .unwrap_or_else(|| use_.key.clone()),
                    use_.name.clone(),
                    use_.start,
                    use_.days,
                    dose,
                    strengths,
                )
            })
            .collect::<Vec<_>>(),
    );
    let mut taken = Vec::new();
    let mut everything = Vec::new();
    for use_ in merged {
        let fact = by_code.get(&use_.key).cloned();
        let item = Taken { use_, fact };
        if item.use_.in_window(&first, &last) {
            taken.push(Taken {
                use_: med_use_of(
                    item.use_.key.clone(),
                    item.use_.name.clone(),
                    item.use_.start,
                    item.use_.days,
                    item.use_.dose.clone(),
                    item.use_.strengths.clone(),
                ),
                fact: item.fact.clone(),
            });
        }
        everything.push(item);
    }
    Ok(Collected {
        taken,
        everything,
        unchecked,
        pending,
        limits,
    })
}

/// `4,500mg` 모양 (천 단위 쉼표·소수 셋째 자리까지, 끝 0은 뗀다).
fn mg(value: f64) -> String {
    let fixed = format!("{value:.3}");
    let (int, frac) = fixed.split_once('.').unwrap_or((fixed.as_str(), ""));
    let mut grouped = String::new();
    for (i, ch) in int.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let int: String = grouped.chars().rev().collect();
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{int}mg")
    } else {
        format!("{int}.{frac}mg")
    }
}

/// 판정 대상 약 목록 (이름·성분 이름들).
fn items_of(taken: &[&Taken]) -> Vec<MedItem> {
    taken
        .iter()
        .map(|t| MedItem {
            name: t.use_.name.clone(),
            ingredients: t
                .fact
                .as_ref()
                .map(|f| f.strengths.iter().map(|s| s.name.clone()).collect())
                .unwrap_or_default(),
            efficacy_group: None,
        })
        .collect()
}

/// 해당하는 약과 날. 먼저 나온 약부터 둔다.
fn case(names: Vec<String>, first: Option<NaiveDate>, last: Option<NaiveDate>) -> CautionCase {
    let mut drugs = Vec::new();
    for name in names {
        if !drugs.contains(&name) {
            drugs.push(name);
        }
    }
    CautionCase {
        drugs,
        first_date: first,
        last_date: last,
    }
}

/// 중복을 성분·효능군마다 모은다. 다른 날의 중복에 통째로 든 것은 뺀다
/// (A·B·C가 겹친 날과 A·B만 겹친 날).
fn by_group<T, F>(
    hits: Vec<(NaiveDate, NaiveDate, T)>,
    group: F,
) -> HashMap<String, Vec<CautionCase>>
where
    F: Fn(&T) -> String,
    T: HasItems,
{
    let mut sorted = hits;
    sorted.sort_by_key(|(_, _, hit)| std::cmp::Reverse(hit.item_names().len()));
    let mut out: HashMap<String, Vec<CautionCase>> = HashMap::new();
    for (begin, end, hit) in sorted {
        let cases = out.entry(group(&hit)).or_default();
        let names: HashSet<String> = hit.item_names().into_iter().collect();
        let holder = cases
            .iter_mut()
            .find(|c| names.iter().all(|n| c.drugs.contains(n)));
        match holder {
            None => cases.push(case(hit.item_names(), Some(begin), Some(end))),
            Some(found) => {
                if names.len() == found.drugs.len() {
                    // 다른 약이 끼거나 빠져 묶음만 달라진 날
                    found.first_date = Some(found.first_date.map_or(begin, |d| d.min(begin)));
                    found.last_date = Some(found.last_date.map_or(end, |d| d.max(end)));
                }
            }
        }
    }
    for cases in out.values_mut() {
        cases.sort_by_key(|c| c.first_date);
    }
    out
}

/// 묶음에 든 약 이름들.
trait HasItems {
    fn item_names(&self) -> Vec<String>;
}

impl HasItems for SameIngredientHit {
    fn item_names(&self) -> Vec<String> {
        self.item_names.clone()
    }
}

impl HasItems for DuplicateHit {
    fn item_names(&self) -> Vec<String> {
        self.item_names.clone()
    }
}

/// 이름 목록에서 먼저 나온 순서대로 중복을 뺀다.
fn dedup_names(names: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for name in names {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// 확인 못한 약 목록. 같은 제품이면 먼저 나온 것을 둔다 (Python `setdefault`).
fn push_unchecked(unchecked: &mut Vec<(String, UncheckedDrug)>, key: String, drug: UncheckedDrug) {
    if !unchecked.iter().any(|(k, _)| *k == key) {
        unchecked.push((key, drug));
    }
}

/// 순서대로 내용만 꺼낸다.
fn unchecked_values(unchecked: Vec<(String, UncheckedDrug)>) -> Vec<UncheckedDrug> {
    unchecked.into_iter().map(|(_, drug)| drug).collect()
}

/// 주의 기간 (오늘 포함 30일).
fn window() -> (NaiveDate, NaiveDate) {
    let last = chrono::Local::now().date_naive();
    (last - chrono::Duration::days(WINDOW_DAYS - 1), last)
}

fn taboo_of(taboo: &ComboTaboo) -> Taboo {
    Taboo {
        ingredient: taboo.ingredient.clone(),
        products: taboo.products.clone(),
        reason: taboo.reason.clone(),
    }
}

/// 하루 용량 초과·오래 복용·마약류·같은 성분 중복 (안전자료 자리를 받는다).
pub async fn check_medications_with<S: SafetySource>(
    repo: &Medications,
    catalog: &DrugCatalog,
    safety: &S,
    user_id: &str,
) -> Result<MedicationCautionsResponse, AppError> {
    let (first, last) = window();
    let collected = collect_with(repo, catalog, safety, user_id, first, last, true).await?;
    let known: Vec<&Taken> = collected
        .taken
        .iter()
        .filter(|t| t.fact.is_some())
        .collect();
    let known_uses: Vec<MedUse> = known
        .iter()
        .map(|t| {
            med_use_of(
                t.use_.key.clone(),
                t.use_.name.clone(),
                t.use_.start,
                t.use_.days,
                t.use_.dose.clone(),
                t.use_.strengths.clone(),
            )
        })
        .collect();
    let mut cautions: Vec<Caution> = Vec::new();
    let mut no_limit: Vec<String> = Vec::new();
    let mut unchecked = collected.unchecked;
    let mut pending = collected.pending;

    match &collected.limits {
        LimitsRead::Hit(limits) => {
            let doses =
                crate::rules::intake_limits::find_over_dose(&known_uses, limits, &first, &last);
            for hit in &doses.hits {
                let who = if hit.condition.is_empty() {
                    String::new()
                } else {
                    format!(" 이 기준은 '{}'에게 해당해요.", hit.condition)
                };
                cautions.push(Caution {
                    caution_type: "over_dose".to_string(),
                    title: format!("하루 용량 · {}", hit.ingredient),
                    cases: vec![case(hit.drugs.clone(), Some(hit.first), Some(hit.last))],
                    message: format!("하루에 먹는 양이 기준보다 많을 수 있어요. {ASK}{who}"),
                    basis: format!("하루 {} · 기준 {}", mg(hit.total_mg), mg(hit.limit_mg)),
                    source: DOSE_SOURCE.to_string(),
                });
            }
            let everything_uses: Vec<MedUse> = collected
                .everything
                .iter()
                .filter(|t| t.fact.is_some())
                .map(|t| {
                    med_use_of(
                        t.use_.key.clone(),
                        t.use_.name.clone(),
                        t.use_.start,
                        t.use_.days,
                        t.use_.dose.clone(),
                        t.use_.strengths.clone(),
                    )
                })
                .collect();
            let (periods, has_period) = crate::rules::intake_limits::find_long_use(
                &everything_uses,
                limits,
                &first,
                &last,
            );
            for hit in &periods {
                cautions.push(Caution {
                    caution_type: "long_use".to_string(),
                    title: format!("복용 기간 · {}", hit.ingredient),
                    cases: vec![case(hit.drugs.clone(), Some(hit.first), Some(hit.last))],
                    message: format!("이어서 먹는 기간이 기준보다 길 수 있어요. {ASK}"),
                    basis: format!("이어서 {}일 · 기준 {}일", hit.days, hit.limit_days),
                    source: PERIOD_SOURCE.to_string(),
                });
            }
            let mut covered: HashSet<String> = doses.covered.clone();
            covered.extend(has_period);
            for taken in &known {
                let use_ = &taken.use_;
                if !covered.contains(&use_.key) {
                    no_limit.push(use_.name.clone());
                } else if doses.covered.contains(&use_.key)
                    && use_
                        .dose
                        .as_ref()
                        .map(|dose| {
                            crate::rules::intake_limits::daily_strengths(
                                &use_.strengths,
                                dose,
                            )
                            .is_empty()
                        })
                        .unwrap_or(true)
                {
                    // 함량을 하나로 정하지 못한 약도 함량을 모르는 것으로 알린다.
                    let unknown = taken
                        .fact
                        .as_ref()
                        .is_some_and(|f| f.strength_unknown)
                        || use_.dose.is_some();
                    let reason = if unknown { NO_STRENGTH } else { NO_DOSE };
                    push_unchecked(
                        &mut unchecked,
                        use_.key.clone(),
                        UncheckedDrug {
                            name: use_.name.clone(),
                            reason: reason.to_string(),
                        },
                    );
                } else if doses.unsure.contains(&use_.name) {
                    push_unchecked(
                        &mut unchecked,
                        use_.key.clone(),
                        UncheckedDrug {
                            name: use_.name.clone(),
                            reason: UNSURE_SALT.to_string(),
                        },
                    );
                }
            }
        }
        LimitsRead::Pending => {
            pending.extend(known.iter().map(|t| t.use_.name.clone()));
        }
        LimitsRead::Missing => {
            for taken in &known {
                push_unchecked(
                    &mut unchecked,
                    taken.use_.key.clone(),
                    UncheckedDrug {
                        name: taken.use_.name.clone(),
                        reason: LIMITS_FAILED.to_string(),
                    },
                );
            }
        }
    }

    let mut narcotics: HashMap<String, Vec<&Taken>> = HashMap::new();
    for taken in &known {
        if taken.fact.as_ref().is_some_and(|f| !f.narcotic.is_empty()) {
            narcotics
                .entry(taken.fact.as_ref().expect("검사 통과").narcotic.clone())
                .or_default()
                .push(taken);
        }
    }
    let mut kinds: Vec<String> = narcotics.keys().cloned().collect();
    kinds.sort();
    for kind in kinds {
        let members = &narcotics[&kind];
        let (label, message) = narcotic_kind(&kind);
        let starts: Vec<NaiveDate> = members.iter().filter_map(|m| m.use_.start).collect();
        let ends: Vec<NaiveDate> = members.iter().filter_map(|m| m.use_.end()).collect();
        cautions.push(Caution {
            caution_type: "narcotic".to_string(),
            title: format!("마약류 구분 · {label}"),
            cases: vec![case(
                members.iter().map(|m| m.use_.name.clone()).collect(),
                starts.iter().min().copied(),
                ends.iter().max().copied(),
            )],
            message,
            basis: String::new(),
            source: PERMIT_SOURCE.to_string(),
        });
    }

    // 바르는 약·안약은 몸에 들어가는 양이 달라 같은 성분이어도 세지 않는다
    let inner: Vec<&Taken> = known
        .into_iter()
        .filter(|t| route_of_product(&t.use_.name) != "external")
        .collect();
    let inner_uses: Vec<MedUse> = inner
        .iter()
        .map(|t| {
            med_use_of(
                t.use_.key.clone(),
                t.use_.name.clone(),
                t.use_.start,
                t.use_.days,
                t.use_.dose.clone(),
                t.use_.strengths.clone(),
            )
        })
        .collect();
    let items = items_of(&inner);
    let grouped = by_group(
        same_day_groups(&inner_uses, &first, &last)
            .into_iter()
            .flat_map(|(begin, end, members)| {
                find_same_ingredients(
                    &members
                        .iter()
                        .map(|i| items[*i].clone())
                        .collect::<Vec<_>>(),
                )
                .into_iter()
                .map(move |hit| (begin, end, hit))
            })
            .collect(),
        |hit: &SameIngredientHit| hit.ingredient.clone(),
    );
    let mut ingredients: Vec<String> = grouped.keys().cloned().collect();
    ingredients.sort();
    for ingredient in ingredients {
        if let Some(cases) = grouped.get(&ingredient) {
            cautions.push(Caution {
                caution_type: "same_ingredient".to_string(),
                title: format!("같은 성분 · {ingredient}"),
                cases: cases.clone(),
                message: format!(
                    "같은 성분이 든 약을 같은 날 먹었어요. 그 성분을 생각보다 많이 먹게 될 수 있어요. {ASK}"
                ),
                basis: String::new(),
                source: SAME_INGREDIENT_SOURCE.to_string(),
            });
        }
    }

    let mut med_keys: Vec<String> = collected.taken.iter().map(|t| t.use_.key.clone()).collect();
    med_keys.sort();
    med_keys.dedup();
    Ok(MedicationCautionsResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        first_date: first,
        last_date: last,
        med_count: med_keys.len() as i64,
        cautions,
        unchecked: unchecked_values(unchecked),
        pending: dedup_names(pending),
        no_limit: dedup_names(no_limit),
    })
}

/// 하루 용량 초과·오래 복용·마약류·같은 성분 중복 (mock 예시 자료).
pub async fn check_medications(
    repo: &Medications,
    catalog: &DrugCatalog,
    user_id: &str,
) -> Result<MedicationCautionsResponse, AppError> {
    check_medications_with(repo, catalog, &Safety::Mock, user_id).await
}

/// 병용금기·효능군 중복. 같은 날 먹은 약끼리만 본다 (안전자료 자리를 받는다).
pub async fn check_combinations_with<S: SafetySource>(
    repo: &Medications,
    catalog: &DrugCatalog,
    safety: &S,
    user_id: &str,
) -> Result<MedicationCautionsResponse, AppError> {
    let (first, last) = window();
    let collected = collect_with(repo, catalog, safety, user_id, first, last, false).await?;
    let known: Vec<&Taken> = collected
        .taken
        .iter()
        .filter(|t| t.fact.is_some())
        .collect();
    let known_uses: Vec<MedUse> = known
        .iter()
        .map(|t| {
            med_use_of(
                t.use_.key.clone(),
                t.use_.name.clone(),
                t.use_.start,
                t.use_.days,
                t.use_.dose.clone(),
                t.use_.strengths.clone(),
            )
        })
        .collect();
    let groups = same_day_groups(&known_uses, &first, &last);
    let mut codes: HashSet<String> = HashSet::new();
    for (_, _, members) in &groups {
        for i in members {
            if let Some(taken) = known.get(*i)
                && taken.fact.as_ref().is_some_and(|f| !f.item_code.is_empty())
            {
                codes.insert(taken.use_.key.clone());
            }
        }
    }
    // 저장된 병용금기·효능군 읽기. 받는 중은 pending, 실패는 unchecked로 알린다.
    let mut sorted_codes: Vec<String> = codes.iter().cloned().collect();
    sorted_codes.sort();
    let mut taboos: HashMap<String, Vec<Taboo>> = HashMap::new();
    let mut efficacy: HashMap<String, Vec<String>> = HashMap::new();
    let mut waiting: HashSet<String> = HashSet::new();
    for code in &sorted_codes {
        match safety.combo_taboos(code).await {
            TaboosRead::Hit(rows) => {
                taboos.insert(code.clone(), rows.iter().map(taboo_of).collect());
            }
            TaboosRead::Pending => {
                waiting.insert(code.clone());
            }
            TaboosRead::Missing => {}
        }
        match safety.efficacy_groups(code).await {
            EfficacyRead::Hit(names) => {
                efficacy.insert(code.clone(), names);
            }
            EfficacyRead::Pending => {
                waiting.insert(code.clone());
            }
            EfficacyRead::Missing => {}
        }
    }
    let items = items_of(&known);
    // 먼저 본 짝부터 둔다 (Python dict 순서와 같다).
    let mut pairs: Vec<((String, String), Caution)> = Vec::new();
    for (begin, end, members) in &groups {
        for a in 0..members.len() {
            for b in (a + 1)..members.len() {
                let (i, j) = (members[a], members[b]);
                if known[i].use_.key == known[j].use_.key {
                    continue;
                }
                let pair = if known[i].use_.key < known[j].use_.key {
                    (known[i].use_.key.clone(), known[j].use_.key.clone())
                } else {
                    (known[j].use_.key.clone(), known[i].use_.key.clone())
                };
                if let Some(found) = pairs.iter_mut().find(|(key, _)| *key == pair) {
                    if let Some(first_case) = found.1.cases.first_mut() {
                        first_case.first_date =
                            Some(first_case.first_date.map_or(*begin, |d| d.min(*begin)));
                        first_case.last_date =
                            Some(first_case.last_date.map_or(*end, |d| d.max(*end)));
                    }
                    continue;
                }
                let pair_taboos = [
                    taboos.get(&known[i].use_.key).cloned(),
                    taboos.get(&known[j].use_.key).cloned(),
                ];
                let pair_items = [items[i].clone(), items[j].clone()];
                for hit in find_taboo_hits(&pair_items, &pair_taboos) {
                    let caution = Caution {
                        caution_type: "taboo".to_string(),
                        title: "병용금기".to_string(),
                        cases: vec![case(
                            vec![hit.item_a.clone(), hit.item_b.clone()],
                            Some(*begin),
                            Some(*end),
                        )],
                        message: format!(
                            "{}. 의사나 약사에게 꼭 확인하세요.",
                            hit.description.trim_end_matches('.')
                        ),
                        basis: format!("{} · {}", hit.ingredient_a, hit.ingredient_b),
                        source: hit.source.clone(),
                    };
                    if pairs.iter().all(|(key, _)| *key != pair) {
                        pairs.push((pair.clone(), caution));
                    }
                }
            }
        }
    }
    let mut cautions: Vec<Caution> = pairs.into_iter().map(|(_, c)| c).collect();

    let dup_grouped = by_group(
        groups
            .iter()
            .flat_map(|(begin, end, members)| {
                let group_items: Vec<MedItem> =
                    members.iter().map(|i| items[*i].clone()).collect();
                let group_names: Vec<Option<Vec<String>>> = members
                    .iter()
                    .map(|i| efficacy.get(&known[*i].use_.key).cloned())
                    .collect();
                find_group_duplicates(&group_items, &group_names)
                    .into_iter()
                    .map(|hit| (*begin, *end, hit))
                    .collect::<Vec<_>>()
            })
            .collect(),
        |hit: &DuplicateHit| hit.efficacy_group.clone(),
    );
    let mut efficacy_groups: Vec<String> = dup_grouped.keys().cloned().collect();
    efficacy_groups.sort();
    for group in efficacy_groups {
        if let Some(cases) = dup_grouped.get(&group) {
            cautions.push(Caution {
                caution_type: "same_efficacy".to_string(),
                title: format!("효능군 중복 · {group}"),
                cases: cases.clone(),
                message: format!("{DUR_DUPLICATE_NOTE} {ASK}"),
                basis: String::new(),
                source: DUR_DUPLICATE_SOURCE.to_string(),
            });
        }
    }
    let mut unchecked = collected.unchecked;
    let mut pending = collected.pending;
    for taken in &known {
        if waiting.contains(&taken.use_.key) {
            pending.push(taken.use_.name.clone());
        } else if codes.contains(&taken.use_.key)
            && (!taboos.contains_key(&taken.use_.key)
                || !efficacy.contains_key(&taken.use_.key))
        {
            push_unchecked(
                &mut unchecked,
                taken.use_.key.clone(),
                UncheckedDrug {
                    name: taken.use_.name.clone(),
                    reason: COMBO_FAILED.to_string(),
                },
            );
        }
    }

    let mut med_keys: Vec<String> = collected.taken.iter().map(|t| t.use_.key.clone()).collect();
    med_keys.sort();
    med_keys.dedup();
    Ok(MedicationCautionsResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        first_date: first,
        last_date: last,
        med_count: med_keys.len() as i64,
        cautions,
        unchecked: unchecked_values(unchecked),
        pending: dedup_names(pending),
        no_limit: Vec::new(),
    })
}

/// 병용금기·효능군 중복. 같은 날 먹은 약끼리만 본다 (mock 예시 자료).
pub async fn check_combinations(
    repo: &Medications,
    catalog: &DrugCatalog,
    user_id: &str,
) -> Result<MedicationCautionsResponse, AppError> {
    check_combinations_with(repo, catalog, &Safety::Mock, user_id).await
}

/// 약을 등록·수정한 직후 최근에 먹은 약 중 아직 없는 자료만 뒤에서 받게 한다.
/// 실패해도 등록은 그대로 둔다 (Python `prefetch`와 같다).
pub async fn prefetch_with<S: SafetySource>(
    repo: &Medications,
    catalog: &DrugCatalog,
    safety: &S,
    user_id: &str,
) {
    let (first, last) = window();
    if collect_with(repo, catalog, safety, user_id, first, last, true)
        .await
        .is_err()
    {
        tracing::warn!("복용 주의 자료를 미리 받지 못함");
    }
}

/// mock 예시 자료로 미리 받기 (아무 일도 하지 않는다).
pub async fn prefetch(repo: &Medications, catalog: &DrugCatalog, user_id: &str) {
    prefetch_with(repo, catalog, &Safety::Mock, user_id).await;
}

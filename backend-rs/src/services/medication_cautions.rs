//! 내 정보 '복용 주의'. Python `services/medication_cautions.py`의 대응이다.
//!
//! 최근 한 달 동안 하루라도 먹은 약에서 확인할 점을 찾는다 (AI는 쓰지 않음).
//! 판정은 규칙(하루 용량·투여기간, 조합)대로, 근거는 mock 자료(`SafetyClient`)로만
//! 계산한다. `DrugCatalog`이 mock이 아니면 501을 낸다 (실제 제공자는 5단계).
//!
//! 경고가 없어도 '안전하다'고 하지 않고, 확인하지 못한 약과 기준이 없는 약을 따로 알린다.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;

use crate::{
    errors::AppError,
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
    schemas::medication_cautions::{
        Caution, CautionCase, MedicationCautionsResponse, UncheckedDrug,
    },
    schemas::medications::Medication,
    services::{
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
/// 성분 비교 출처 표기.
const SAME_INGREDIENT_SOURCE: &str = "성분 비교 (우리 약 데이터·식약처 DUR 품목정보)";
/// 카탈로그에 없는 약.
const NOT_FOUND: &str = "식약처 허가정보에서 찾지 못했어요.";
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

/// 마약류 구분별 (표시 이름, 안내 문장).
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

/// 복용 한 건과 그 제품의 mock 자료.
struct Taken {
    /// 복용 기록 (같은 품목이면 key가 품목코드다).
    use_: MedUse,
    /// 품목코드·성분 함량·마약 구분. 못 찾은 약은 `None`이다.
    fact: Option<Fact>,
}

/// 제품 mock 자료 한 건.
#[derive(Clone)]
struct Fact {
    item_code: String,
    strengths: Vec<Strength>,
    narcotic: String,
}

/// 모은 복용 기록 (기간 안 약·이어 먹은 날을 셀 예전 약까지·확인 못 한 약·기준 목록).
/// 확인 못한 약은 (제품 키, 내용) 순서대로 둔다. 같은 제품이면 덮어쓴다.
struct Collected {
    taken: Vec<Taken>,
    everything: Vec<Taken>,
    unchecked: Vec<(String, UncheckedDrug)>,
    pending: Vec<String>,
    limits: Vec<Limit>,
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

/// 품목코드로 마약 구분을 찾는다 (mock 자료 그대로).
fn narcotic_of(item_code: &str) -> String {
    mock_data::mock_safety_facts()
        .into_iter()
        .find(|(code, _, _, _)| code == item_code)
        .and_then(|(_, _, _, kind)| kind)
        .unwrap_or_default()
}

/// mock 하루 용량·투여기간 기준 (`SafetyClient::limits` 그대로).
fn mock_limits() -> Vec<Limit> {
    SafetyClient::limits()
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

/// 기간 안에 먹은 약을 모은다. 제품 정보는 기간 안의 약만 조회하고,
/// 예전 약은 같은 제품이면 그 정보를 함께 쓴다.
async fn collect(
    repo: &Medications,
    catalog: &DrugCatalog,
    user_id: &str,
    first: NaiveDate,
    last: NaiveDate,
    with_limits: bool,
) -> Result<Collected, AppError> {
    let mut uses: Vec<MedUse> = Vec::new();
    // key → (심평원 보험코드, 품목기준코드, 이름)
    let mut queries: HashMap<String, (String, String, String)> = HashMap::new();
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
                key,
                (
                    med.item_code.trim().to_string(),
                    drug.as_ref()
                        .and_then(|d| d.item_code.clone())
                        .unwrap_or_default(),
                    name,
                ),
            );
        }
        uses.push(use_);
    }

    // mock 조회는 바로 답하므로 받는 중·실패가 없다. 못 찾은 약만 따로 알린다.
    let mut facts: HashMap<String, Fact> = HashMap::new();
    for (key, (_, item_code, name)) in &queries {
        if let Some((code, strengths)) = SafetyClient::find(item_code, name) {
            facts.insert(
                key.clone(),
                Fact {
                    item_code: code.clone(),
                    strengths,
                    narcotic: narcotic_of(&code),
                },
            );
        } else {
            push_unchecked(
                &mut unchecked,
                key.clone(),
                UncheckedDrug {
                    name: name.clone(),
                    reason: NOT_FOUND.to_string(),
                },
            );
        }
    }
    let limits = if with_limits && !queries.is_empty() {
        mock_limits()
    } else {
        vec![]
    };

    // 이름이 달라도(보험코드로 찾은 이름·사진에서 읽은 이름) 같은 품목이면 한 제품으로 본다
    let by_code: HashMap<String, Fact> = facts
        .values()
        .map(|f| (f.item_code.clone(), f.clone()))
        .collect();
    let merged = crate::rules::intake_limits::arrange(
        &uses
            .into_iter()
            .map(|use_| {
                let fact = facts.get(&use_.key);
                med_use_of(
                    fact.map(|f| f.item_code.clone())
                        .unwrap_or_else(|| use_.key.clone()),
                    use_.name.clone(),
                    use_.start,
                    use_.days,
                    use_.dose.clone(),
                    fact.map(|f| f.strengths.clone()).unwrap_or_default(),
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
        pending: Vec::new(),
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

/// 확인 못한 약 목록. 같은 제품이면 덮어쓴다 (먼저 나온 순서 유지).
fn push_unchecked(unchecked: &mut Vec<(String, UncheckedDrug)>, key: String, drug: UncheckedDrug) {
    if let Some(found) = unchecked.iter_mut().find(|(k, _)| *k == key) {
        found.1 = drug;
    } else {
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

/// mock 확인. SQL 카탈로그면 501이다 (실제 제공자는 5단계).
fn require_mock(catalog: &DrugCatalog) -> Result<(), AppError> {
    if catalog.is_mock() {
        Ok(())
    } else {
        Err(AppError::not_implemented(
            "복용 주의 확인은 DATA_GO_KR_API_KEY, DUR_API_URL, DUR_API_KEY 설정이 필요합니다.",
        ))
    }
}

/// 하루 용량 초과·오래 복용·마약류·같은 성분 중복.
pub async fn check_medications(
    repo: &Medications,
    catalog: &DrugCatalog,
    user_id: &str,
) -> Result<MedicationCautionsResponse, AppError> {
    require_mock(catalog)?;
    let (first, last) = window();
    let collected = collect(repo, catalog, user_id, first, last, true).await?;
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

    let doses =
        crate::rules::intake_limits::find_over_dose(&known_uses, &collected.limits, &first, &last);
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
        &collected.limits,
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
    for (_taken, use_) in known.iter().zip(known_uses.iter()) {
        if !covered.contains(&use_.key) {
            no_limit.push(use_.name.clone());
        } else if doses.covered.contains(&use_.key)
            && use_
                .dose
                .as_ref()
                .map(|dose| {
                    crate::rules::intake_limits::daily_strengths(&use_.strengths, dose).is_empty()
                })
                .unwrap_or(true)
        {
            // mock 자료는 함량을 항상 알 수 있다 (`strength_unknown` 없음).
            let reason = if use_.dose.is_some() {
                NO_STRENGTH
            } else {
                NO_DOSE
            };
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
        pending: collected.pending,
        no_limit: dedup_names(no_limit),
    })
}

/// 병용금기·효능군 중복. 같은 날 먹은 약끼리만 본다.
pub async fn check_combinations(
    repo: &Medications,
    catalog: &DrugCatalog,
    user_id: &str,
) -> Result<MedicationCautionsResponse, AppError> {
    require_mock(catalog)?;
    let (first, last) = window();
    let collected = collect(repo, catalog, user_id, first, last, false).await?;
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
    // mock 조회는 바로 답하므로 받는 중·실패가 없다.
    let mut taboos: HashMap<String, Vec<Taboo>> = HashMap::new();
    let mut efficacy: HashMap<String, Vec<String>> = HashMap::new();
    for code in &codes {
        taboos.insert(
            code.clone(),
            SafetyClient::combo_taboos(code)
                .into_iter()
                .map(|(ingredient, reason)| Taboo {
                    ingredient,
                    products: Vec::new(),
                    reason,
                })
                .collect(),
        );
        efficacy.insert(code.clone(), SafetyClient::efficacy_groups(code));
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
                let group_items: Vec<MedItem> = members.iter().map(|i| items[*i].clone()).collect();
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
    for taken in &known {
        if codes.contains(&taken.use_.key)
            && (!taboos.contains_key(&taken.use_.key) || !efficacy.contains_key(&taken.use_.key))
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
        pending: collected.pending,
        no_limit: Vec::new(),
    })
}

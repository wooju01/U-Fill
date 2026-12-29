//! F08 병용금기 + F09 효능군 중복 + 같은 성분 중복. 판정은 규칙으로 하고, AI는 설명만 한다.
//! Python `services/interactions.py`의 대응이다.
//!
//! 약 정보는 우리 약 카탈로그(`DrugCatalog`), 판정 근거는 식약처 DUR이다.
//! 같은 성분 중복은 성분 이름으로 판정한다.
//! 약 카탈로그가 mock이면(mock 테스트) mock 예시 규칙으로 판정한다 (같은 성분 중복은 그대로).
//! 실제 DUR API 조회는 5단계라, mock이 아닐 때는 조회 불가(키 없음)와 같이
//! 판정 없이 확인 못한 약으로만 알린다. 같은 성분 중복은 저장된 약 성분으로 판정한다.

use std::collections::HashSet;

use crate::{
    config::DISCLAIMER,
    errors::AppError,
    repositories::drugs::SqlDrugsRepository,
    rules::interaction_rules::{
        ContraindicationHit, DuplicateHit, MedItem, SameIngredientHit, find_contraindications,
        find_efficacy_duplicates, find_same_ingredients, ingredients_from_name,
    },
    schemas::interactions::{
        ContraindicationWarning, DuplicateWarning, InteractionResponse, SameIngredientWarning,
    },
    services::mock_clients::{DrugCatalog, DurLookups, LlmClient, MockDrugCatalog},
    state::AppState,
};

/// 판정 결과 묶음. Python `Judgement`와 같다.
pub struct Judgement {
    pub contraindications: Vec<ContraindicationHit>,
    pub duplicates: Vec<DuplicateHit>,
    pub same_ingredients: Vec<SameIngredientHit>,
    /// DUR로 확인하지 못한 약 이름 (품목기준코드 없음·동물용 약·조회 실패·DUR 설정 없음·약 데이터에 없음).
    pub unchecked: Vec<String>,
}

const SYSTEM: &str =
    "아래 DUR 판정 결과를 쉬운 말로 설명하라. 복용 중단·변경을 권하지 말고 전문가 상담을 안내하라.";
const NO_WARNING: &str = "식약처 DUR에서 확인된 병용금기·효능군 중복 경고와 같은 성분 중복이 없어요. \
    경고가 없다고 함께 먹어도 안전하다는 뜻은 아니니 의사나 약사와 상의하세요.";
const WARNING_FOUND: &str = "확인이 필요한 조합이 있어요. 먹던 약을 스스로 끊거나 바꾸지 말고, \
    함께 먹기 전에 의사나 약사와 꼭 상의하세요.";

fn catalog_of(state: &AppState) -> Result<DrugCatalog, AppError> {
    if state.settings.is_mock("drug_db") {
        Ok(DrugCatalog::Mock(MockDrugCatalog::new()))
    } else {
        let pool = state.pool.clone().ok_or_else(AppError::internal)?;
        Ok(DrugCatalog::Sql(SqlDrugsRepository::new(pool)))
    }
}

fn dur_of(state: &AppState) -> DurLookups {
    // Python `dur_lookups_dep`과 같은 순서: mock 먼저, 그 다음 키 없음.
    // 4단계는 실제 DUR 조회를 붙이지 않으므로 조회 함수 없이 둔다
    // (DUR 키가 없어 조회할 수 없을 때와 같다). 실제 조회는 5단계에서 붙인다.
    if state.settings.is_mock("drug_db") {
        DurLookups::mock()
    } else {
        DurLookups { mock: false }
    }
}

/// 약 번호들의 조합 경고. `missing_ok`면 약 데이터에 없는 번호는 오류 대신 확인 못 한 약으로 센다.
async fn judge(
    catalog: &DrugCatalog,
    dur: &DurLookups,
    drug_ids: &[i64],
    missing_ok: bool,
) -> Result<Judgement, AppError> {
    let mut seen = HashSet::new();
    let mut unchecked = Vec::new();
    let mut details = Vec::new();
    for drug_id in drug_ids {
        if !seen.insert(*drug_id) {
            continue;
        }
        match catalog.get_drug(*drug_id).await? {
            Some(detail) => details.push(detail),
            None if missing_ok => unchecked.push(format!("약 번호 {drug_id}")),
            None => {
                return Err(AppError::not_found_msg(format!(
                    "약을 찾을 수 없습니다: {drug_id}"
                )));
            }
        }
    }

    if dur.mock {
        let items: Vec<MedItem> = details
            .iter()
            .map(|d| MedItem {
                name: d.product_name.clone(),
                ingredients: d.ingredients.clone(),
                efficacy_group: d.efficacy_group.clone(),
            })
            .collect();
        let rules = catalog.dur_rules();
        return Ok(Judgement {
            contraindications: find_contraindications(&items, &rules),
            duplicates: find_efficacy_duplicates(&items, &rules),
            same_ingredients: find_same_ingredients(&items),
            unchecked,
        });
    }

    // 실제 DUR 조회를 붙이기 전이라 조회 함수가 모두 없는 것과 같다
    // (Python `judge`에서 `taboos`·`efficacy`·`ingredients`가 모두 `None`일 때).
    // 병용금기·효능군 중복은 판정하지 않고, 같은 성분 중복만 저장된 약 성분으로 판정한다.
    let items: Vec<MedItem> = details
        .iter()
        .map(|d| MedItem {
            name: d.product_name.clone(),
            ingredients: if d.ingredients.is_empty() {
                ingredients_from_name(&d.product_name)
            } else {
                d.ingredients.clone()
            },
            efficacy_group: d.efficacy_group.clone(),
        })
        .collect();
    let same_ingredients = find_same_ingredients(&items);
    for d in &details {
        unchecked.push(d.product_name.clone());
    }
    Ok(Judgement {
        contraindications: Vec::new(),
        duplicates: Vec::new(),
        same_ingredients,
        unchecked,
    })
}

/// 약 번호들의 조합 경고. HTTP 라우트가 없으므로 요약 서비스가 안에서 쓴다.
pub async fn judge_interactions(
    state: &AppState,
    drug_ids: &[i64],
    missing_ok: bool,
) -> Result<Judgement, AppError> {
    let catalog = catalog_of(state)?;
    let dur = dur_of(state);
    judge(&catalog, &dur, drug_ids, missing_ok).await
}

fn hit_lines(j: &Judgement) -> String {
    let mut lines = Vec::new();
    for h in &j.contraindications {
        lines.push(format!(
            "병용금기: {} + {} ({}·{}) — {}",
            h.item_a, h.item_b, h.ingredient_a, h.ingredient_b, h.description
        ));
    }
    for h in &j.duplicates {
        lines.push(format!(
            "효능군 중복({}): {}",
            h.efficacy_group,
            h.item_names.join(", ")
        ));
    }
    for h in &j.same_ingredients {
        lines.push(format!(
            "같은 성분 중복({}): {}",
            h.ingredient,
            h.item_names.join(", ")
        ));
    }
    lines.join("\n")
}

/// 조합 경고. `explain`이 거짓이면 AI를 부르지 않는다 (판정이 느려도 바로 보이게).
pub async fn check_interactions(
    state: &AppState,
    drug_ids: Vec<i64>,
    explain: bool,
) -> Result<InteractionResponse, AppError> {
    let catalog = catalog_of(state)?;
    let dur = dur_of(state);
    let j = judge(&catalog, &dur, &drug_ids, false).await?;
    let contraindications = j
        .contraindications
        .iter()
        .map(|h| ContraindicationWarning {
            drug_a: h.item_a.clone(),
            drug_b: h.item_b.clone(),
            ingredient_a: h.ingredient_a.clone(),
            ingredient_b: h.ingredient_b.clone(),
            description: h.description.clone(),
            source: h.source.clone(),
        })
        .collect();
    let duplicates = j
        .duplicates
        .iter()
        .map(|h| DuplicateWarning {
            efficacy_group: h.efficacy_group.clone(),
            drugs: h.item_names.clone(),
            description: h.description.clone(),
            source: h.source.clone(),
        })
        .collect();
    let same_ingredients = j
        .same_ingredients
        .iter()
        .map(|h| SameIngredientWarning {
            ingredient: h.ingredient.clone(),
            drugs: h.item_names.clone(),
            description: h.description.clone(),
            source: h.source.clone(),
        })
        .collect();
    let mut explanation = if j.contraindications.is_empty()
        && j.duplicates.is_empty()
        && j.same_ingredients.is_empty()
    {
        NO_WARNING.to_string()
    } else if explain {
        if !state.settings.is_mock("llm") {
            return Err(AppError::not_implemented("LLM 연동은 5단계에서 붙인다."));
        }
        LlmClient::generate(SYSTEM, &hit_lines(&j))
    } else {
        WARNING_FOUND.to_string()
    };
    if !j.unchecked.is_empty() {
        explanation.push_str(&format!(
            " 다음 약은 DUR로 확인하지 못했어요: {}.",
            j.unchecked.join(", ")
        ));
    }
    Ok(InteractionResponse {
        disclaimer: DISCLAIMER.to_string(),
        contraindications,
        duplicates,
        same_ingredients,
        unchecked: j.unchecked,
        explanation,
    })
}

//! F08 병용금기 + F09 효능군 중복 + 같은 성분 중복. 판정은 규칙으로 하고, AI는 설명만 한다.
//! Python `services/interactions.py`의 대응이다.
//!
//! 약 정보는 우리 약 카탈로그(`DrugCatalog`), 판정 근거는 식약처 DUR(병용금기·효능군중복)이다.
//! 같은 성분 중복은 성분 이름으로 규칙이 판정한다. 성분은 약 데이터 → (비어 있으면)
//! DUR 품목정보 → 제품명 괄호 순서로 얻는다.
//! 약 카탈로그가 mock이면(mock 테스트) mock 예시 규칙으로 판정한다 (같은 성분 중복은 그대로).
//! 실경로에서는 성분·효능군(DUR API만 부름)을 병용금기와 동시에 찾는다.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::{
    config::DISCLAIMER,
    errors::AppError,
    providers::{
        llm::make_llm,
        public_data::dur::{self, DurApiClient, make_dur_client},
    },
    repositories::drugs::SqlDrugsRepository,
    rules::interaction_rules::{
        ContraindicationHit, DuplicateHit, MedItem, SameIngredientHit, Taboo,
        find_contraindications, find_efficacy_duplicates, find_group_duplicates,
        find_same_ingredients, find_taboo_hits, ingredients_from_name,
    },
    schemas::{
        drugs::{ComboTaboo, DrugDetail},
        interactions::{
            ContraindicationWarning, DuplicateWarning, InteractionResponse, SameIngredientWarning,
        },
    },
    services::mock_clients::{DrugCatalog, DurLookups, MockDrugCatalog},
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

/// 품목기준코드별 DUR 조회 기억 (서버 메모리, 하루).
/// Python `dependencies.py`의 `_efficacy_cache`·`_ingredient_cache`와 같다.
static DUR_CACHE: LazyLock<Mutex<HashMap<String, (Instant, Vec<String>)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// 효능군·성분 기억이 유효한 시간 (Python `EFFICACY_TTL_SECONDS`와 같다).
const DUR_CACHE_TTL: Duration = Duration::from_secs(86400);

fn dur_cached(kind: &str, code: &str) -> Option<Vec<String>> {
    DUR_CACHE.lock().ok().and_then(|map| {
        map.get(&format!("{kind}:{code}")).and_then(|(at, value)| {
            if at.elapsed() < DUR_CACHE_TTL {
                Some(value.clone())
            } else {
                None
            }
        })
    })
}

fn dur_remember(kind: &str, code: &str, value: Vec<String>) {
    if let Ok(mut map) = DUR_CACHE.lock() {
        map.insert(format!("{kind}:{code}"), (Instant::now(), value));
    }
}

/// 저장·조회 묶음(`ComboTaboo`) → 판정용(`Taboo`).
fn taboo_list(items: &[ComboTaboo]) -> Vec<Taboo> {
    items
        .iter()
        .map(|c| Taboo {
            ingredient: c.ingredient.clone(),
            products: c.products.clone(),
            reason: c.reason.clone(),
        })
        .collect()
}

/// DUR API에서 병용금기를 받아 DB에 저장한다. 실패하면 `None` (확인 못한 약).
/// Python `make_combo_taboo_fetcher`의 `fetch`와 같다.
async fn fetch_and_store_taboos(
    sql: &SqlDrugsRepository,
    client: &DurApiClient,
    drug_id: i64,
    code: &str,
) -> Option<Vec<Taboo>> {
    let (rows, total) = match client.fetch_combo_taboos(code).await {
        Ok(done) => done,
        Err(e) => {
            tracing::warn!("DUR 병용금기 조회 실패 (drug_id={drug_id}): {}", e.message);
            return None;
        }
    };
    let items = dur::group_combo_taboos(&rows);
    let truncated = (rows.len() as i64) < total;
    // 저장에 실패하면 조회도 없었던 것으로 본다 (실패한 쿼리가 세션을 망가뜨릴 수 있음).
    if let Err(e) = sql
        .save_combo_taboos(drug_id, items.clone(), total, truncated)
        .await
    {
        tracing::warn!("DUR 병용금기 저장 실패 (drug_id={drug_id}): {e}");
        return None;
    }
    Some(taboo_list(&items))
}

/// 약마다 병용금기(상대 성분별 묶음). 조회 못 했으면 `None`.
/// Python `judge`의 병용금기 부분과 같다: DB 세션을 쓰므로 하나씩 순서대로 본다.
/// 저장된 게 있으면 DB에서, 없으면 DUR API를 불러 저장한다 (30일 지나면 다시 조회).
async fn fetch_taboos(
    sql: Option<&SqlDrugsRepository>,
    client: Option<&DurApiClient>,
    details: &[DrugDetail],
    codes: &[Option<String>],
) -> Vec<Option<Vec<Taboo>>> {
    let mut out = Vec::with_capacity(details.len());
    for (detail, code) in details.iter().zip(codes.iter()) {
        out.push(match (sql, client, code) {
            (Some(sql), Some(client), Some(code)) => match sql.get_combo_taboos(detail.id).await {
                Ok(Some((items, _, _))) => Some(taboo_list(&items)),
                Ok(None) => fetch_and_store_taboos(sql, client, detail.id, code).await,
                Err(e) => {
                    tracing::warn!("DUR 병용금기 저장 조회 실패 (drug_id={}): {e}", detail.id);
                    None
                }
            },
            _ => None,
        });
    }
    out
}

/// 약마다 성분: 약 데이터 → (비어 있으면) DUR 품목정보 → 제품명 괄호 속 성분.
/// 끝내 모르면 빈 값(비교하지 않음). Python `_ingredients`와 같다.
/// 공공 API만 부르므로 동시에 조회한다.
async fn resolve_ingredients(
    client: Option<&DurApiClient>,
    details: &[DrugDetail],
) -> Vec<Vec<String>> {
    // 같은 작업 안에서 함께 폴링한다 (스레드를 새로 내지 않음).
    futures_util::future::join_all(details.iter().map(|d| async move {
        if !d.ingredients.is_empty() {
            return d.ingredients.clone();
        }
        if d.kind != "human" {
            return ingredients_from_name(&d.product_name);
        }
        let code = d.item_code.as_deref().filter(|c| !c.is_empty());
        let (Some(code), Some(client)) = (code, client) else {
            return ingredients_from_name(&d.product_name);
        };
        if let Some(hit) = dur_cached("ingredients", code) {
            return if hit.is_empty() {
                ingredients_from_name(&d.product_name)
            } else {
                hit
            };
        }
        match client.fetch_ingredients(code).await {
            Ok(names) => {
                dur_remember("ingredients", code, names.clone());
                if names.is_empty() {
                    ingredients_from_name(&d.product_name)
                } else {
                    names
                }
            }
            // 성분 조회 실패는 저장 안 함. 제품명 괄호로 견준다.
            Err(e) => {
                tracing::warn!("DUR 성분 조회 실패 (품목기준코드={code}): {}", e.message);
                ingredients_from_name(&d.product_name)
            }
        }
    }))
    .await
}

/// 품목기준코드마다 DUR 효능군 이름들 (실패는 `None`). 공공 API만 부르므로 동시에 조회한다.
/// Python `_lookup_all`과 같다 (실패는 저장 안 함).
async fn lookup_efficacy(
    client: Option<&DurApiClient>,
    codes: &[Option<String>],
) -> Vec<Option<Vec<String>>> {
    futures_util::future::join_all(codes.iter().map(|code| async move {
        let code = code.as_deref()?;
        let client = client?;
        if let Some(hit) = dur_cached("efficacy", code) {
            return Some(hit);
        }
        match client.fetch_efficacy_groups(code).await {
            Ok(groups) => {
                dur_remember("efficacy", code, groups.clone());
                Some(groups)
            }
            Err(e) => {
                tracing::warn!("DUR 효능군 조회 실패 (품목기준코드={code}): {}", e.message);
                None
            }
        }
    }))
    .await
}

/// 약 번호들의 조합 경고. `missing_ok`면 약 데이터에 없는 번호는 오류 대신 확인 못 한 약으로 센다.
async fn judge(
    catalog: &DrugCatalog,
    dur: &DurLookups,
    state: &AppState,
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

    // 실제 DUR 조회. Python `judge`의 실경로와 같다: 성분·효능군(DUR API만 부름)은
    // 병용금기와 동시에 찾는다. DUR은 사람 약의 품목기준코드로만 찾는다.
    // 키가 없으면 조회 함수 없이 둔 것과 같아 확인 못한 약으로만 알린다.
    let sql = state.pool.clone().map(SqlDrugsRepository::new);
    let client = make_dur_client(&state.settings).ok();
    let codes: Vec<Option<String>> = details
        .iter()
        .map(|d| {
            if d.kind == "human" {
                d.item_code.clone().filter(|c| !c.is_empty())
            } else {
                None
            }
        })
        .collect();
    let (taboos, names, groups) = tokio::join!(
        fetch_taboos(sql.as_ref(), client.as_ref(), &details, &codes),
        resolve_ingredients(client.as_ref(), &details),
        lookup_efficacy(client.as_ref(), &codes),
    );
    let items: Vec<MedItem> = details
        .iter()
        .zip(&names)
        .map(|(d, n)| MedItem {
            name: d.product_name.clone(),
            ingredients: n.clone(),
            efficacy_group: d.efficacy_group.clone(),
        })
        .collect();
    let mut unchecked = unchecked;
    for ((d, taboo), group) in details.iter().zip(&taboos).zip(&groups) {
        if taboo.is_none() || group.is_none() {
            unchecked.push(d.product_name.clone());
        }
    }
    Ok(Judgement {
        contraindications: find_taboo_hits(&items, &taboos),
        duplicates: find_group_duplicates(&items, &groups),
        same_ingredients: find_same_ingredients(&items),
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
    judge(&catalog, &dur, state, drug_ids, missing_ok).await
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
    let j = judge(&catalog, &dur, state, &drug_ids, false).await?;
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
    // 설명이 있으면 AI가 판정 결과를 쉬운 말로 푼다 (Python `check_interactions`와 같다).
    // AI가 실패해도 판정은 그대로 두고 확인 안내 문장을 붙인다.
    let llm = make_llm(&state.settings, None);
    let mut explanation = if j.contraindications.is_empty()
        && j.duplicates.is_empty()
        && j.same_ingredients.is_empty()
    {
        NO_WARNING.to_string()
    } else if explain {
        match llm.generate(SYSTEM, &hit_lines(&j)).await {
            Ok(text) => text,
            Err(e) => {
                tracing::warn!("조합 경고 설명 실패: {}", e.message);
                WARNING_FOUND.to_string()
            }
        }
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

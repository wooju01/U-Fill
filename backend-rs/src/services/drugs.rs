//! 사람·동물·건강기능 약 조회 (F02·F03·F04). Python `services/drugs.py`의 대응이다.
//!
//! `resolve`는 이름 정확 일치(`ids_by_names`)로 먼저 찾고, 없으면 기본 이름으로
//! 공공 API(약 봉투와 같은 순서: 허가 → DUR → e약)에서 찾아 저장한 뒤 다시 찾는다.
//! 조회할 수 없거나 키가 없으면 `id` 없음으로 돌린다 (오류가 아니다).
//! 병용금기는 저장된 것이 있으면 쓰고, 없으면 DUR을 실시간으로 조회해 저장한다.
//! mock이거나 DUR 키가 없으면 501 안내를 낸다.

use std::collections::{HashMap, HashSet};
use std::future::Future;

use crate::{
    config::Settings,
    errors::AppError,
    providers::{
        drug_label::{self, DrugLabel},
        public_data::{FetchedDrug as ProviderDrug, dur, e_drug},
    },
    repositories::drugs::{SqlDrugsRepository, compact_name},
    schemas::{
        common::default_disclaimer,
        drugs::{
            ComboTaboo, ComboTabooResponse, DrugDetail, DrugDetailResponse, DrugIdsResponse,
            DrugListResponse, DrugResolveResponse,
        },
    },
    services::mock_clients::{DrugCatalog, MockDrugCatalog},
    state::AppState,
};

/// 병용금기 응답 출처. Python `COMBO_TABOO_SOURCE`와 같다.
pub const COMBO_TABOO_SOURCE: &str = "식약처 DUR 병용금기";
/// 공공 API에서 검색어 하나당 받을 최대 건수 (Python `ENVELOPE_FETCH_LIMIT`).
const ENVELOPE_FETCH_LIMIT: i64 = 30;

/// 약 카탈로그 고르기. `MOCK_DRUG_DB`면 예시 8개, 아니면 SQL(약 검색 데이터)이다.
fn catalog(state: &AppState) -> DrugCatalog {
    if state.settings.is_mock("drug_db") {
        DrugCatalog::Mock(MockDrugCatalog::new())
    } else {
        DrugCatalog::Sql(SqlDrugsRepository::new(
            state.pool.clone().expect("SQL 풀이 있어야 한다"),
        ))
    }
}

/// 약 목록. 검색어가 비면 전체다.
pub async fn search_drugs(
    state: &AppState,
    kind: &str,
    query: &str,
) -> Result<DrugListResponse, AppError> {
    let items = catalog(state).search_drugs(kind, query).await?;
    Ok(DrugListResponse {
        disclaimer: default_disclaimer(),
        kind: kind.to_string(),
        query: query.to_string(),
        total: items.len() as i64,
        items,
    })
}

/// 약 이름 → 약 번호. 앞뒤 공백을 떼고 빈 이름은 빼고 중복은 한 번만 찾는다.
/// 못 찾은 이름은 빠진다.
pub async fn find_drug_ids(
    state: &AppState,
    kind: &str,
    raw: Vec<String>,
) -> Result<DrugIdsResponse, AppError> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for name in &raw {
        let trimmed = name.trim().to_string();
        if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
            names.push(trimmed);
        }
    }
    let ids: HashMap<String, i64> = if names.is_empty() {
        HashMap::new()
    } else {
        catalog(state).ids_by_names(kind, &names).await?
    };
    Ok(DrugIdsResponse {
        disclaimer: default_disclaimer(),
        ids,
    })
}

/// 내 약 이름에서 규격·성분 괄호를 뗀 기본 이름
/// (예: 무코스타정(레바미피드)_(0.1g/1정) → 무코스타정). Python `base_drug_name`과 같다.
pub fn base_drug_name(name: &str) -> String {
    let base = name
        .split('(')
        .next()
        .unwrap_or(name)
        .trim()
        .trim_end_matches('_')
        .trim();
    if base.is_empty() {
        name.trim().to_string()
    } else {
        base.to_string()
    }
}

/// 정확 일치로 찾을 이름 후보 ([이름, 기본 이름], 중복 제거).
/// Python `resolve_drug_id`의 `names`와 같다.
pub fn resolve_names(name: &str) -> Vec<String> {
    let trimmed = name.trim().to_string();
    let base = base_drug_name(&trimmed);
    let mut names = vec![trimmed];
    if names[0] != base {
        names.push(base);
    }
    names
}

/// 약 이름 하나 → 약 번호. Python `resolve_drug_id`와 같은 순서다.
///
/// 먼저 후보 이름으로 찾아보고, 없으면 기본 이름으로 공공 API를 불러 저장한 뒤
/// 다시 찾는다. 조회 함수가 없거나 기본 이름이 두 글자 미만이면 `id` 없음으로
/// 돌린다. 조회 실패도 오류가 아니라 `id` 없음(`fetched`는 true)으로 돌린다.
pub async fn resolve_with<F, Fut, L, FutL>(
    name: &str,
    mut get_ids: F,
    lookup: Option<L>,
) -> Result<DrugResolveResponse, AppError>
where
    F: FnMut(Vec<String>) -> Fut,
    Fut: Future<Output = Result<HashMap<String, i64>, AppError>>,
    L: FnOnce(Vec<String>) -> FutL,
    FutL: Future<Output = Result<(), AppError>>,
{
    let names = resolve_names(name);
    let base = names.last().cloned().unwrap_or_default();
    let find = |ids: &HashMap<String, i64>| names.iter().find_map(|n| ids.get(n).copied());
    if let Some(id) = find(&get_ids(names.clone()).await?) {
        return Ok(DrugResolveResponse {
            disclaimer: default_disclaimer(),
            id: Some(id),
            fetched: false,
        });
    }
    let Some(lookup) = lookup else {
        return Ok(DrugResolveResponse {
            disclaimer: default_disclaimer(),
            id: None,
            fetched: false,
        });
    };
    if base.chars().count() < 2 {
        return Ok(DrugResolveResponse {
            disclaimer: default_disclaimer(),
            id: None,
            fetched: false,
        });
    }
    // 조회가 실패해도 오류를 내지 않고 재조회 결과(`id` 없음)로 돌린다.
    let _ = lookup(vec![base]).await;
    let id = find(&get_ids(names.clone()).await?);
    Ok(DrugResolveResponse {
        disclaimer: default_disclaimer(),
        id,
        fetched: true,
    })
}

/// 공공 API 실시간 조회를 쓸 수 있는지 (사람 약: 허가·DUR·e약 중 하나라도).
/// Python `envelope_lookup_dep`의 `apis` 빈 목록 조건과 같다.
fn lookup_available(settings: &Settings) -> bool {
    (!settings.drug_permit_api_url.is_empty() && !settings.data_go_kr_api_key.is_empty())
        || (!settings.dur_api_url.is_empty() && !settings.dur_api_key.is_empty())
        || (!settings.e_drug_api_url.is_empty() && !settings.data_go_kr_api_key.is_empty())
}

/// 허가정보 설명서를 적재와 같은 모양으로 바꾼다. Python `label_to_fetched`와 같다.
fn label_to_provider(label: &DrugLabel) -> ProviderDrug {
    let mut merged: Vec<(String, Vec<String>)> = Vec::new();
    for s in &label.sections {
        match merged.iter_mut().find(|(t, _)| t == &s.section_type) {
            Some((_, parts)) => parts.push(s.body.clone()),
            None => merged.push((s.section_type.clone(), vec![s.body.clone()])),
        }
    }
    ProviderDrug {
        item_code: label.item_code.clone(),
        product_name: label.product_name.clone(),
        company_name: if label.company_name.is_empty() {
            None
        } else {
            Some(label.company_name.clone())
        },
        image_url: label.image_url.clone(),
        updated_at: label.updated_at,
        sections: merged
            .into_iter()
            .map(
                |(section_type, bodies)| crate::schemas::drugs::DrugSection {
                    section_type,
                    body: bodies.join("\n"),
                    source: label.source.clone(),
                },
            )
            .collect(),
        ingredients: label.ingredients.clone(),
        efficacy_group: None,
        etc_otc: if label.etc_otc.is_empty() {
            None
        } else {
            Some(label.etc_otc.clone())
        },
        narcotic_kind: label.narcotic.clone(),
        permit_status: None,
    }
}

/// 받은 약 중 이 출처 정보가 아직 없는 것만 저장한다 (임베딩 없이, 제품명 검색에 곧장 나옴).
/// Python `drug_loader.fetch_and_save_by_name`·`save_fetched`와 같은 규칙이다.
async fn store_fetched(repo: &SqlDrugsRepository, found: Vec<ProviderDrug>, source: &str) -> usize {
    let mut saved = 0usize;
    for d in found {
        if d.item_code.is_empty() {
            continue;
        }
        // e약은요가 있는 약에는 허가정보를 넣지 않는다 (e약은요가 기본 정보).
        if source == drug_label::PERMIT_SOURCE
            && repo
                .has_source(&d.item_code, e_drug::SOURCE)
                .await
                .unwrap_or(true)
        {
            continue;
        }
        if repo.has_source(&d.item_code, source).await.unwrap_or(true) {
            continue;
        }
        let stored = match repo
            .sections_to_store(crate::ingest::to_repo_drug(d), source)
            .await
        {
            Ok(stored) => stored,
            Err(_) => continue,
        };
        if repo
            .save_drug("human", stored, source, vec![])
            .await
            .is_ok()
        {
            saved += 1;
        }
    }
    saved
}

/// 검색어 하나를 공공 API에서 찾아 저장한다. 앞에서 찾았으면 true.
/// 실패는 안에서 삼킨다 (다음 API로 간다). Python `envelope_lookup_dep.lookup`의 `store`와 같다.
async fn lookup_term(settings: &Settings, repo: &SqlDrugsRepository, term: &str) -> bool {
    // 1. 의약품 제품 허가정보 (약 수·내용이 가장 많음).
    if !settings.drug_permit_api_url.is_empty() && !settings.data_go_kr_api_key.is_empty() {
        match drug_label::make_permit_search(settings)
            .search_permit(term, ENVELOPE_FETCH_LIMIT)
            .await
        {
            Some(found) => {
                let labels: Vec<ProviderDrug> = found
                    .labels
                    .iter()
                    .filter(|l| !l.item_code.is_empty() && !l.sections.is_empty())
                    .map(label_to_provider)
                    .collect();
                // 허가가 끝난 바로 그 약을 찾았어도 다음으로 가지 않는다 (DUR 옛 정보 방지).
                let hit = !labels.is_empty()
                    || found
                        .cancelled
                        .iter()
                        .any(|c| compact_name(&c.product_name) == compact_name(term));
                store_fetched(repo, labels, drug_label::PERMIT_SOURCE).await;
                if hit {
                    return true;
                }
            }
            None => {} // 조회 실패 → 다음 API.
        }
    }
    // 2. DUR 품목정보 (e약은요에 없는 전문의약품 보강).
    if !settings.dur_api_url.is_empty() && !settings.dur_api_key.is_empty() {
        match dur::make_dur_client(settings) {
            Ok(client) => match client.search_by_name(term, ENVELOPE_FETCH_LIMIT).await {
                Ok(found) => {
                    let hit = !found.is_empty();
                    store_fetched(repo, found, dur::SOURCE).await;
                    if hit {
                        return true;
                    }
                }
                Err(_) => {} // 조회 실패 → 다음 API.
            },
            Err(_) => {}
        }
    }
    // 3. e약은요 (일반의약품).
    if !settings.e_drug_api_url.is_empty() && !settings.data_go_kr_api_key.is_empty() {
        match e_drug::make_e_drug_client(settings) {
            Ok(client) => match client.search_by_name(term, ENVELOPE_FETCH_LIMIT).await {
                Ok(found) => {
                    let hit = !found.is_empty();
                    store_fetched(repo, found, e_drug::SOURCE).await;
                    if hit {
                        return true;
                    }
                }
                Err(_) => {}
            },
            Err(_) => {}
        }
    }
    false
}

/// 약 봉투에서 읽은 이름이 DB에 없을 때 공공 API에서 찾아 저장한다.
/// 검색어마다 허가 → DUR → e약 순서로 앞에서 못 찾았을 때만 다음을 부른다.
/// Python `envelope_lookup_dep.lookup`의 대응이다 (임베딩 마무리는 적재 스크립트 몫).
pub async fn envelope_lookup(state: &AppState, terms: Vec<String>) -> Result<(), AppError> {
    let Some(pool) = state.pool.clone() else {
        return Ok(());
    };
    let repo = SqlDrugsRepository::new(pool);
    for term in &terms {
        lookup_term(&state.settings, &repo, term).await;
    }
    Ok(())
}

/// 약 이름 하나 → 약 번호. DB에 없으면 공공 API에서 찾아 저장한 뒤 다시 찾는다
/// (못 찾으면 `id` 없음, `fetched`는 공공 API를 불렀는지).
/// mock이거나 키가 없으면 DB만 보고 `id` 없음으로 돌린다.
pub async fn resolve_drug(state: &AppState, name: &str) -> Result<DrugResolveResponse, AppError> {
    let catalog = catalog(state);
    let mut get_ids = |names: Vec<String>| {
        let catalog = &catalog;
        async move { catalog.ids_by_names("human", &names).await }
    };
    if state.settings.is_mock("drug_db") || !lookup_available(&state.settings) {
        return resolve_with(
            name,
            &mut get_ids,
            None::<fn(Vec<String>) -> std::future::Ready<Result<(), AppError>>>,
        )
        .await;
    }
    resolve_with(
        name,
        &mut get_ids,
        Some(|terms| envelope_lookup(state, terms)),
    )
    .await
}

/// 약 상세. 없거나 종류가 다르면 404다.
pub async fn get_drug_detail(
    state: &AppState,
    kind: &str,
    drug_id: i64,
) -> Result<DrugDetailResponse, AppError> {
    let found = catalog(state).get_drug(drug_id).await?;
    match found {
        Some(drug) if drug.kind == kind => Ok(DrugDetailResponse {
            disclaimer: default_disclaimer(),
            item: drug,
        }),
        _ => Err(AppError::not_found_msg(format!(
            "약을 찾을 수 없습니다: {drug_id}"
        ))),
    }
}

/// 병용금기 조회 문지기. mock이거나 DUR 키가 없으면 501이다.
pub fn check_combo_ready(state: &AppState) -> Result<(), AppError> {
    if state.settings.is_mock("drug_db")
        || state.settings.dur_api_url.is_empty()
        || state.settings.dur_api_key.is_empty()
    {
        return Err(AppError::not_implemented(
            "병용금기 조회는 DUR API 설정(DUR_API_URL, DUR_API_KEY)이 필요합니다.",
        ));
    }
    Ok(())
}

/// 병용금기 하나. Python `get_combo_taboos`와 같은 순서다.
///
/// 사람 약이 아니면 404, 품목기준코드가 없으면 빈 목록이다.
/// 조회 함수가 없으면 빈 목록으로 돌린다 (키 없음은 문지기에서 501).
pub async fn get_combo_taboos_with<D, FutD, F, FutF>(
    drug_id: i64,
    get_drug: D,
    fetch: Option<F>,
) -> Result<ComboTabooResponse, AppError>
where
    D: FnOnce(i64) -> FutD,
    FutD: Future<Output = Result<Option<DrugDetail>, AppError>>,
    F: FnOnce(i64, String) -> FutF,
    FutF: Future<Output = Result<(Vec<ComboTaboo>, i64, bool), AppError>>,
{
    let drug = get_drug(drug_id).await?;
    let Some(drug) = drug.filter(|d| d.kind == "human") else {
        return Err(AppError::not_found_msg(format!(
            "약을 찾을 수 없습니다: {drug_id}"
        )));
    };
    let code = drug.item_code.clone().filter(|c| !c.is_empty());
    let (items, total_rows, truncated) = match (code, fetch) {
        (Some(code), Some(fetch)) => fetch(drug_id, code).await?,
        _ => (Vec::new(), 0, false),
    };
    Ok(ComboTabooResponse {
        disclaimer: default_disclaimer(),
        drug_id,
        item_code: drug.item_code.clone(),
        source: COMBO_TABOO_SOURCE.to_string(),
        total_rows,
        truncated,
        items,
    })
}

/// DUR 병용금기 실시간 조회. 저장된 것이 있으면 쓰고 (30일 지나면 다시 조회),
/// 없으면 DUR API를 불러 저장한다. Python `make_combo_taboo_fetcher`의 `fetch`와 같다.
async fn combo_fetch(
    pool: &sqlx::PgPool,
    settings: &Settings,
    drug_id: i64,
    item_code: String,
) -> Result<(Vec<ComboTaboo>, i64, bool), AppError> {
    let repo = SqlDrugsRepository::new(pool.clone());
    if let Some(saved) = repo
        .get_combo_taboos(drug_id)
        .await
        .map_err(|_| AppError::internal())?
    {
        return Ok(saved);
    }
    let (rows, total) = dur::make_dur_client(settings)?
        .fetch_combo_taboos(&item_code)
        .await?;
    let items = dur::group_combo_taboos(&rows);
    let truncated = (rows.len() as i64) < total;
    repo.save_combo_taboos(drug_id, items.clone(), total, truncated)
        .await
        .map_err(|_| AppError::internal())?;
    Ok((items, total, truncated))
}

/// 병용금기 조회. 저장된 것이 있으면 쓰고, 없으면 DUR을 실시간으로 조회해 저장한다.
/// mock이거나 DUR 키가 없으면 501 안내다.
pub async fn get_combo_taboos(
    state: &AppState,
    drug_id: i64,
) -> Result<ComboTabooResponse, AppError> {
    check_combo_ready(state)?;
    let pool = state.pool.clone().ok_or_else(AppError::internal)?;
    let repo = SqlDrugsRepository::new(pool.clone());
    let settings = state.settings.clone();
    get_combo_taboos_with(
        drug_id,
        |id| {
            let repo = &repo;
            async move { repo.get_drug(id).await.map_err(|_| AppError::internal()) }
        },
        Some(|id, code| async move { combo_fetch(&pool, &settings, id, code).await }),
    )
    .await
}

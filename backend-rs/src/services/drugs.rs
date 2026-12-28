//! 사람·동물·건강기능 약 조회 (F02·F03·F04). Python `services/drugs.py`의 대응이다.
//!
//! 4단계는 약 카탈로그(`DrugCatalog`)에서만 읽는다. `resolve`는 이름 정확
//! 일치(`ids_by_names`)로만 풀고, 못 찾으면 `id` 없음·`fetched` 거짓으로
//! 돌린다 (실제 낱알 API 조회는 5단계라 `lookup=None` 경로와 같다).
//! 병용금기 실제 조회도 5단계라 mock이거나 DUR 키가 없으면 501을 낸다.

use std::collections::{HashMap, HashSet};

use crate::{
    errors::AppError,
    repositories::drugs::SqlDrugsRepository,
    schemas::{
        common::default_disclaimer,
        drugs::{
            ComboTabooResponse, DrugDetailResponse, DrugIdsResponse, DrugListResponse,
            DrugResolveResponse,
        },
    },
    services::mock_clients::{DrugCatalog, MockDrugCatalog},
    state::AppState,
};

/// 약 카탈로그 고르기. `MOCK_DRUG_DB`면 예시 8개, 아니면 SQL(약 검색 데이터).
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

/// 약 이름 하나 → 약 번호. 정확히 일치하는 이름만 찾는다.
/// 없으면 `id` 없음으로 돌린다 (공공 API 조회는 5단계).
pub async fn resolve_drug(state: &AppState, name: &str) -> Result<DrugResolveResponse, AppError> {
    let trimmed = name.trim().to_string();
    let ids = catalog(state)
        .ids_by_names("human", std::slice::from_ref(&trimmed))
        .await?;
    Ok(DrugResolveResponse {
        disclaimer: default_disclaimer(),
        id: ids.get(&trimmed).copied(),
        fetched: false,
    })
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

/// 병용금기 조회 문지기. mock이거나 DUR 키가 없으면 501이다 (실제 조회는 5단계).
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

/// 병용금기 조회 뼈대. 4단계에서는 문지기까지만 두고 실제 조회는 5단계다.
pub async fn get_combo_taboos(
    state: &AppState,
    drug_id: i64,
) -> Result<ComboTabooResponse, AppError> {
    check_combo_ready(state)?;
    let found = catalog(state).get_drug(drug_id).await?;
    match found {
        Some(drug) if drug.kind == "human" => Err(AppError::not_implemented_yet()),
        _ => Err(AppError::not_found_msg(format!(
            "약을 찾을 수 없습니다: {drug_id}"
        ))),
    }
}

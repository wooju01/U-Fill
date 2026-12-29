//! 약·음식 주의 정보 (F10). Python `services/foods.py`의 대응이다.

use crate::{
    errors::AppError,
    repositories::drugs::SqlDrugsRepository,
    schemas::{common::default_disclaimer, foods::FoodsResponse},
    services::mock_clients::{DrugCatalog, MockDrugCatalog},
    state::AppState,
};

/// 약 카탈로그 고르기. `MOCK_DRUG_DB`면 예시 자료, 아니면 SQL.
fn catalog(state: &AppState) -> DrugCatalog {
    if state.settings.is_mock("drug_db") {
        DrugCatalog::Mock(MockDrugCatalog::new())
    } else {
        DrugCatalog::Sql(SqlDrugsRepository::new(
            state.pool.clone().expect("SQL 풀이 있어야 한다"),
        ))
    }
}

/// 약·음식 주의 목록. 약이 없으면 404다.
pub async fn get_food_cautions(state: &AppState, drug_id: i64) -> Result<FoodsResponse, AppError> {
    let catalog = catalog(state);
    if catalog.get_drug(drug_id).await?.is_none() {
        return Err(AppError::not_found_msg(format!(
            "약을 찾을 수 없습니다: {drug_id}"
        )));
    }
    Ok(FoodsResponse {
        disclaimer: default_disclaimer(),
        drug_id,
        items: catalog.get_food_cautions(drug_id).await?,
    })
}

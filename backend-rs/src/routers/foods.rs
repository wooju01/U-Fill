//! F10 약·음식 주의 정보. Python `routers/foods.py`의 대응이다.
//!
//! 로그인 필수라 보호 라우터에 둔다 (`Extension<AuthContext>`로 받는다).

use std::collections::HashMap;

use axum::{
    Extension,
    extract::{Query, State},
    response::Json,
    routing::get,
};
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext, errors::AppError, schemas::foods::FoodsResponse, services::foods as service,
    state::AppState, validate as v,
};

/// `drug_id` 쿼리를 정수로 바꾼다. 없거나 정수가 아니면 422다.
fn parse_drug_id(query: &HashMap<String, String>) -> Result<i64, AppError> {
    let raw = match query.get("drug_id") {
        Some(raw) => raw,
        None => {
            let input: Value = serde_json::to_value(query).unwrap_or(Value::Null);
            return Err(AppError::validation(json!([v::missing(
                vec!["query".to_string(), "drug_id".to_string()],
                input
            )])));
        }
    };
    raw.parse::<i64>().map_err(|_| {
        AppError::validation(json!([{
            "type": "int_parsing",
            "loc": ["query", "drug_id"],
            "msg": "Input should be a valid integer, unable to parse string as an integer",
            "input": raw,
        }]))
    })
}

/// 약·음식 주의 목록.
async fn foods(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<FoodsResponse>, AppError> {
    let drug_id = parse_drug_id(&query)?;
    Ok(Json(service::get_food_cautions(&state, drug_id).await?))
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/foods", get(foods))
        .route("/api/v1/foods/", get(foods))
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

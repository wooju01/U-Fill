//! F06 통합 검색. Python `routers/search.py`의 대응이다.
//!
//! `GET /api/v1/search`만 둔다 (`/search/stream`은 6단계라 손대지 않는다).
//! 전부 로그인 필수라 보호 라우터에 둔다 (`Extension<AuthContext>`로 받는다).
//! 인증은 라우터에 직접 두지 않고 통합 때 `protect`로 감싼다.
//!
//! 본문이 JSON이 아니면 axum이 422를 먼저 낸다. 그 오류 모양은 Pydantic과
//! 다를 수 있는데, 픽스처에 없는 알려진 한계로 둔다.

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
    auth::AuthContext, errors::AppError, schemas::drugs::DRUG_KINDS, services::search as service,
    state::AppState, validate as v,
};

/// `q` 꺼내기. Python `Query(..., min_length=1, max_length=200)`와 같다.
fn parse_q(query: &HashMap<String, String>) -> Result<String, AppError> {
    match query.get("q") {
        None => {
            let input: Value = serde_json::to_value(query).unwrap_or(Value::Null);
            Err(AppError::validation(json!([v::missing(
                vec!["query".to_string(), "q".to_string()],
                input
            )])))
        }
        Some(raw) => {
            let len = raw.chars().count();
            if len < 1 {
                return Err(AppError::validation(json!([v::string_too_short(
                    vec!["query".to_string(), "q".to_string()],
                    Value::String(raw.clone()),
                    1
                )])));
            }
            if len > 200 {
                return Err(AppError::validation(json!([v::string_too_long(
                    vec!["query".to_string(), "q".to_string()],
                    Value::String(raw.clone()),
                    200
                )])));
            }
            Ok(raw.clone())
        }
    }
}

/// `kind` 꺼내기. `human(사람 약)` / `animal(동물용 약)`. 비우면 전체.
fn parse_kind(query: &HashMap<String, String>) -> Result<Option<String>, AppError> {
    match query.get("kind") {
        None => Ok(None),
        Some(raw) => {
            if DRUG_KINDS.contains(&raw.as_str()) {
                Ok(Some(raw.clone()))
            } else {
                Err(AppError::validation(json!([v::literal_error(
                    vec!["query".to_string(), "kind".to_string()],
                    Value::String(raw.clone()),
                    &DRUG_KINDS,
                )])))
            }
        }
    }
}

/// `top_k` 꺼내기. Python `Query(5, ge=1, le=50)`와 같다.
fn parse_top_k(query: &HashMap<String, String>) -> Result<usize, AppError> {
    let raw = match query.get("top_k") {
        None => return Ok(5),
        Some(raw) => raw,
    };
    let loc = vec!["query".to_string(), "top_k".to_string()];
    let value: i64 = raw.parse().map_err(|_| {
        AppError::validation(json!([{
            "type": "int_parsing",
            "loc": loc,
            "msg": "Input should be a valid integer, unable to parse string as an integer",
            "input": raw,
        }]))
    })?;
    if value < 1 {
        return Err(AppError::validation(json!([{
            "type": "greater_than_equal",
            "loc": ["query", "top_k"],
            "msg": "Input should be greater than or equal to 1",
            "input": raw,
            "ctx": {"ge": 1},
        }])));
    }
    if value > 50 {
        return Err(AppError::validation(json!([{
            "type": "less_than_equal",
            "loc": ["query", "top_k"],
            "msg": "Input should be less than or equal to 50",
            "input": raw,
            "ctx": {"le": 50},
        }])));
    }
    Ok(value as usize)
}

/// 통합 검색.
async fn search(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, AppError> {
    let q = parse_q(&query)?;
    let kind = parse_kind(&query)?;
    let top_k = parse_top_k(&query)?;
    let response = service::unified_search(&state, &q, kind.as_deref(), top_k).await?;
    serde_json::to_value(response)
        .map(Json)
        .map_err(|_| AppError::internal())
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/search", get(search))
        .route("/api/v1/search/", get(search))
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

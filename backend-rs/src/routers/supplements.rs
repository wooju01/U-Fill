//! F04 건강기능식품 정보 조회. Python `routers/supplements.py`의 대응이다.
//!
//! 전부 로그인 필수라 보호 라우터에 둔다 (`Extension<AuthContext>`로 받는다).

use std::collections::HashMap;

use axum::{
    Extension,
    extract::{Path, Query, State},
    response::Json,
    routing::get,
};
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext,
    errors::AppError,
    schemas::drugs::{DrugDetailResponse, DrugListResponse},
    services::drugs as service,
    state::AppState,
    validate as v,
};

/// 검색어 꺼내기. 없으면 전체다.
fn query_of(query: &HashMap<String, String>) -> String {
    query.get("q").cloned().unwrap_or_default()
}

/// 검색어는 100자까지 (Python `Query(max_length=100)`와 같다).
fn check_len_q(q: &str) -> Result<(), AppError> {
    if q.chars().count() > 100 {
        return Err(AppError::validation(json!([v::string_too_long(
            vec!["query".to_string(), "q".to_string()],
            Value::String(q.to_string()),
            100
        )])));
    }
    Ok(())
}

/// 경로 약 번호를 정수로 바꾼다.
fn parse_drug_id(raw: &str) -> Result<i64, AppError> {
    raw.parse::<i64>()
        .map_err(|_| AppError::validation(json!([v::int_parsing("drug_id", raw)])))
}

/// 건강기능식품 목록. 검색어가 비면 전체다.
async fn search(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<DrugListResponse>, AppError> {
    let q = query_of(&query);
    check_len_q(&q)?;
    Ok(Json(service::search_drugs(&state, "supplement", &q).await?))
}

/// 건강기능식품 상세.
async fn detail(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    Path(raw): Path<String>,
) -> Result<Json<DrugDetailResponse>, AppError> {
    let drug_id = parse_drug_id(&raw)?;
    Ok(Json(
        service::get_drug_detail(&state, "supplement", drug_id).await?,
    ))
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/supplements", get(search))
        .route("/api/v1/supplements/", get(search))
        .route("/api/v1/supplements/{drug_id}", get(detail))
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

//! F02 사람 약 정보 조회. Python `routers/drugs_human.py`의 대응이다.
//!
//! 전부 로그인 필수라 보호 라우터에 둔다 (`Extension<AuthContext>`로 받는다).
//! `resolve`는 이름 정확 일치로 먼저 찾고, 없으면 공공 API(허가 → DUR → e약)에서
//! 찾아 저장한 뒤 다시 찾는다. 조회할 수 없으면 `id` 없음으로 돌린다.
//! 병용금기는 저장된 것이 있으면 쓰고, 없으면 DUR을 실시간으로 조회해 저장한다.
//! mock이거나 DUR 키가 없으면 501 안내다.
//!
//! 본문이 JSON이 아니면 axum이 422를 먼저 낸다. 그 오류 모양은 Pydantic과
//! 다를 수 있는데, 픽스처에 없는 알려진 한계로 둔다.

use std::collections::HashMap;

use axum::{
    Extension,
    extract::{Path, Query, State},
    response::Json,
    routing::{get, post},
};
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext,
    errors::AppError,
    schemas::drugs::{
        ComboTabooResponse, DrugDetailResponse, DrugIdsResponse, DrugListResponse,
        DrugResolveResponse,
    },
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

/// `{"names": [...]}` 검사. Pydantic `DrugIdsRequest`와 같은 모양으로 422를 낸다.
fn parse_names(value: &Value) -> Result<Vec<String>, AppError> {
    if !value.is_object() {
        return Err(AppError::validation(json!([{
            "type": "model_type",
            "loc": ["body"],
            "msg": "Input should be a valid dictionary",
            "input": value,
        }])));
    }
    let mut details = Vec::new();
    let items = match value.get("names") {
        None => {
            details.push(v::missing(v::bloc("names"), value.clone()));
            Vec::new()
        }
        Some(names) => match names.as_array() {
            None => {
                details.push(json!({
                    "type": "list_type",
                    "loc": ["body", "names"],
                    "msg": "Input should be a valid list",
                    "input": names.clone(),
                }));
                Vec::new()
            }
            Some(items) => items.clone(),
        },
    };
    if details.is_empty() && items.is_empty() {
        details.push(v::list_too_short(
            v::bloc("names"),
            value["names"].clone(),
            1,
            0,
        ));
    }
    if details.is_empty() && items.len() > 100 {
        details.push(json!({
            "type": "too_long",
            "loc": ["body", "names"],
            "msg": format!("List should have at most 100 items after validation, not {}", items.len()),
            "input": value["names"].clone(),
            "ctx": {"field_type": "List", "max_length": 100, "actual_length": items.len()},
        }));
    }
    let mut names = Vec::new();
    if details.is_empty() {
        for (i, item) in items.iter().enumerate() {
            match item.as_str() {
                Some(name) => names.push(name.to_string()),
                None => details.push(json!({
                    "type": "string_type",
                    "loc": ["body", "names", i],
                    "msg": "Input should be a valid string",
                    "input": item.clone(),
                })),
            }
        }
    }
    if let Some(err) = v::invalid_if_any(details) {
        return Err(err);
    }
    Ok(names)
}

/// `{"name": "..."}` 검사. Pydantic `DrugResolveRequest`와 같은 모양으로 422를 낸다.
fn parse_name(value: &Value) -> Result<String, AppError> {
    let mut details = Vec::new();
    let mut name = String::new();
    match value.get("name") {
        Some(Value::String(raw)) => {
            let len = raw.chars().count();
            if len < 1 {
                details.push(v::string_too_short(
                    v::bloc("name"),
                    Value::String(raw.clone()),
                    1,
                ));
            } else if len > 300 {
                details.push(v::string_too_long(
                    v::bloc("name"),
                    Value::String(raw.clone()),
                    300,
                ));
            } else {
                name = raw.clone();
            }
        }
        Some(other) => details.push(json!({
            "type": "string_type",
            "loc": ["body", "name"],
            "msg": "Input should be a valid string",
            "input": other.clone(),
        })),
        None => details.push(v::missing(v::bloc("name"), value.clone())),
    }
    if let Some(err) = v::invalid_if_any(details) {
        return Err(err);
    }
    Ok(name)
}

/// 사람 약 목록. 검색어가 비면 전체다.
async fn search(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<DrugListResponse>, AppError> {
    let q = query_of(&query);
    check_len_q(&q)?;
    Ok(Json(service::search_drugs(&state, "human", &q).await?))
}

/// 약 이름 → 약 번호. 약 봉투 화면에서 약 이름을 누르면 상세 화면을 새 탭으로 연다.
async fn ids(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    body: Json<Value>,
) -> Result<Json<DrugIdsResponse>, AppError> {
    let value: &Value = &body;
    let names = parse_names(value)?;
    Ok(Json(service::find_drug_ids(&state, "human", names).await?))
}

/// 약 이름 하나 → 약 번호. DB에 없으면 공공 API에서 찾아 저장한 뒤 번호를 준다
/// (못 찾으면 `id` 없음, 조회할 수 없으면 바로 `id` 없음).
async fn resolve(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    body: Json<Value>,
) -> Result<Json<DrugResolveResponse>, AppError> {
    let value: &Value = &body;
    let name = parse_name(value)?;
    Ok(Json(service::resolve_drug(&state, &name).await?))
}

/// 사람 약 상세.
async fn detail(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    Path(raw): Path<String>,
) -> Result<Json<DrugDetailResponse>, AppError> {
    let drug_id = parse_drug_id(&raw)?;
    Ok(Json(
        service::get_drug_detail(&state, "human", drug_id).await?,
    ))
}

/// 병용금기: 저장된 것이 있으면 쓰고, 없으면 식약처 DUR을 실시간으로 조회해 저장한다.
/// mock이거나 DUR 키가 없으면 501 안내다.
async fn combo_taboos(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    Path(raw): Path<String>,
) -> Result<Json<ComboTabooResponse>, AppError> {
    let drug_id = parse_drug_id(&raw)?;
    Ok(Json(service::get_combo_taboos(&state, drug_id).await?))
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/drugs/human", get(search))
        .route("/api/v1/drugs/human/", get(search))
        .route("/api/v1/drugs/human/ids", post(ids))
        .route("/api/v1/drugs/human/resolve", post(resolve))
        .route("/api/v1/drugs/human/{drug_id}", get(detail))
        .route(
            "/api/v1/drugs/human/{drug_id}/combo-taboos",
            get(combo_taboos),
        )
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

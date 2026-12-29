//! F06 검색 스트림 라우터. Python `routers/search.py`의 `/stream` 대응이다.
//!
//! 첫 줄은 `{"type": "start", "query", "disclaimer"}`. 그다음은
//! `services/search_stream.unified_search_stream` 사건을 NDJSON 한 줄씩 보낸다.
//! 전부 로그인 필수라 통합 때 `protect`로 감싼다 (`Extension<AuthContext>`로 받는다).
//!
//! 본문이 JSON이 아니면 axum이 422를 먼저 낸다. 그 오류 모양은 Pydantic과
//! 다를 수 있는데, 픽스처에 없는 알려진 한계로 둔다.

use std::collections::HashMap;

use axum::{
    Extension,
    body::Body,
    extract::{Query, State},
    http::Response,
    response::{IntoResponse, Response as AxumResponse},
    routing::get,
};
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext, config::DISCLAIMER, errors::AppError, schemas::drugs::DRUG_KINDS,
    services::search_stream as service, state::AppState, validate as v,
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

/// 사건 하나를 NDJSON 한 줄로 바꾼다. Python `_line`과 같다.
fn line(event: &Value) -> Result<String, AppError> {
    serde_json::to_string(event)
        .map(|mut s| {
            s.push('\n');
            s
        })
        .map_err(|_| AppError::internal())
}

/// 공공 API 검색 결과를 API 응답이 올 때마다 한 줄(NDJSON)씩 보낸다.
/// 첫 줄은 start, 그다음은 `search_stream.unified_search_stream` 사건이다.
/// mock 모드에서는 예시 약에서 찾고, DB 모드에서는 실DB·공공 API에서 찾는다
/// (Python `routers/search.search_stream` + `unified_search_stream`과 같다).
/// 키가 없으면 공공 API를 건너뛰고 DB 결과만 낸다 (오류가 아니라 안내로 떨어진다).
async fn search_stream(
    State(state): State<AppState>,
    _auth: Extension<AuthContext>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<AxumResponse, AppError> {
    let q = parse_q(&query)?;
    let kind = parse_kind(&query)?;
    let top_k = parse_top_k(&query)?;
    let mut lines: Vec<String> = Vec::new();
    lines.push(line(
        &json!({"type": "start", "query": q, "disclaimer": DISCLAIMER}),
    )?);
    if state.settings.is_mock("drug_db") {
        for event in
            service::unified_search_stream(&q, kind.as_deref(), top_k, &service::mock_stream_deps())
        {
            lines.push(line(&event)?);
        }
    } else {
        let pool = state.pool.clone().ok_or_else(AppError::internal)?;
        let retriever = crate::rag::retriever::SqlRetriever::new(pool.clone());
        let embedder = crate::providers::embedding::make_embedding(&state.settings);
        let settings = state.settings.clone();
        let api = move |name: String, kind: Option<String>, permit_only: bool| {
            let pool = pool.clone();
            let settings = settings.clone();
            async move {
                service::real_api_search(&pool, &settings, &name, kind.as_deref(), permit_only)
                    .await
            }
        };
        for event in service::unified_search_stream_live(
            &q,
            kind.as_deref(),
            top_k,
            &retriever,
            &embedder,
            Some(api),
        )
        .await
        {
            lines.push(line(&event)?);
        }
    }
    // 한 줄씩 흘려보낸다 (프록시가 모아서 한꺼번에 보내지 않게 no-cache로 둔다).
    let stream = futures_util::stream::iter(lines.into_iter().map(Ok::<String, std::io::Error>));
    Response::builder()
        .header("Cache-Control", "no-cache")
        .header("X-Accel-Buffering", "no")
        .header("content-type", "application/x-ndjson")
        .body(Body::from_stream(stream))
        .map_err(|_| AppError::internal())
        .map(IntoResponse::into_response)
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new().route("/api/v1/search/stream", get(search_stream))
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

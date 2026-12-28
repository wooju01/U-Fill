//! F08 병용금기 + F09 효능군 중복 경고 (같은 응답). 약 정보는 우리 약 카탈로그,
//! 판정 근거는 식약처 DUR이다.
//!
//! 본문은 `Json<Value>` 추출자로 받는다. JSON이 깨졌을 때 axum이 내는 422 모양은
//! Pydantic 모양과 다르다 (알려진 한계, 픽스처에 없음).

use axum::{Extension, Json, Router, extract::State, routing::post};
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext, errors::AppError, schemas::interactions::InteractionResponse,
    services::interactions as service, state::AppState, validate,
};

/// `drug_ids` 길이 오류. Pydantic과 같은 `too_short`·`too_long` 모양으로 낸다.
/// 목록용 `list_too_short` 도우미는 1개일 때만 단수(`item`)라 여기서는 직접 만든다.
fn length_error(input: &Value, actual: usize) -> Value {
    if actual < 2 {
        json!({
            "type": "too_short",
            "loc": ["body", "drug_ids"],
            "msg": format!("List should have at least 2 items after validation, not {actual}"),
            "input": input,
            "ctx": {"field_type": "List", "min_length": 2, "actual_length": actual},
        })
    } else {
        json!({
            "type": "too_long",
            "loc": ["body", "drug_ids"],
            "msg": format!("List should have at most 20 items after validation, not {actual}"),
            "input": input,
            "ctx": {"field_type": "List", "max_length": 20, "actual_length": actual},
        })
    }
}

fn parse_body(body: &Value) -> Result<(Vec<i64>, bool), AppError> {
    let invalid = || AppError::validation(Value::Array(vec![validate::json_invalid()]));
    let input = body.clone();
    let obj = body.as_object().ok_or_else(invalid)?;
    let raw = obj.get("drug_ids").ok_or_else(|| {
        AppError::validation(Value::Array(vec![validate::missing(
            validate::bloc("drug_ids"),
            input.clone(),
        )]))
    })?;
    let arr = raw.as_array().ok_or_else(|| {
        AppError::validation(Value::Array(vec![json!({
            "type": "list_type",
            "loc": ["body", "drug_ids"],
            "msg": "Input should be a valid list",
            "input": raw.clone(),
        })]))
    })?;
    let mut drug_ids = Vec::with_capacity(arr.len());
    for (i, v) in arr.iter().enumerate() {
        match v.as_i64() {
            Some(n) => drug_ids.push(n),
            None => {
                return Err(AppError::validation(Value::Array(vec![json!({
                    "type": "int_parsing",
                    "loc": ["body", "drug_ids", i],
                    "msg": "Input should be a valid integer, unable to parse string as an integer",
                    "input": v.clone(),
                })])));
            }
        }
    }
    if drug_ids.len() < 2 || drug_ids.len() > 20 {
        return Err(AppError::validation(Value::Array(vec![length_error(
            raw,
            drug_ids.len(),
        )])));
    }
    let explain = match obj.get("explain") {
        None => true,
        Some(Value::Bool(b)) => *b,
        Some(other) => {
            return Err(AppError::validation(Value::Array(vec![json!({
                "type": "bool_parsing",
                "loc": ["body", "explain"],
                "msg": "Input should be a valid boolean",
                "input": other.clone(),
            })])));
        }
    };
    Ok((drug_ids, explain))
}

pub async fn post_interactions(
    State(state): State<AppState>,
    Extension(_auth): Extension<AuthContext>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    Json(body): Json<Value>,
) -> Result<Json<InteractionResponse>, AppError> {
    let (drug_ids, explain) = parse_body(&body)?;
    Ok(Json(
        service::check_interactions(&state, drug_ids, explain).await?,
    ))
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/interactions", post(post_interactions))
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

//! F11 하루 복용 일정 정리.
//!
//! 본문은 `Json<Value>` 추출자로 받는다. JSON이 깨졌을 때 axum이 내는 422 모양은
//! Pydantic 모양과 다르다 (알려진 한계, 픽스처에 없음).

use axum::{Extension, Json, Router, extract::State, routing::post};
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext,
    errors::AppError,
    schemas::schedule::{ScheduleRequest, ScheduleResponse},
    services::schedule as service,
    state::AppState,
};

fn parse_body(body: &Value) -> Result<ScheduleRequest, AppError> {
    let value = body.clone();
    let request: ScheduleRequest = serde_json::from_value(value.clone()).map_err(|e| {
        AppError::validation(Value::Array(vec![json!({
            "type": "value_error",
            "loc": ["body"],
            "msg": e.to_string(),
            "input": value,
        })]))
    })?;
    if let Err(msg) = request.validate() {
        return Err(AppError::validation(Value::Array(vec![json!({
            "type": "value_error",
            "loc": ["body"],
            "msg": msg,
            "input": value,
        })])));
    }
    Ok(request)
}

pub async fn post_schedule(
    State(_state): State<AppState>,
    Extension(_auth): Extension<AuthContext>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    Json(body): Json<Value>,
) -> Result<Json<ScheduleResponse>, AppError> {
    Ok(Json(service::build_schedule(parse_body(&body)?.items)))
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/schedule", post(post_schedule))
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

//! 살아 있음 확인. 로그인 없이 부를 수 있다.

use axum::{Json, extract::State};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{config::DISCLAIMER, state::AppState};

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HealthResponse {
    pub disclaimer: String,
    pub api: String,
    pub db: String,
    pub mock_parts: Vec<String>,
}

#[utoipa::path(
    get,
    path = "/health",
    responses((status = 200, description = "살아 있음", body = HealthResponse)),
)]
pub async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    // DB 연결은 3단계에서 붙인다. 그 전까지는 내려가 있음(`down`)으로 답한다.
    Json(HealthResponse {
        disclaimer: DISCLAIMER.to_string(),
        api: "up".to_string(),
        db: "down".to_string(),
        mock_parts: state
            .settings
            .mock_parts()
            .iter()
            .map(|s| s.to_string())
            .collect(),
    })
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(health))
}

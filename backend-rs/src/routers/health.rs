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
    /// 지금 mock으로 도는 부분 (Python `mock_parts`와 같음). 비면 모두 실제.
    pub mock_parts: Vec<String>,
}

#[utoipa::path(
    get,
    path = "/health",
    responses((status = 200, description = "살아 있음", body = HealthResponse)),
)]
pub async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    // DB는 실제 연결 확인 결과로 표시한다. 풀이 없으면 메모리 저장소 기준:
    // mock 모드면 살아 있음(`up`), 그 밖(풀 없음·연결 실패)은 내려가 있음(`down`).
    let db = match &state.pool {
        Some(pool) => match crate::db::ping(pool).await {
            Ok(()) => "up",
            Err(_) => "down",
        },
        None => {
            if state.use_mock_db() {
                "up"
            } else {
                "down"
            }
        }
    };
    Json(HealthResponse {
        disclaimer: DISCLAIMER.to_string(),
        api: "up".to_string(),
        db: db.to_string(),
        mock_parts: state
            .settings
            .mock_parts()
            .iter()
            .map(|p| p.to_string())
            .collect(),
    })
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(health))
}

//! (확장) 식물용 약 정보. Python `routers/drugs_plant.py`의 대응이다.
//!
//! 4단계에서는 설정과 무관하게 항상 501이다.
//! 문구는 픽스처 `plant_disabled`와 한 글자까지 같다.

use axum::{Extension, extract::State, response::Json, routing::get};
use serde_json::Value;
use utoipa_axum::router::OpenApiRouter;

use crate::{auth::AuthContext, errors::AppError, state::AppState};

/// 식물용 약 정보는 아직 제공하지 않는다.
async fn search(
    State(_state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
) -> Result<Json<Value>, AppError> {
    Err(AppError::feature_disabled(
        "식물용 약 정보는 아직 제공하지 않습니다.",
    ))
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/drugs/plant", get(search))
        .route("/api/v1/drugs/plant/", get(search))
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

//! F12 복용 요약. 로그인이 필요하며 사용자별로 분리된다.

use axum::{Extension, Json, Router, extract::State, routing::get};
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext, errors::AppError, schemas::summary::SummaryResponse,
    services::summary as service, state::AppState,
};

pub async fn get_summary(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
) -> Result<Json<SummaryResponse>, AppError> {
    Ok(Json(
        service::summarize(&state, &auth.user.id.to_string()).await?,
    ))
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/summary", get(get_summary))
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

//! F13 병원 찾기. Python `routers/hospitals.py`의 대응이다.
//!
//! 약국과 같은 서비스·같은 모양을 쓰고, MCP 도구만 다르다 (mock 경로에서는 `kind`만 다르다).
//! 전부 로그인 필수라 보호 라우터에 둔다 (`Extension<AuthContext>`로 받는다).
//! 인증은 라우터에 직접 두지 않고 통합 때 `protect`로 감싼다.
//!
//! 내 위치가 주소(접속 로그)에 남지 않게 GET 대신 POST 본문으로 받는다.
//! 본문이 JSON이 아니면 axum이 422를 먼저 낸다. 그 오류 모양은 Pydantic과
//! 다를 수 있는데, 픽스처에 없는 알려진 한계로 둔다.

use axum::{
    Extension,
    extract::{Path, State},
    response::Json,
    routing::{get, post},
};
use serde_json::Value;
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext,
    errors::AppError,
    routers::pharmacies::{parse_nearby, parse_place_id},
    services::pharmacy_places as service,
    state::AppState,
};

/// 가까운 병원. 병원은 훨씬 촘촘하다 (Python `HOSPITAL_LIMIT` 자리, 서비스가 정한다).
async fn nearby(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    body: Json<Value>,
) -> Result<Json<Value>, AppError> {
    let value: &Value = &body;
    let (lat, lng) = parse_nearby(value)?;
    let response = service::find_nearby(&state, "hospital", lat, lng).await?;
    serde_json::to_value(response)
        .map(Json)
        .map_err(|_| AppError::internal())
}

/// 병원 상세.
async fn detail(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    Path(raw): Path<String>,
) -> Result<Json<Value>, AppError> {
    let hospital_id = parse_place_id(&raw, "hospital_id")?;
    let response = service::get_detail(&state, "hospital", &hospital_id).await?;
    serde_json::to_value(response)
        .map(Json)
        .map_err(|_| AppError::internal())
}

/// 이 라우터는 픽스처가 없어 테스트 없이 구현만 둔다.
pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/hospitals/nearby", post(nearby))
        .route("/api/v1/hospitals/nearby/", post(nearby))
        .route("/api/v1/hospitals/{hospital_id}", get(detail))
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

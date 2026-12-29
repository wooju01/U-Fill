//! 관리자 승인 API. 가입 승인제 경계다.
//!
//! 전부 관리자(`is_admin`)만 부를 수 있다. 일반 사용자는 403이다.
//! - `GET /api/v1/admin/users?status=pending`: 상태별 목록.
//! - `POST /api/v1/admin/users/{id}/approve`: 대기 → 승인.
//! - `POST /api/v1/admin/users/{id}/reject`: 대기 → 거절.
//! 상태 전이는 `pending`에서만 된다 (approved↔rejected 직접 이동 불가).

use axum::{
    Extension,
    extract::{Path, Query, State},
    response::Json,
    routing::{get, post},
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext,
    errors::AppError,
    schemas::{
        auth::AdminUserItem,
        common::default_disclaimer,
    },
    services::repos::Users,
    state::AppState,
};

fn users(state: &AppState) -> Users {
    if state.use_mock_db() {
        Users::Mock(state.mem.users.clone())
    } else {
        let pool = state.pool.clone().expect("SQL 풀이 있어야 한다");
        Users::Sql(crate::repositories::users::SqlUsersRepository::new(pool))
    }
}

/// 관리자 확인. 아니면 403이다.
fn require_admin(ctx: &AuthContext) -> Result<(), AppError> {
    if ctx.is_admin {
        Ok(())
    } else {
        Err(AppError::forbidden())
    }
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    #[serde(default = "default_status")]
    status: String,
}

fn default_status() -> String {
    "pending".to_string()
}

/// 상태별 사용자 목록. `status`는 `pending`·`approved`·`rejected`만 받는다.
async fn list_users(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Query(query): Query<ListQuery>,
) -> Result<Json<AdminUsersResponse>, AppError> {
    require_admin(&ctx)?;
    if !["pending", "approved", "rejected"].contains(&query.status.as_str()) {
        return Err(AppError::new(
            "VALIDATION_ERROR",
            "요청 값이 올바르지 않습니다.",
            422,
        ));
    }
    let rows = users(&state).list_by_status(&query.status).await?;
    Ok(Json(AdminUsersResponse {
        disclaimer: default_disclaimer(),
        users: rows
            .into_iter()
            .map(|u| AdminUserItem {
                id: u.id,
                login_id: u.login_id,
                nickname: u.nickname,
                status: u.status,
                created_at: u.created_at,
            })
            .collect(),
    }))
}

/// 대기 → 승인.
async fn approve(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(id): Path<i64>,
) -> Result<Json<AdminUserItem>, AppError> {
    require_admin(&ctx)?;
    change_status(&state, id, "approved").await
}

/// 대기 → 거절.
async fn reject(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(id): Path<i64>,
) -> Result<Json<AdminUserItem>, AppError> {
    require_admin(&ctx)?;
    change_status(&state, id, "rejected").await
}

/// `pending`에서만 상태를 바꾼다. 없거나 이미 정해진 건 404다.
async fn change_status(
    state: &AppState,
    id: i64,
    next: &str,
) -> Result<Json<AdminUserItem>, AppError> {
    let repo = users(state);
    let rows = repo.list_by_status("pending").await?;
    let Some(found) = rows.into_iter().find(|u| u.id == id) else {
        return Err(AppError::not_found_msg("대기 중인 신청을 찾을 수 없어요."));
    };
    if !repo.set_status(id, next).await? {
        return Err(AppError::not_found_msg("대기 중인 신청을 찾을 수 없어요."));
    }
    Ok(Json(AdminUserItem {
        id: found.id,
        login_id: found.login_id,
        nickname: found.nickname,
        status: next.to_string(),
        created_at: found.created_at,
    }))
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AdminUsersResponse {
    pub disclaimer: String,
    pub users: Vec<AdminUserItem>,
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/admin/users", get(list_users))
        .route(
            "/api/v1/admin/users/{id}/approve",
            post(approve),
        )
        .route("/api/v1/admin/users/{id}/reject", post(reject))
}

/// 문서용 라우터. 아직 빈 껍데기다 (응답 모양은 픽스처가 보장한다).
pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

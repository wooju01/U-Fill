//! 민감정보 동의서 보기·동의·철회. Python `routers/consents.py`의 대응이다.
//!
//! 전부 로그인 필수라 보호 라우터에 둔다 (`Extension<AuthContext>`로 받는다).

use axum::{
    Extension,
    extract::{Path, State},
    response::Json,
    routing::get,
};
use serde_json::Value;
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext,
    errors::AppError,
    schemas::{
        common::default_disclaimer,
        consents::{ConsentStatus, ConsentWithdrawResponse},
    },
    services::{
        self,
        repos::{AnalysisPhotos, CareVisits, ChatHistory, ConsentForms, Consents, Medications},
    },
    state::AppState,
    validate as v,
};

fn repos(
    state: &AppState,
) -> (
    ConsentForms,
    Consents,
    Medications,
    CareVisits,
    ChatHistory,
    AnalysisPhotos,
) {
    if state.use_mock_db() {
        (
            ConsentForms::Mock(state.mem.consent_forms.clone()),
            Consents::Mock(state.mem.consents.clone()),
            Medications::Mock(state.mem.medications.clone()),
            CareVisits::Mock(state.mem.care_visits.clone()),
            ChatHistory::Mock(state.mem.chat_history.clone()),
            AnalysisPhotos::Mock(state.mem.analysis_photos.clone()),
        )
    } else {
        let pool = state.pool.clone().expect("SQL 풀이 있어야 한다");
        (
            ConsentForms::Sql(
                crate::repositories::consents::SqlConsentFormsRepository::new(pool.clone()),
            ),
            Consents::Sql(crate::repositories::consents::SqlConsentsRepository::new(
                pool.clone(),
            )),
            Medications::Sql(
                crate::repositories::medications::SqlMedicationsRepository::new(pool.clone()),
            ),
            CareVisits::Sql(
                crate::repositories::care_visits::SqlCareVisitsRepository::new(pool.clone()),
            ),
            ChatHistory::Sql(
                crate::repositories::chat_history::SqlChatHistoryRepository::new(pool.clone()),
            ),
            AnalysisPhotos::Sql(
                crate::repositories::analysis_photos::SqlAnalysisPhotosRepository::new(pool),
            ),
        )
    }
}

async fn status_of(
    forms: &ConsentForms,
    repo: &Consents,
    user_id: &str,
    key: &str,
) -> Result<ConsentStatus, AppError> {
    let form = services::consents::get_form(forms, key).await?;
    let agreed = services::consents::has_consent(forms, repo, user_id, key).await?;
    Ok(ConsentStatus {
        disclaimer: default_disclaimer(),
        key: form.key,
        version: form.version,
        title: form.title,
        intro: form.intro,
        text: form.text,
        caution_key: form.caution_key,
        caution_text: form.caution_text,
        agreed,
    })
}

/// 동의서 전문과 지금 버전에 동의했는지.
async fn consent_status(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(key): Path<String>,
) -> Result<Json<ConsentStatus>, AppError> {
    let (forms, repo, _, _, _, _) = repos(&state);
    Ok(Json(
        status_of(&forms, &repo, &ctx.user.id.to_string(), &key).await?,
    ))
}

/// 동의 기록을 남긴다 (이미 있으면 그대로). 보여 준 버전이 지금 버전과 다르면 422.
async fn agree(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(key): Path<String>,
    body: Json<Value>,
) -> Result<Json<ConsentStatus>, AppError> {
    let value: &Value = &body;
    let mut details = Vec::new();
    let version = match v::get_str(value, "version") {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                details.push(v::string_too_short(
                    v::bloc("version"),
                    Value::String(raw.to_string()),
                    1,
                ));
                String::new()
            } else {
                trimmed.to_string()
            }
        }
        None => {
            details.push(v::missing(v::bloc("version"), Value::Null));
            String::new()
        }
    };
    if let Some(err) = v::invalid_if_any(details) {
        return Err(err);
    }
    let (forms, repo, _, _, _, _) = repos(&state);
    services::consents::require_consent(&forms, &repo, &ctx.user.id.to_string(), &key, &version)
        .await?;
    Ok(Json(
        status_of(&forms, &repo, &ctx.user.id.to_string(), &key).await?,
    ))
}

/// 동의 철회: 동의 기록과 저장된 진료·투약 정보, 채팅에 올린 사진을 함께 지운다.
async fn withdraw(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(key): Path<String>,
) -> Result<Json<ConsentWithdrawResponse>, AppError> {
    let (forms, repo, meds, visits, chat, photos) = repos(&state);
    let uid = ctx.user.id.to_string();
    let (deleted_meds, deleted_visits, deleted_photos, deleted_analysis) =
        services::consents::withdraw_consent(
            &forms, &repo, &meds, &visits, &uid, &key, &chat, &photos,
        )
        .await?;
    Ok(Json(ConsentWithdrawResponse {
        disclaimer: default_disclaimer(),
        key,
        agreed: false,
        deleted_medications: deleted_meds,
        deleted_visits,
        deleted_chat_photos: deleted_photos,
        deleted_analysis_photos: deleted_analysis,
    }))
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new().route(
        "/api/v1/consents/{key}",
        get(consent_status).post(agree).delete(withdraw),
    )
}

/// 문서용 라우터. 아직 빈 껍데기다 (응답 모양은 픽스처가 보장한다).
pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

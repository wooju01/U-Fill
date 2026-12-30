//! 채팅 사진 경로 (사진으로 약 찾기 카드). Python `routers/chat.py` 중 사진 3종의 대응이다.
//!
//! 대화 목록·답변·스트림·WS는 8단계에서 붙인다.
//! 사진에는 이름·병원·병명이 있어 건강정보 동의 없이는 읽지 않는다 (OCR 전에 막음).

use axum::{
    Json,
    body::Body,
    extract::{DefaultBodyLimit, Multipart, Path, State, multipart::Field},
    http::header,
    response::Response,
    routing::{get, patch, post},
};
use serde_json::Value;
use tokio::runtime::Handle;
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext,
    errors::AppError,
    schemas::chat::{ChatPhotoResponse, PhotoCardMark, PhotoCardMarked},
    services::{
        self, chat_jobs,
        chat_photo::{drug_name_candidates, find_photo_drugs},
        consents::HEALTH_INFO_KEY,
        images,
    },
    state::AppState,
};

use super::deps::{NoLookup, RequestCatalog, RequestJobs, RequestOcr};
use crate::services::repos::{ChatHistory, ConsentForms, Consents};

/// 사진 필드 이름. Python `chat_photo_drugs(image: UploadFile)`와 같다.
const IMAGE_FIELD: &str = "image";

fn repos(state: &AppState) -> (ConsentForms, Consents, ChatHistory) {
    if state.use_mock_db() {
        (
            ConsentForms::Mock(state.mem.consent_forms.clone()),
            Consents::Mock(state.mem.consents.clone()),
            ChatHistory::Mock(state.mem.chat_history.clone()),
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
            ChatHistory::Sql(
                crate::repositories::chat_history::SqlChatHistoryRepository::new(pool),
            ),
        )
    }
}

/// 한 필드를 최대 `MAX_IMAGE_BYTES + 1`까지 읽는다.
async fn read_capped(field: Field<'_>) -> Result<(Option<String>, Vec<u8>), AppError> {
    let content_type = field.content_type().map(str::to_string);
    let mut field = field;
    let mut data = Vec::new();
    loop {
        let chunk = field.chunk().await.map_err(|_| {
            AppError::new(
                "INVALID_IMAGE",
                "사진을 읽을 수 없습니다. JPG나 PNG 사진을 올려 주세요.",
                400,
            )
        })?;
        let Some(chunk) = chunk else {
            break;
        };
        if data.len() + chunk.len() > images::MAX_IMAGE_BYTES + 1 {
            return Err(AppError::new(
                "PAYLOAD_TOO_LARGE",
                "이미지는 10MB 이하만 올릴 수 있습니다.",
                413,
            ));
        }
        data.extend_from_slice(&chunk);
    }
    Ok((content_type, data))
}

/// 사진·질문·대화방 번호를 꺼낸다. 사진이 없으면 422다.
async fn receive_photo(
    multipart: &mut Multipart,
) -> Result<(Vec<u8>, String, Option<i64>), AppError> {
    let mut image: Option<(Option<String>, Vec<u8>)> = None;
    let mut question = String::new();
    let mut conversation_id: Option<i64> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| AppError::new("VALIDATION_ERROR", "요청 값이 올바르지 않습니다.", 422))?
    {
        let name = field.name().unwrap_or("").to_string();
        if name == IMAGE_FIELD && image.is_none() {
            image = Some(read_capped(field).await?);
        } else if name == "question" {
            question = field.text().await.map_err(|_| {
                AppError::new("VALIDATION_ERROR", "요청 값이 올바르지 않습니다.", 422)
            })?;
        } else if name == "conversation_id" {
            let raw = field.text().await.map_err(|_| {
                AppError::new("VALIDATION_ERROR", "요청 값이 올바르지 않습니다.", 422)
            })?;
            conversation_id = Some(raw.parse::<i64>().map_err(|_| {
                AppError::validation(Value::Array(vec![serde_json::json!({
                    "type": "int_parsing",
                    "loc": ["body", "conversation_id"],
                    "msg": "Input should be a valid integer, unable to parse string as an integer",
                    "input": raw,
                })]))
            })?);
        }
    }
    // 질문 글자 수 한도 (Python `Form(max_length=2000)`와 같음).
    if question.chars().count() > 2000 {
        use crate::validate as v;
        return Err(AppError::validation(Value::Array(vec![
            v::string_too_long(v::bloc("question"), Value::String(question.clone()), 2000),
        ])));
    }
    let Some((content_type, data)) = image else {
        use crate::validate as v;
        return Err(AppError::validation(Value::Array(vec![v::missing(
            v::bloc(IMAGE_FIELD),
            v::redact_input(IMAGE_FIELD, Value::Null),
        )])));
    };
    images::check_image(content_type.as_deref(), data.len())?;
    Ok((data, question, conversation_id))
}

/// 사진에서 약을 찾아 확인 카드를 남긴다.
async fn chat_photo_drugs(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthContext>,
    mut multipart: Multipart,
) -> Result<Json<ChatPhotoResponse>, AppError> {
    let (data, question, conversation_id) = receive_photo(&mut multipart).await?;
    let (forms, consents, history) = repos(&state);
    // 건강정보 동의 없이는 읽지 않는다 (OCR 전에 막음).
    if !services::consents::has_consent(
        &forms,
        &consents,
        &auth.user.id.to_string(),
        HEALTH_INFO_KEY,
    )
    .await?
    {
        return Err(AppError::new(
            "CONSENT_REQUIRED",
            "사진을 분석하려면 민감정보(건강정보) 수집·이용에 동의해야 해요.",
            403,
        ));
    }
    // 사진 동시 상한: 줄이 꽉 찼거나 오래 기다리면 429. 성공 지점에서만
    // `complete`를 부르고, 그 밖(`?`·실패 반환·패닉·취소)은 떨굴 때 오류로 친다.
    // `Arc`를 떼어 잡는다: 아래 `spawn_blocking`이 `state`를 옮기기 때문이다.
    let photo_gate = state.photo_gate.clone();
    let permit = photo_gate.enter().await?;
    // 디코드·리사이즈 CPU 작업을 별 스레드로 (워커 점유 방지). 원본은 아래 OCR에서 쓴다.
    let owned = data.clone();
    let shrunk = tokio::task::spawn_blocking(move || images::shrink_photo(&owned))
        .await
        .map_err(|_| AppError::internal())?;
    let jobs = state.chat_jobs.clone();
    let started = chat_jobs::start_photo_card(
        &history,
        &jobs,
        auth.user.id,
        conversation_id,
        &question,
        shrunk,
    )
    .await?;
    let handle = Handle::current();
    let other: fn(&[String]) -> Vec<String> = drug_name_candidates;
    let outcome = tokio::task::spawn_blocking(move || {
        let catalog = RequestCatalog::of(&state, handle.clone());
        let jobs_repo = RequestJobs::of(&state, handle.clone());
        let ocr = RequestOcr::of(&state, handle, false);
        let lookup: Option<&mut NoLookup> = None;
        let analyzed = services::ocr::analyze_envelope(
            &ocr,
            &jobs_repo,
            &catalog,
            &data,
            lookup,
            None,
            Some(&other),
        );
        let sql_error = catalog.take_error().or_else(|| jobs_repo.take_error());
        match analyzed {
            Ok(done) => {
                let dispense_date = done.dispense_date.clone();
                let found = find_photo_drugs(&data, |_| done.clone());
                (Ok((found, dispense_date)), sql_error)
            }
            Err(err) => (Err(err), sql_error),
        }
    });
    let (outcome, sql_error) = outcome.await.map_err(|_| AppError::internal())?;
    if let Some(err) = sql_error {
        let _ = chat_jobs::fail_photo_card(&history, &jobs, &started, &err.message).await;
        return Err(err);
    }
    let (found, dispense_date) = match outcome {
        Ok(ok) => ok,
        Err(err) => {
            let message = err.message.clone();
            chat_jobs::fail_photo_card(&history, &jobs, &started, &message).await?;
            return Err(err);
        }
    };
    let card = std::collections::HashMap::from([
        (
            "drugs".to_string(),
            serde_json::to_value(&found).map_err(|_| AppError::internal())?,
        ),
        (
            "dispense_date".to_string(),
            dispense_date
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
        ),
        (
            "question".to_string(),
            Value::String(question.trim().to_string()),
        ),
    ]);
    let card = chat_jobs::fresh_card(card);
    chat_jobs::finish_photo_card(&history, &jobs, &started, card).await?;
    permit.complete(false);
    Ok(Json(ChatPhotoResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        drugs: found,
        dispense_date,
        conversation_id: Some(started.conversation.id),
        message_id: Some(started.answer.id),
    }))
}

/// 사진 카드에서 '질문함'·'내 정보에 추가'를 남긴다. 남의 카드는 404다.
async fn mark_photo(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthContext>,
    Path(message_id): Path<i64>,
    body: Json<Value>,
) -> Result<Json<PhotoCardMarked>, AppError> {
    let mark: PhotoCardMark = serde_json::from_value(body.0.clone())
        .map_err(|_| AppError::new("VALIDATION_ERROR", "요청 값이 올바르지 않습니다.", 422))?;
    mark.validate()
        .map_err(|msg| AppError::new("VALIDATION_ERROR", msg, 422))?;
    let (_, _, history) = repos(&state);
    let card =
        chat_jobs::mark_photo_card(&history, auth.user.id, message_id, mark.used, mark.added)
            .await?;
    Ok(Json(PhotoCardMarked {
        disclaimer: crate::schemas::common::default_disclaimer(),
        card,
    }))
}

/// 채팅에 올린 사진 (보기용으로 줄인 것). 내 대화의 사진만, 없거나 남의 사진이면 404다.
async fn get_photo(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthContext>,
    Path(message_id): Path<i64>,
) -> Result<Response, AppError> {
    let (_, _, history) = repos(&state);
    let Some((data, mime)) = history.get_photo(auth.user.id, message_id).await? else {
        return Err(AppError::not_found_msg("사진을 찾을 수 없어요."));
    };
    Response::builder()
        .header(header::CONTENT_TYPE, mime)
        // 민감정보라 브라우저 공용 캐시·프록시에 남기지 않는다.
        .header(header::CACHE_CONTROL, "private, no-store")
        .body(Body::from(data))
        .map_err(|_| AppError::internal())
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/chat/photo", post(chat_photo_drugs))
        .route("/api/v1/chat/photo-cards/{message_id}", patch(mark_photo))
        .route("/api/v1/chat/photos/{message_id}", get(get_photo))
        // axum 기본 2MB 제한을 끄고 사진 한도(10MB+1)는 직접 잰다.
        .layer(DefaultBodyLimit::disable())
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

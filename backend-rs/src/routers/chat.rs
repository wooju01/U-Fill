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
    schemas::chat::{
        ChatPhotoResponse, EnvelopeRecordCard, EnvelopeRecordDrug, EnvelopeRecorded, PhotoCardMark,
        PhotoCardMarked,
    },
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
        .route("/api/v1/chat/envelope-record", post(envelope_record))
        .route("/api/v1/chat/photo-cards/{message_id}", patch(mark_photo))
        .route("/api/v1/chat/photos/{message_id}", get(get_photo))
        // axum 기본 2MB 제한을 끄고 사진 한도(10MB+1)는 직접 잰다.
        .layer(DefaultBodyLimit::disable())
}

/// 카드 JSON 검증 한 줄 (Python `exc.errors(include_input=False)`와 같아 입력을 담지 않음).
fn record_detail(kind: &str, loc: Value, msg: String, ctx: Option<Value>) -> Value {
    let mut out = serde_json::json!({"type": kind, "loc": loc, "msg": msg});
    if let Some(ctx) = ctx {
        out["ctx"] = ctx;
    }
    out
}

/// 카드의 필수 문자열 하나 (없음·형식·길이 순서로 본다).
fn record_required_text(
    obj: &Value,
    field: &str,
    loc: Value,
    max: usize,
    details: &mut Vec<Value>,
) -> Option<String> {
    match obj.get(field).unwrap_or(&Value::Null) {
        Value::Null => {
            details.push(record_detail(
                "missing",
                loc,
                "Field required".to_string(),
                None,
            ));
            None
        }
        Value::String(raw) => {
            let len = raw.chars().count();
            if len < 1 {
                details.push(record_detail(
                    "string_too_short",
                    loc,
                    "String should have at least 1 character".to_string(),
                    Some(serde_json::json!({"min_length": 1})),
                ));
                None
            } else if len > max {
                details.push(record_detail(
                    "string_too_long",
                    loc,
                    format!("String should have at most {max} characters"),
                    Some(serde_json::json!({"max_length": max})),
                ));
                None
            } else {
                Some(raw.clone())
            }
        }
        _ => {
            details.push(record_detail(
                "string_type",
                loc,
                "Input should be a valid string".to_string(),
                None,
            ));
            None
        }
    }
}

/// 카드의 선택 문자열 하나 (null이면 없음, 길이는 잰다).
fn record_optional_text(
    obj: &Value,
    field: &str,
    loc: Value,
    max: usize,
    details: &mut Vec<Value>,
) -> Option<Option<String>> {
    match obj.get(field).unwrap_or(&Value::Null) {
        Value::Null => Some(None),
        Value::String(raw) => {
            if raw.chars().count() > max {
                details.push(record_detail(
                    "string_too_long",
                    loc,
                    format!("String should have at most {max} characters"),
                    Some(serde_json::json!({"max_length": max})),
                ));
                None
            } else {
                Some(Some(raw.clone()))
            }
        }
        _ => {
            details.push(record_detail(
                "string_type",
                loc,
                "Input should be a valid string".to_string(),
                None,
            ));
            None
        }
    }
}

/// 카드의 선택 정수 하나 (null이면 없음, 범위는 잰다).
fn record_optional_int(
    obj: &Value,
    field: &str,
    loc: Value,
    min: i64,
    max: i64,
    details: &mut Vec<Value>,
) -> Option<Option<i64>> {
    match obj.get(field).unwrap_or(&Value::Null) {
        Value::Null => Some(None),
        Value::Number(n) => match n.as_i64() {
            None => {
                // 소수점 있는 수는 전용 문구 (pydantic 실측).
                let (kind, msg) = if n.is_f64() {
                    (
                        "int_from_float",
                        "Input should be a valid integer, got a number with a fractional part",
                    )
                } else {
                    ("int_type", "Input should be a valid integer")
                };
                details.push(record_detail(kind, loc, msg.to_string(), None));
                None
            }
            Some(v) => {
                if v < min {
                    details.push(record_detail(
                        "greater_than_equal",
                        loc,
                        format!("Input should be greater than or equal to {min}"),
                        Some(serde_json::json!({"ge": min})),
                    ));
                    None
                } else if v > max {
                    details.push(record_detail(
                        "less_than_equal",
                        loc,
                        format!("Input should be less than or equal to {max}"),
                        Some(serde_json::json!({"le": max})),
                    ));
                    None
                } else {
                    Some(Some(v))
                }
            }
        },
        _ => {
            details.push(record_detail(
                "int_type",
                loc,
                "Input should be a valid integer".to_string(),
                None,
            ));
            None
        }
    }
}

/// 모달 약 하나를 검사한다 (파이썬 `EnvelopeRecordDrug`과 같은 순서).
fn check_record_drug(
    item: &Value,
    index: usize,
    details: &mut Vec<Value>,
) -> Option<EnvelopeRecordDrug> {
    if !item.is_object() {
        details.push(record_detail(
            "model_type",
            serde_json::json!(["drugs", index]),
            "Input should be an object".to_string(),
            Some(serde_json::json!({"class_name": "EnvelopeRecordDrug"})),
        ));
        return None;
    }
    let at = |field: &str| serde_json::json!(["drugs", index, field]);
    let name = record_required_text(item, "name", at("name"), 200, details);
    let amount = record_optional_text(item, "amount", at("amount"), 20, details);
    let unit = record_optional_text(item, "unit", at("unit"), 20, details);
    let times_per_day =
        record_optional_int(item, "times_per_day", at("times_per_day"), 1, 24, details);
    let days = record_optional_int(item, "days", at("days"), 1, 3650, details);
    let timing = record_optional_text(item, "timing", at("timing"), 50, details);
    let imprint = record_optional_text(item, "imprint", at("imprint"), 80, details);
    Some(EnvelopeRecordDrug {
        name: name?,
        amount: amount?,
        unit: unit?,
        times_per_day: times_per_day?,
        days: days?,
        timing: timing?,
        imprint: imprint?,
    })
}

/// 카드 JSON 글 하나를 검사한다 (파이썬 `EnvelopeRecordCard.model_validate_json`과 같음).
fn parse_record_card(raw: &str) -> Result<EnvelopeRecordCard, AppError> {
    let mut details = Vec::new();
    let value: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(exc) => {
            details.push(record_detail(
                "json_invalid",
                serde_json::json!([]),
                format!("Invalid JSON: {exc}"),
                Some(serde_json::json!({"error": exc.to_string()})),
            ));
            return Err(
                AppError::new("VALIDATION_ERROR", "찾은 약 목록이 올바르지 않아요.", 422)
                    .with_details(serde_json::json!({"errors": details})),
            );
        }
    };
    if !value.is_object() {
        details.push(record_detail(
            "model_type",
            serde_json::json!([]),
            "Input should be an object".to_string(),
            Some(serde_json::json!({"class_name": "EnvelopeRecordCard"})),
        ));
        return Err(record_card_error(details));
    }
    let mut kind = "envelope".to_string();
    let mut drugs = Vec::new();
    let mut dispense_date = None;
    match value.get("kind").unwrap_or(&Value::Null) {
        Value::Null => {}
        Value::String(k) if k == "envelope" || k == "pill" => kind = k.clone(),
        _ => details.push(record_detail(
            "literal_error",
            serde_json::json!(["kind"]),
            "Input should be 'envelope' or 'pill'".to_string(),
            Some(serde_json::json!({"expected": "'envelope' or 'pill'"})),
        )),
    }
    match value.get("drugs").unwrap_or(&Value::Null) {
        Value::Array(items) => {
            if items.is_empty() {
                details.push(record_detail(
                    "too_short",
                    serde_json::json!(["drugs"]),
                    "List should have at least 1 item after validation, not 0".to_string(),
                    Some(serde_json::json!({"field_type": "List", "min_length": 1, "actual_length": 0})),
                ));
            } else if items.len() > 30 {
                details.push(record_detail(
                    "too_long",
                    serde_json::json!(["drugs"]),
                    format!(
                        "List should have at most 30 items after validation, not {}",
                        items.len()
                    ),
                    Some(serde_json::json!({"field_type": "List", "max_length": 30, "actual_length": items.len()})),
                ));
            } else {
                for (i, item) in items.iter().enumerate() {
                    if let Some(d) = check_record_drug(item, i, &mut details) {
                        drugs.push(d);
                    }
                }
            }
        }
        Value::Null => details.push(record_detail(
            "missing",
            serde_json::json!(["drugs"]),
            "Field required".to_string(),
            None,
        )),
        _ => details.push(record_detail(
            "list_type",
            serde_json::json!(["drugs"]),
            "Input should be a valid array".to_string(),
            None,
        )),
    }
    match value.get("dispense_date").unwrap_or(&Value::Null) {
        Value::Null => {}
        Value::String(d) => {
            if d.len() != 8 || !d.bytes().all(|b| b.is_ascii_digit()) {
                details.push(record_detail(
                    "string_pattern_mismatch",
                    serde_json::json!(["dispense_date"]),
                    "String should match pattern '^\\d{8}$'".to_string(),
                    Some(serde_json::json!({"pattern": "^\\d{8}$"})),
                ));
            } else {
                dispense_date = Some(d.clone());
            }
        }
        _ => details.push(record_detail(
            "string_type",
            serde_json::json!(["dispense_date"]),
            "Input should be a valid string".to_string(),
            None,
        )),
    }
    if !details.is_empty() {
        return Err(record_card_error(details));
    }
    Ok(EnvelopeRecordCard {
        kind,
        drugs,
        dispense_date,
    })
}

fn record_card_error(details: Vec<Value>) -> AppError {
    AppError::new("VALIDATION_ERROR", "찾은 약 목록이 올바르지 않아요.", 422)
        .with_details(serde_json::json!({"errors": details}))
}

/// 모달의 분석 결과를 그대로 대화에 남긴다 (모달이 이미 물어봐서 규칙을 태우지 않음).
/// 분석한 사진(보기용으로 줄인 것)과 찾은 약 목록만 남긴다 — 사용자 말(사진) + 카드.
async fn envelope_record(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthContext>,
    mut multipart: Multipart,
) -> Result<Json<EnvelopeRecorded>, AppError> {
    use crate::validate as v;
    let mut card_raw: Option<String> = None;
    let mut image: Option<(Option<String>, Vec<u8>)> = None;
    let mut question = String::new();
    let mut conversation_id: Option<i64> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| AppError::new("VALIDATION_ERROR", "요청 값이 올바르지 않습니다.", 422))?
    {
        let name = field.name().unwrap_or("").to_string();
        if name == "card" && card_raw.is_none() {
            card_raw = Some(field.text().await.map_err(|_| {
                AppError::new("VALIDATION_ERROR", "요청 값이 올바르지 않습니다.", 422)
            })?);
        } else if name == IMAGE_FIELD && image.is_none() {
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
    // 글자 수 한도 (Python `Form(max_length=...)`와 같음).
    if question.chars().count() > 2000 {
        return Err(AppError::validation(Value::Array(vec![
            v::string_too_long(v::bloc("question"), Value::String(question.clone()), 2000),
        ])));
    }
    let Some(card_raw) = card_raw else {
        return Err(AppError::validation(Value::Array(vec![v::missing(
            v::bloc("card"),
            v::redact_input("card", Value::Null),
        )])));
    };
    if card_raw.chars().count() > 20000 {
        return Err(AppError::validation(Value::Array(vec![
            v::string_too_long(v::bloc("card"), Value::String(card_raw.clone()), 20000),
        ])));
    }
    let (forms, consents, history) = repos(&state);
    // 사진에서 읽은 약 정보를 남기므로 건강정보 동의가 있어야 한다.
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
    let parsed = parse_record_card(&card_raw)?;
    if parsed.kind == "pill" && parsed.drugs.len() != 1 {
        return Err(AppError::new(
            "VALIDATION_ERROR",
            "알약 사진은 후보 중 약 하나만 골라 남길 수 있어요.",
            422,
        ));
    }
    let mut photo = None;
    if let Some((content_type, data)) = image {
        images::check_image(content_type.as_deref(), data.len())?;
        photo = tokio::task::spawn_blocking(move || images::shrink_photo(&data))
            .await
            .map_err(|_| AppError::internal())?;
    }
    let source = if parsed.kind == "pill" {
        "pill_modal"
    } else {
        "envelope_modal"
    };
    let mut saved: std::collections::HashMap<String, Value> = serde_json::to_value(&parsed)
        .map_err(|_| AppError::internal())?
        .as_object()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .collect();
    saved.insert(
        "question".to_string(),
        Value::String(question.trim().to_string()),
    );
    saved.insert("source".to_string(), Value::String(source.to_string()));
    let jobs = state.chat_jobs.clone();
    let started = chat_jobs::save_photo_card(
        &history,
        &jobs,
        auth.user.id,
        conversation_id,
        &question,
        saved,
        photo,
    )
    .await?;
    Ok(Json(EnvelopeRecorded {
        disclaimer: crate::schemas::common::default_disclaimer(),
        conversation_id: started.conversation.id,
        message_id: started.answer.id,
    }))
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

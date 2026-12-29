//! F05 약 봉투 사진 분석. Python `routers/ocr_envelope.py`의 대응이다.
//!
//! multipart 수신·10MB+1 본문 한도·413은 여기서, 분석은 `crate::services::ocr`에
//! 실서비스 어댑터(`deps`)로 붙여 `spawn_blocking`에서 돌린다
//! (동기 분석이 서버를 막지 않게. Python도 스레드에서 돈다).

use axum::{
    Json,
    body::Body,
    extract::{DefaultBodyLimit, Multipart, State, multipart::Field},
    http::{HeaderValue, header},
    response::Response,
    routing::post,
};
use serde_json::Value;
use tokio::runtime::Handle;
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext,
    errors::{AppError, RequestId},
    schemas::ocr::{OcrEnvelopeEvent, OcrEnvelopeResponse},
    services::{self, images},
    state::AppState,
};

use super::deps::{NoLookup, RequestCatalog, RequestJobs, RequestOcr};

/// 분석용 사진 필드 이름. Python `analyze_envelope(image: UploadFile)`과 같다.
const IMAGE_FIELD: &str = "image";

/// 한 필드를 최대 `MAX_IMAGE_BYTES + 1`까지 읽는다.
/// Python `image.file.read(MAX_IMAGE_BYTES + 1)` 검사와 같다.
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
        // 한도를 넘기면 나머지를 버리고 413으로 돌려준다.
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

/// 사진 필드 하나를 꺼내 검사한다. 없으면 422다.
async fn receive_image(multipart: &mut Multipart) -> Result<Vec<u8>, AppError> {
    let mut found: Option<(Option<String>, Vec<u8>)> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| AppError::new("VALIDATION_ERROR", "요청 값이 올바르지 않습니다.", 422))?
    {
        let wanted = field.name().unwrap_or("") == IMAGE_FIELD;
        let got = read_capped(field).await?;
        if wanted && found.is_none() {
            found = Some(got);
        }
    }
    let Some((content_type, data)) = found else {
        // 사진 없이 부르면 422에 빠진 칸을 적는다 (FastAPI `Field(...)`와 같음).
        return Err(AppError::validation(Value::Array(vec![
            crate::validate::missing(
                crate::validate::bloc(IMAGE_FIELD),
                crate::validate::redact_input(IMAGE_FIELD, Value::Null),
            ),
        ])));
    };
    images::check_image(content_type.as_deref(), data.len())?;
    Ok(data)
}

/// 약 봉투 사진 분석. 사진 검사가 끝나면 동기 분석을 별 스레드에서 돌린다.
async fn analyze_envelope(
    State(state): State<AppState>,
    axum::Extension(_auth): axum::Extension<AuthContext>,
    mut multipart: Multipart,
) -> Result<Json<OcrEnvelopeResponse>, AppError> {
    let data = receive_image(&mut multipart).await?;
    let handle = Handle::current();
    let (result, sql_error) = tokio::task::spawn_blocking(move || {
        let catalog = RequestCatalog::of(&state, handle.clone());
        let jobs = RequestJobs::of(&state, handle.clone());
        let ocr = RequestOcr::of(&state, handle, true);
        let lookup: Option<&mut NoLookup> = None;
        let result =
            services::ocr::analyze_envelope(&ocr, &jobs, &catalog, &data, lookup, None, None);
        let sql_error = catalog.take_error().or_else(|| jobs.take_error());
        (result, sql_error)
    })
    .await
    .map_err(|_| AppError::internal())?;
    if let Some(err) = sql_error {
        return Err(err);
    }
    Ok(Json(result?))
}

/// 진행 상황 스트림. 사진 검사가 끝나면 동기 분석을 별 스레드에서 모아
/// NDJSON 한 줄씩 보낸다 (줄 순서·형식이 게이트다).
async fn analyze_envelope_stream(
    State(state): State<AppState>,
    axum::Extension(_auth): axum::Extension<AuthContext>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    mut multipart: Multipart,
) -> Result<Response, AppError> {
    let data = receive_image(&mut multipart).await?;
    let handle = Handle::current();
    let request_id = request_id.0.clone();
    let (events, sql_error) = tokio::task::spawn_blocking(move || {
        let catalog = RequestCatalog::of(&state, handle.clone());
        let jobs = RequestJobs::of(&state, handle.clone());
        let ocr = RequestOcr::of(&state, handle, true);
        let lookup: Option<&mut NoLookup> = None;
        let mut events = Vec::new();
        let result = services::ocr::analyze_envelope_stream(
            &ocr,
            &jobs,
            &catalog,
            &data,
            lookup,
            None,
            &mut |event: OcrEnvelopeEvent| events.push(event),
        );
        if let Err(err) = result
            && events.last().is_none_or(|last| last.event_type != "error")
        {
            events.push(services::ocr::error_event(&err, ""));
        }
        let sql_error = catalog.take_error().or_else(|| jobs.take_error());
        (events, sql_error)
    })
    .await
    .map_err(|_| AppError::internal())?;
    if let Some(err) = sql_error {
        return Err(err);
    }
    // 오류 줄의 빈 `request_id`를 채운다 (Python이 서버에서 채우는 것과 같음).
    let mut lines = Vec::with_capacity(events.len());
    for mut event in events {
        if event.event_type == "error"
            && let Some(error) = event.error.as_mut()
            && error.request_id.is_empty()
        {
            error.request_id = request_id.clone();
        }
        // 중첩까지 `None`인 칸을 뺀다 (Python `exclude_none=True`와 같음).
        let mut value = serde_json::to_value(&event).map_err(|_| AppError::internal())?;
        strip_nulls(&mut value);
        let mut line = serde_json::to_string(&value).map_err(|_| AppError::internal())?;
        line.push('\n');
        lines.push(line);
    }
    let stream = futures_util::stream::iter(lines.into_iter().map(Ok::<String, std::io::Error>));
    Response::builder()
        .header(header::CONTENT_TYPE, "application/x-ndjson")
        // 프록시가 모아서 한꺼번에 보내지 않게 (Python과 같음).
        .header(header::CACHE_CONTROL, "no-cache")
        .header(
            axum::http::HeaderName::from_static("x-accel-buffering"),
            HeaderValue::from_static("no"),
        )
        .body(Body::from_stream(stream))
        .map_err(|_| AppError::internal())
}

/// 분석 결과에서 직접 고친 약 이름을 사진 분석과 같은 기준으로 다시 찾는다.
async fn check_edited_name(
    State(state): State<AppState>,
    axum::Extension(_auth): axum::Extension<AuthContext>,
    body: Json<Value>,
) -> Result<Json<crate::schemas::ocr::EnvelopeNameCheckResponse>, AppError> {
    // Pydantic `Field(min_length=1, max_length=100)`와 같은 순서·형식으로 검사한다.
    let details = check_name_body(&body);
    if !details.is_empty() {
        return Err(AppError::validation(Value::Array(details)));
    }
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let handle = Handle::current();
    let (response, sql_error) = tokio::task::spawn_blocking(move || {
        let catalog = RequestCatalog::of(&state, handle);
        let lookup: Option<&mut NoLookup> = None;
        let response = services::ocr::check_edited_name(&catalog, &name, lookup);
        (response, catalog.take_error())
    })
    .await
    .map_err(|_| AppError::internal())?;
    if let Some(err) = sql_error {
        return Err(err);
    }
    Ok(Json(response))
}

/// 객체에서 값이 `null`인 칸을 뺀다 (배열 속 `null`은 둔다).
/// 스트림 한 줄이 Python `exclude_none=True`와 같아진다.
fn strip_nulls(value: &mut Value) {
    if let Some(obj) = value.as_object_mut() {
        let dead: Vec<String> = obj
            .iter()
            .filter(|(_, v)| v.is_null())
            .map(|(k, _)| k.clone())
            .collect();
        for key in dead {
            obj.remove(&key);
        }
        for (_, v) in obj.iter_mut() {
            strip_nulls(v);
        }
    } else if let Some(items) = value.as_array_mut() {
        for item in items.iter_mut() {
            strip_nulls(item);
        }
    }
}

/// 이름 본문을 검사한다 (없음·형식·길이 순서, Pydantic과 동일).
fn check_name_body(body: &Value) -> Vec<Value> {
    use crate::validate as v;
    let mut out = Vec::new();
    let raw = body.get("name");
    let Some(text) = raw.and_then(|x| x.as_str()) else {
        if raw.is_none() {
            out.push(v::missing(
                v::bloc("name"),
                v::redact_input("name", Value::Null),
            ));
        } else {
            out.push(serde_json::json!({
                "type": "string_type",
                "loc": ["body", "name"],
                "msg": "Input should be a valid string",
                "input": v::redact_input("name", raw.cloned().unwrap_or(Value::Null)),
            }));
        }
        return out;
    };
    let input = v::redact_input("name", Value::String(text.to_string()));
    if text.chars().count() < 1 {
        out.push(v::string_too_short(v::bloc("name"), input.clone(), 1));
    } else if text.chars().count() > 100 {
        out.push(v::string_too_long(v::bloc("name"), input.clone(), 100));
    }
    out
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/ocr/envelope", post(analyze_envelope))
        .route("/api/v1/ocr/envelope/stream", post(analyze_envelope_stream))
        .route("/api/v1/ocr/envelope/check-name", post(check_edited_name))
        // axum 기본 2MB 제한을 끄고 사진 한도(10MB+1)는 직접 잰다.
        .layer(DefaultBodyLimit::disable())
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

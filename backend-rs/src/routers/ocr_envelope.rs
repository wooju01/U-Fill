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

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use crate::{
    auth::AuthContext,
    config::Settings,
    errors::{AppError, RequestId},
    providers::{
        drug_label::{self, CancelledPermit, PermitReport},
        public_data::{FetchedDrug as ProviderDrug, dur, e_drug},
    },
    repositories::drugs::{SqlDrugsRepository, compact_name},
    schemas::ocr::{OcrEnvelopeEvent, OcrEnvelopeResponse},
    services::{
        self, analysis_photos as photo_store, images,
        ocr::{Lookup, NearQuery, is_front_match},
        repos::{AnalysisPhotos, ConsentForms, Consents},
    },
    state::AppState,
};

/// 동의·분석 사진 저장소 묶음. mock이면 메모리, 아니면 SQL이다.
fn repos(state: &AppState) -> (ConsentForms, Consents, AnalysisPhotos) {
    if state.use_mock_db() {
        (
            ConsentForms::Mock(state.mem.consent_forms.clone()),
            Consents::Mock(state.mem.consents.clone()),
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
            AnalysisPhotos::Sql(
                crate::repositories::analysis_photos::SqlAnalysisPhotosRepository::new(pool),
            ),
        )
    }
}

use super::deps::{RequestCatalog, RequestJobs, RequestOcr};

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
/// 끝나면 보기용으로 줄인 사진을 남긴다 (Python과 같음).
async fn analyze_envelope(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthContext>,
    mut multipart: Multipart,
) -> Result<Json<OcrEnvelopeResponse>, AppError> {
    let data = receive_image(&mut multipart).await?;
    let (forms, consents, photos) = repos(&state);
    photo_store::require_photo_consent(&forms, &consents, auth.user.id).await?;
    // 사진 동시 상한: 줄이 꽉 찼거나 오래 기다리면 429. 성공 지점에서만
    // `complete`를 부르고, 그 밖(`?`·실패 반환·패닉·취소)은 떨굴 때 오류로 친다.
    // `Arc`를 떼어 잡는다: 아래 `spawn_blocking`이 `state`를 옮기기 때문이다.
    let photo_gate = state.photo_gate.clone();
    let permit = photo_gate.enter().await?;
    let handle = Handle::current();
    let save_data = data.clone();
    let (result, sql_error) = tokio::task::spawn_blocking(move || {
        let catalog = RequestCatalog::of(&state, handle.clone());
        let jobs = RequestJobs::of(&state, handle.clone());
        let mut lookup = EnvelopeLookup::for_request(&state, handle.clone());
        let ocr = RequestOcr::of(&state, handle, true);
        let lookup = lookup.as_mut();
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
    let out = result?;
    photo_store::save_photo(&photos, auth.user.id, "envelope", Some(&save_data)).await;
    permit.complete(false);
    Ok(Json(out))
}

/// 진행 상황 스트림. 사진 검사가 끝나면 동기 분석을 별 스레드에서 모아
/// NDJSON 한 줄씩 보낸다 (줄 순서·형식이 게이트다).
async fn analyze_envelope_stream(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthContext>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    mut multipart: Multipart,
) -> Result<Response, AppError> {
    let data = receive_image(&mut multipart).await?;
    let (forms, consents, photos) = repos(&state);
    photo_store::require_photo_consent(&forms, &consents, auth.user.id).await?;
    // 사진 동시 상한: 줄이 꽉 찼거나 오래 기다리면 429. 성공 지점에서만
    // `complete`를 부르고, 그 밖(`?`·실패 반환·패닉·취소)은 떨굴 때 오류로 친다.
    // `Arc`를 떼어 잡는다: 아래 `spawn_blocking`이 `state`를 옮기기 때문이다.
    let photo_gate = state.photo_gate.clone();
    let permit = photo_gate.enter().await?;
    let handle = Handle::current();
    let request_id = request_id.0.clone();
    let save_data = data.clone();
    let (events, succeeded, sql_error) = tokio::task::spawn_blocking(move || {
        let catalog = RequestCatalog::of(&state, handle.clone());
        let jobs = RequestJobs::of(&state, handle.clone());
        let mut lookup = EnvelopeLookup::for_request(&state, handle.clone());
        let ocr = RequestOcr::of(&state, handle, true);
        let lookup = lookup.as_mut();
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
        let succeeded = result.is_ok();
        if let Err(err) = result
            && events.last().is_none_or(|last| last.event_type != "error")
        {
            events.push(services::ocr::error_event(&err, ""));
        }
        let sql_error = catalog.take_error().or_else(|| jobs.take_error());
        (events, succeeded, sql_error)
    })
    .await
    .map_err(|_| AppError::internal())?;
    if let Some(err) = sql_error {
        return Err(err);
    }
    // 분석에 성공했을 때만 보기용으로 줄인 사진을 남긴다 (Python과 같음).
    if succeeded {
        photo_store::save_photo(&photos, auth.user.id, "envelope", Some(&save_data)).await;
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
    permit.complete(false);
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
        let catalog = RequestCatalog::of(&state, handle.clone());
        let mut lookup = EnvelopeLookup::for_request(&state, handle);
        let lookup = lookup.as_mut();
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

/// 약 봉투 공공 API 조회를 기다리는 최대 시간 (Python `ENVELOPE_API_WAIT`와 같음).
/// 넘으면 그 API는 '찾지 못함'으로 보고 `report.timed_out`을 켠다.
const ENVELOPE_API_WAIT: Duration = Duration::from_secs(60);
/// 앞 조회가 끝나고 이만큼 지났으면(사진을 크게 다시 읽고 온 조회) 마감을 새로 잰다.
const ENVELOPE_WAIT_RESET: Duration = Duration::from_secs(10);
/// 검색어 하나당 API에서 받을 최대 건수 (짧은 검색어는 결과가 많음).
const ENVELOPE_FETCH_LIMIT: i64 = 30;
/// 앞글자로 찾을 때는 같은 글자로 시작하는 약이 많아 더 받는다 (저장은 읽은 이름과 닮은 약만).
const ENVELOPE_FRONT_LIMIT: i64 = 100;
/// 흐린 글자를 빈칸으로 둔 이름은 또렷한 글자로 찾아 결과가 많다 (저장은 모양이 맞는 약만).
const ENVELOPE_BLANK_LIMIT: i64 = 500;

/// 공공 API 실시간 조회를 쓸 수 있는지 (사람 약: 허가·DUR·e약 중 하나라도).
/// mock이거나 키가 없으면 거짓이라 조회 함수는 `None`이 된다
/// (Python `envelope_lookup_dep`의 `apis` 빈 목록 조건과 같음).
pub fn envelope_lookup_available(settings: &Settings) -> bool {
    (!settings.drug_permit_api_url.is_empty() && !settings.data_go_kr_api_key.is_empty())
        || (!settings.dur_api_url.is_empty() && !settings.dur_api_key.is_empty())
        || (!settings.e_drug_api_url.is_empty() && !settings.data_go_kr_api_key.is_empty())
}

/// 검색어 하나당 API에서 받을 최대 건수 (near 좁힘이 있으면 더 받는다).
pub fn envelope_limit(term: &str, near: &HashMap<String, NearQuery>) -> i64 {
    match near.get(term) {
        Some(NearQuery::Blanks(_)) => ENVELOPE_BLANK_LIMIT,
        Some(NearQuery::Names(_)) => ENVELOPE_FRONT_LIMIT,
        None => ENVELOPE_FETCH_LIMIT,
    }
}

/// 제품명 비교용: 괄호 안을 빼고 띄어쓰기를 뺀다.
/// Python `form_base`의 근사다 (함량·괄호 없는 이름은 같다).
fn squashed_name(product: &str) -> String {
    let mut out = String::new();
    let mut depth: u32 = 0;
    for c in product.chars() {
        if c == '(' {
            depth += 1;
        } else if c == ')' {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && !c.is_whitespace() {
            out.push(c);
        }
    }
    out
}

/// near 조건으로 찾은 약만 남긴다 (Python `store`의 near 필터와 같음).
/// 조건이 없는 검색어는 그대로 둔다.
pub fn envelope_filter(
    term: &str,
    near: &HashMap<String, NearQuery>,
    fetched: Vec<ProviderDrug>,
) -> Vec<ProviderDrug> {
    let Some(query) = near.get(term) else {
        return fetched;
    };
    fetched
        .into_iter()
        .filter(|d| match query {
            NearQuery::Names(names) => names
                .iter()
                .any(|n| is_front_match(n, term, &d.product_name)),
            NearQuery::Blanks(blanks) => blanks
                .iter()
                .any(|b| b.is_match(&squashed_name(&d.product_name))),
        })
        .collect()
}

/// 허가정보 설명서를 적재와 같은 모양으로 바꾼다 (`services::drugs`의 같은 함수와 같음).
fn label_to_fetched(label: &drug_label::DrugLabel) -> ProviderDrug {
    let mut merged: Vec<(String, Vec<String>)> = Vec::new();
    for s in &label.sections {
        match merged.iter_mut().find(|(t, _)| t == &s.section_type) {
            Some((_, parts)) => parts.push(s.body.clone()),
            None => merged.push((s.section_type.clone(), vec![s.body.clone()])),
        }
    }
    ProviderDrug {
        item_code: label.item_code.clone(),
        product_name: label.product_name.clone(),
        company_name: if label.company_name.is_empty() {
            None
        } else {
            Some(label.company_name.clone())
        },
        image_url: label.image_url.clone(),
        updated_at: label.updated_at,
        sections: merged
            .into_iter()
            .map(
                |(section_type, bodies)| crate::schemas::drugs::DrugSection {
                    section_type,
                    body: bodies.join("\n"),
                    source: label.source.clone(),
                },
            )
            .collect(),
        ingredients: label.ingredients.clone(),
        efficacy_group: None,
        etc_otc: if label.etc_otc.is_empty() {
            None
        } else {
            Some(label.etc_otc.clone())
        },
        narcotic_kind: label.narcotic.clone(),
        permit_status: None,
    }
}

/// 받은 약 중 이 출처 정보가 아직 없는 것만 저장한다 (임베딩 없이, 제품명 검색에 곧장 나옴).
/// 임베딩 마무리는 적재 스크립트 몫이다. 실패는 조용히 건너뛴다.
async fn store_fetched(repo: &SqlDrugsRepository, found: Vec<ProviderDrug>, source: &str) {
    for d in found {
        if d.item_code.is_empty() {
            continue;
        }
        // e약은요가 있는 약에는 허가정보를 넣지 않는다 (e약은요가 기본 정보).
        if source == drug_label::PERMIT_SOURCE
            && repo
                .has_source(&d.item_code, e_drug::SOURCE)
                .await
                .unwrap_or(true)
        {
            continue;
        }
        if repo.has_source(&d.item_code, source).await.unwrap_or(true) {
            continue;
        }
        let stored = match repo
            .sections_to_store(crate::ingest::to_repo_drug(d), source)
            .await
        {
            Ok(stored) => stored,
            Err(_) => continue,
        };
        let _ = repo.save_drug("human", stored, source, Vec::new()).await;
    }
}

/// 검색어 하나의 조회 결과 (report에 적을 것만 모은다).
#[derive(Default)]
struct TermOutcome {
    /// 허가정보가 제때 답함 (빈 결과도 답함).
    answered: bool,
    /// 허가정보가 알려 준 끝난 약.
    cancelled: Vec<CancelledPermit>,
    /// 앞에서 찾아 다음 API를 부르지 않아도 됨.
    found: bool,
}

/// 검색어 하나를 허가 → DUR → e약 순서로 찾아 저장한다.
/// 앞에서 찾았을 때만 다음을 부르지 않고, 실패는 조용히 건너뛰고 다음으로 간다.
async fn lookup_one_term(
    settings: Settings,
    pool: sqlx::PgPool,
    term: String,
    near: HashMap<String, NearQuery>,
    deadline: tokio::time::Instant,
) -> (String, TermOutcome) {
    let mut outcome = TermOutcome::default();
    let limit = envelope_limit(&term, &near);
    let repo = SqlDrugsRepository::new(pool);
    // 1. 의약품 제품 허가정보 (약 수·내용이 가장 많음).
    if !settings.drug_permit_api_url.is_empty() && !settings.data_go_kr_api_key.is_empty() {
        let client = drug_label::make_permit_search(&settings);
        match tokio::time::timeout_at(deadline, client.search_permit(&term, limit)).await {
            Ok(Some(found)) => {
                outcome.answered = true;
                outcome.cancelled = found.cancelled.clone();
                let labels: Vec<ProviderDrug> = found
                    .labels
                    .iter()
                    .filter(|l| !l.item_code.is_empty() && !l.sections.is_empty())
                    .map(label_to_fetched)
                    .collect();
                let filtered = envelope_filter(&term, &near, labels);
                // 허가가 끝난 바로 그 약을 찾았어도 다음으로 가지 않는다 (DUR 옛 정보 방지).
                outcome.found = !filtered.is_empty()
                    || outcome
                        .cancelled
                        .iter()
                        .any(|c| compact_name(&c.product_name) == compact_name(&term));
                store_fetched(&repo, filtered, drug_label::PERMIT_SOURCE).await;
                if outcome.found {
                    return (term, outcome);
                }
            }
            // 조회 실패·시간 초과 → 다음 API.
            _ => {}
        }
        if tokio::time::Instant::now() >= deadline {
            return (term, outcome);
        }
    }
    // 2. DUR 품목정보 (e약은요에 없는 전문의약품 보강).
    if !settings.dur_api_url.is_empty() && !settings.dur_api_key.is_empty() {
        let fetched = match dur::make_dur_client(&settings) {
            Ok(client) => {
                match tokio::time::timeout_at(deadline, client.search_by_name(&term, limit)).await {
                    Ok(Ok(found)) => Some(found),
                    _ => None,
                }
            }
            Err(_) => None,
        };
        if let Some(found) = fetched {
            let filtered = envelope_filter(&term, &near, found);
            outcome.found = !filtered.is_empty();
            store_fetched(&repo, filtered, dur::SOURCE).await;
            if outcome.found {
                return (term, outcome);
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return (term, outcome);
        }
    }
    // 3. e약은요 (일반의약품).
    if !settings.e_drug_api_url.is_empty() && !settings.data_go_kr_api_key.is_empty() {
        let fetched = match e_drug::make_e_drug_client(&settings) {
            Ok(client) => {
                match tokio::time::timeout_at(deadline, client.search_by_name(&term, limit)).await {
                    Ok(Ok(found)) => Some(found),
                    _ => None,
                }
            }
            Err(_) => None,
        };
        if let Some(found) = fetched {
            let filtered = envelope_filter(&term, &near, found);
            outcome.found = !filtered.is_empty();
            store_fetched(&repo, filtered, e_drug::SOURCE).await;
        }
    }
    (term, outcome)
}

/// 모아 둔 조회 결과 (호출 쪽 `report`에 옮긴다).
#[derive(Default)]
struct LookupOutcome {
    answered: Vec<String>,
    cancelled: Vec<CancelledPermit>,
    timed_out: bool,
}

/// 검색어들을 동시에 조회한다. 마감이 지나면 늦은 응답은 버리고 `timed_out`을 켠다.
async fn run_lookup(
    settings: Settings,
    pool: sqlx::PgPool,
    terms: Vec<String>,
    near: HashMap<String, NearQuery>,
    deadline: tokio::time::Instant,
) -> LookupOutcome {
    let mut out = LookupOutcome::default();
    let mut set = tokio::task::JoinSet::new();
    for term in terms {
        set.spawn(lookup_one_term(
            settings.clone(),
            pool.clone(),
            term,
            near.clone(),
            deadline,
        ));
    }
    loop {
        if set.is_empty() {
            break;
        }
        match tokio::time::timeout_at(deadline, set.join_next()).await {
            // 마감 초과: 늦은 응답은 버린다.
            Err(_) => {
                out.timed_out = true;
                set.abort_all();
                break;
            }
            Ok(None) => break,
            Ok(Some(Ok((term, one)))) => {
                if one.answered {
                    out.answered.push(term);
                }
                out.cancelled.extend(one.cancelled);
            }
            // 작업 실패는 조용히 건너뛴다.
            Ok(Some(Err(_))) => {}
        }
    }
    out
}

/// 약 봉투 공공 API 적재 조회. Python `envelope_lookup_dep`의 대응이다.
///
/// 검색어마다 허가 → DUR → e약 순서로 앞에서 못 찾았을 때만 다음을 부르고
/// (검색어끼리는 동시에), 합쳐서 최대 60초만 기다리며 늦은 응답은 버린다.
/// 새로 넣은 약의 상세 채우기·임베딩은 적재 스크립트 몫이다 (응답 뒤 백그라운드와 같음).
/// mock이거나 사람 약 API 설정이 없으면 `None`이다.
pub struct EnvelopeLookup {
    settings: Settings,
    pool: sqlx::PgPool,
    handle: Handle,
    report: PermitReport,
    deadline: Option<Instant>,
    last_end: Option<Instant>,
}

impl EnvelopeLookup {
    /// 요청 자리에서 만든다. mock·무키·풀 없음이면 `None`이다.
    pub fn for_request(state: &AppState, handle: Handle) -> Option<Self> {
        if state.settings.is_mock("drug_db") || !envelope_lookup_available(&state.settings) {
            return None;
        }
        let pool = state.pool.clone()?;
        Some(Self {
            settings: state.settings.clone(),
            pool,
            handle,
            report: PermitReport::default(),
            deadline: None,
            last_end: None,
        })
    }
}

impl Lookup for EnvelopeLookup {
    fn lookup(&mut self, terms: Vec<String>, near: Option<HashMap<String, NearQuery>>) {
        if terms.is_empty() {
            return;
        }
        // 사진을 크게 다시 읽고 온 조회(그 사이 오래 지남)는 마감을 새로 잰다.
        let now = Instant::now();
        if self.deadline.is_none()
            || self
                .last_end
                .is_some_and(|e| now.duration_since(e) > ENVELOPE_WAIT_RESET)
        {
            self.deadline = Some(now + ENVELOPE_API_WAIT);
        }
        let deadline = self.deadline.unwrap_or(now + ENVELOPE_API_WAIT);
        if Instant::now() >= deadline {
            self.report.timed_out = true;
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let tx_deadline = tokio::time::Instant::now() + remaining;
        let near = near.unwrap_or_default();
        // 실패는 안에서 삼키고 결과만 돌려준다 (밖에서는 `report`로 안내한다).
        let out = self.handle.block_on(run_lookup(
            self.settings.clone(),
            self.pool.clone(),
            terms,
            near,
            tx_deadline,
        ));
        self.report.answered.extend(out.answered);
        self.report.cancelled.extend(out.cancelled);
        if out.timed_out {
            tracing::info!("약 봉투 공공 API 조회 시간 초과 (60초)");
            self.report.timed_out = true;
        }
        self.last_end = Some(Instant::now());
    }

    fn report(&self) -> Option<&PermitReport> {
        Some(&self.report)
    }
}

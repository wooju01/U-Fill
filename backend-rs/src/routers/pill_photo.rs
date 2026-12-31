//! 알약 사진으로 약 찾기. Python `routers/pill_photo.py`의 대응이다.
//!
//! ① 겉모습·② 각인은 multipart 사진, ③ 약 찾기는 JSON(각인 고침)이다.
//! ①이 끝나면 앞·뒷면 사진을 줄여 남긴다 (건강정보 동의 필요, Python과 같음).
//! multipart 수신·10MB+1 본문 한도·413은 여기서, 분석(`crate::services::pill_photo`)은
//! ③만 실서비스 어댑터로 붙여 `spawn_blocking` 없이 바로 기다린다
//! (저장소 특성이 비동기라 블록하지 않는다). 앞면은 필수, 뒷면은 선택이다 (파일 이름이 없으면 없는 걸로 본다).

use axum::{
    extract::{DefaultBodyLimit, Multipart, State, multipart::Field},
    response::Json,
    routing::post,
};
use serde_json::json;
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext,
    errors::AppError,
    providers::vision::make_vision,
    schemas::pill::{
        PillCandidatesRequest, PillCandidatesResponse, PillImprintResponse, PillLookResponse,
    },
    services::{
        self, analysis_photos as photo_store, images,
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

/// 앞면·뒷면 사진 필드 이름. Python `read_look(front, back)`·`read_imprint(front, back, ...)`와 같다.
const FRONT_FIELD: &str = "front";
const BACK_FIELD: &str = "back";
/// 저장용 원래 사진 필드 이름. Python `front_photo`·`back_photo`와 같다.
const FRONT_PHOTO_FIELD: &str = "front_photo";
const BACK_PHOTO_FIELD: &str = "back_photo";
/// 세워 보낸 여부 필드 이름. Python `front_turned`·`back_turned`와 같다.
const FRONT_TURNED_FIELD: &str = "front_turned";
const BACK_TURNED_FIELD: &str = "back_turned";

/// 한 필드를 최대 `MAX_IMAGE_BYTES + 1`까지 읽는다.
/// Python `front.file.read(MAX_IMAGE_BYTES + 1)` 검사와 같다.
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

/// 글자 칸을 문자열로 읽는다.
async fn read_text(field: Field<'_>) -> Result<String, AppError> {
    let bytes = field.bytes().await.map_err(|_| {
        AppError::new(
            "INVALID_IMAGE",
            "사진을 읽을 수 없습니다. JPG나 PNG 사진을 올려 주세요.",
            400,
        )
    })?;
    String::from_utf8(bytes.to_vec()).map_err(|_| {
        AppError::validation(json!([{
            "loc": ["front_turned"],
            "msg": "켜짐 여부는 글자로 보내 주세요.",
        }]))
    })
}

/// '켜짐 여부' 글자 → 불리언. Python FastAPI `bool` 폼 값과 같은 자리다.
fn parse_turned(text: &str) -> Result<bool, AppError> {
    match text.trim().to_lowercase().as_str() {
        "true" | "1" | "yes" | "y" | "on" => Ok(true),
        "false" | "0" | "no" | "n" | "off" | "" => Ok(false),
        other => Err(AppError::validation(json!([{
            "loc": ["front_turned"],
            "msg": "켜짐 여부는 true/false로 보내 주세요.",
            "input": other,
        }]))),
    }
}

/// 앞면(필수)·뒷면(선택) 사진과 세워 보낸 여부, 저장용 원래 사진을 꺼내 검사한다.
async fn receive_photos(
    multipart: &mut Multipart,
) -> Result<
    (
        Vec<u8>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        bool,
        bool,
    ),
    AppError,
> {
    let mut front: Option<(Option<String>, Vec<u8>)> = None;
    let mut back: Option<(Option<String>, Vec<u8>)> = None;
    let mut front_photo: Option<(Option<String>, Vec<u8>)> = None;
    let mut back_photo: Option<(Option<String>, Vec<u8>)> = None;
    let mut front_turned = false;
    let mut back_turned = false;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| AppError::new("VALIDATION_ERROR", "요청 값이 올바르지 않습니다.", 422))?
    {
        let name = field.name().unwrap_or("").to_string();
        // 이름 없는 뒷면은 없는 걸로 본다 (Python `if back and back.filename`과 같다).
        let has_name = field.file_name().is_some_and(|n| !n.is_empty());
        if name == FRONT_TURNED_FIELD {
            front_turned = parse_turned(&read_text(field).await?)?;
        } else if name == BACK_TURNED_FIELD {
            back_turned = parse_turned(&read_text(field).await?)?;
        } else if name == FRONT_FIELD && front.is_none() {
            front = Some(read_capped(field).await?);
        } else if name == BACK_FIELD && has_name && back.is_none() {
            back = Some(read_capped(field).await?);
        } else if name == FRONT_PHOTO_FIELD && has_name && front_photo.is_none() {
            front_photo = Some(read_capped(field).await?);
        } else if name == BACK_PHOTO_FIELD && has_name && back_photo.is_none() {
            back_photo = Some(read_capped(field).await?);
        } else {
            // 모르는 칸은 버린다.
            let _ = field.bytes().await;
        }
    }
    let Some((content_type, data)) = front else {
        // 앞면 없이 부르면 422에 빠진 칸을 적는다 (FastAPI `File(...)`과 같음).
        return Err(AppError::validation(json!([crate::validate::missing(
            crate::validate::bloc(FRONT_FIELD),
            crate::validate::redact_input(FRONT_FIELD, serde_json::Value::Null),
        )])));
    };
    images::check_image(content_type.as_deref(), data.len())?;
    let back_data = match back {
        Some((content_type, data)) => {
            images::check_image(content_type.as_deref(), data.len())?;
            Some(data)
        }
        None => None,
    };
    // 저장용 원래 사진은 앞면 것이 있을 때만 쓴다 (Python과 같음).
    let (full_front, full_back) = match front_photo {
        Some((content_type, data)) => {
            images::check_image(content_type.as_deref(), data.len())?;
            let back_full = match back_photo {
                Some((content_type, data)) => {
                    images::check_image(content_type.as_deref(), data.len())?;
                    Some(data)
                }
                None => None,
            };
            (Some(data), back_full)
        }
        None => (None, None),
    };
    Ok((
        data,
        back_data,
        full_front,
        full_back,
        front_turned,
        back_turned,
    ))
}

/// 전체 받기 중복 실행 방지. Python `_pill_refresh_lock`과 같다.
static REFRESH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// ① 겉모습(모양·색·분할선·제형, Qwen3.5-4B). 앞면 필수·뒷면 선택.
/// 끝나면 앞·뒷면 사진을 줄여 저장한다 (Python과 같음).
async fn read_look(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthContext>,
    mut multipart: Multipart,
) -> Result<Json<PillLookResponse>, AppError> {
    let (front, back, full_front, full_back, _, _) = receive_photos(&mut multipart).await?;
    let (forms, consents, photos) = repos(&state);
    photo_store::require_photo_consent(&forms, &consents, auth.user.id).await?;
    // 사진 동시 상한: 줄이 꽉 찼거나 오래 기다리면 429. 성공 지점에서만
    // `complete`를 부르고, 그 밖(`?`·실패 반환·패닉·취소)은 떨굴 때 오류로 친다.
    let photo_gate = state.photo_gate.clone();
    let permit = photo_gate.enter().await?;
    let vision = make_vision(&state.settings);
    let out = services::pill_photo::read_look(&vision, &front, back.as_deref()).await?;
    let front_save = full_front.as_deref().unwrap_or(&front);
    photo_store::save_photo(&photos, auth.user.id, "pill_front", Some(front_save)).await;
    let back_save = full_back.as_deref().or(if full_front.is_none() {
        back.as_deref()
    } else {
        None
    });
    photo_store::save_photo(&photos, auth.user.id, "pill_back", back_save).await;
    permit.complete(false);
    Ok(Json(out))
}

/// ② 각인(Qwen3.5-4B). 앞면 필수·뒷면 선택, 세워 보낸 면은 못 읽으면 뒤집어 한 번 더 읽는다.
async fn read_imprint(
    State(state): State<AppState>,
    axum::Extension(_auth): axum::Extension<AuthContext>,
    mut multipart: Multipart,
) -> Result<Json<PillImprintResponse>, AppError> {
    let (front, back, _, _, front_turned, back_turned) = receive_photos(&mut multipart).await?;
    // 사진 동시 상한: 줄이 꽉 찼거나 오래 기다리면 429. 성공 지점에서만
    // `complete`를 부르고, 그 밖(`?`·실패 반환·패닉·취소)은 떨굴 때 오류로 친다.
    let photo_gate = state.photo_gate.clone();
    let permit = photo_gate.enter().await?;
    let vision = make_vision(&state.settings);
    let out = services::pill_photo::read_imprint(
        &vision,
        &front,
        back.as_deref(),
        front_turned,
        back_turned,
    )
    .await?;
    permit.complete(false);
    Ok(Json(out))
}

/// ③ 약 찾기 (AI 없음, 식약처 낱알식별 정보).
async fn find_candidates(
    State(state): State<AppState>,
    axum::Extension(_auth): axum::Extension<AuthContext>,
    Json(body): Json<PillCandidatesRequest>,
) -> Result<Json<PillCandidatesResponse>, AppError> {
    // 일치도가 낮아 전체를 다시 받을 때만 뒤에서 실행한다.
    // 약 데이터가 mock이거나 키가 없으면 `None` (Python `pill_refresher_dep`과 같음).
    let can_refresh =
        !state.settings.is_mock("drug_db") && !state.settings.pill_id_api_key.is_empty();
    let now = chrono::Utc::now();
    let response = if state.settings.is_mock("drug_db") {
        services::pill_photo::search(
            &state.mem.pill_identities,
            &body.front,
            body.back.as_ref(),
            now,
            can_refresh,
        )
        .await?
    } else {
        let repo = crate::repositories::pill_identities::SqlPillIdentitiesRepository::new(
            state.pool.clone().expect("SQL 풀이 있어야 한다"),
        );
        services::pill_photo::search(&repo, &body.front, body.back.as_ref(), now, can_refresh)
            .await?
    };
    if response.refreshing && can_refresh {
        refresh_in_background(&state);
    }
    Ok(Json(response))
}

/// 낱알식별 정보를 뒤에서 전체로 다시 받는다 (이미 받는 중이면 하지 않음).
/// `can_refresh`가 참일 때만 부르므로 SQL 모드다.
fn refresh_in_background(state: &AppState) {
    let Ok(_guard) = REFRESH_LOCK.try_lock() else {
        return;
    };
    let Some(pool) = state.pool.clone() else {
        return;
    };
    let client = crate::providers::public_data::pill_id::make_pill_id_client(&state.settings);
    let repo = crate::repositories::pill_identities::SqlPillIdentitiesRepository::new(pool);
    tokio::spawn(async move {
        let _guard = _guard;
        let _ = services::pill_photo::spawn_refresh_all(
            client,
            repo,
            services::pill_photo::PAGE_ROWS,
            1,
        )
        .await;
    });
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/pills/look", post(read_look))
        .route("/api/v1/pills/imprint", post(read_imprint))
        .route("/api/v1/pills/candidates", post(find_candidates))
        // axum 기본 2MB 제한을 끄고 사진 한도(10MB+1)는 직접 잰다.
        .layer(DefaultBodyLimit::disable())
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

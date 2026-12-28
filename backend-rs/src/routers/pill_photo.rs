//! 알약 사진으로 약 찾기. Python `routers/pill_photo.py`의 대응이다.
//!
//! multipart 수신·10MB+1 본문 한도·413은 여기서, 분석(`crate::services::pill_photo`)은
//! 실서비스 어댑터(`deps`)로 붙여 `spawn_blocking`에서 돌린다.
//! 앞면은 필수, 뒷면은 선택이다 (파일 이름이 없으면 없는 걸로 본다).

use axum::{
    extract::{DefaultBodyLimit, Multipart, State, multipart::Field},
    response::Json,
    routing::post,
};
use tokio::runtime::Handle;
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext,
    errors::AppError,
    providers::vision::make_vision,
    schemas::pill::PillIdentifyResponse,
    services::{self, images},
    state::AppState,
};

use super::deps::RequestPills;

/// 앞면·뒷면 사진 필드 이름. Python `identify_pill(front, back)`과 같다.
const FRONT_FIELD: &str = "front";
const BACK_FIELD: &str = "back";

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

/// 앞면(필수)·뒷면(선택)을 꺼내 검사한다.
async fn receive_photos(multipart: &mut Multipart) -> Result<(Vec<u8>, Option<Vec<u8>>), AppError> {
    let mut front: Option<(Option<String>, Vec<u8>)> = None;
    let mut back: Option<(Option<String>, Vec<u8>)> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| AppError::new("VALIDATION_ERROR", "요청 값이 올바르지 않습니다.", 422))?
    {
        let name = field.name().unwrap_or("").to_string();
        // 이름 없는 뒷면은 없는 걸로 본다 (Python `if back and back.filename`과 같다).
        let has_name = field.file_name().is_some_and(|n| !n.is_empty());
        let got = read_capped(field).await?;
        if name == FRONT_FIELD && front.is_none() {
            front = Some(got);
        } else if name == BACK_FIELD && has_name && back.is_none() {
            back = Some(got);
        }
    }
    let Some((content_type, data)) = front else {
        // 앞면 없이 부르면 422에 빠진 칸을 적는다 (FastAPI `File(...)`과 같음).
        return Err(AppError::validation(serde_json::Value::Array(vec![
            crate::validate::missing(
                crate::validate::bloc(FRONT_FIELD),
                crate::validate::redact_input(FRONT_FIELD, serde_json::Value::Null),
            ),
        ])));
    };
    images::check_image(content_type.as_deref(), data.len())?;
    let back_data = match back {
        Some((content_type, data)) => {
            images::check_image(content_type.as_deref(), data.len())?;
            Some(data)
        }
        None => None,
    };
    Ok((data, back_data))
}

/// 전체 받기 중복 실행 방지. Python `_pill_refresh_lock`과 같다.
static REFRESH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 알약 사진으로 약 찾기. 앞면 필수·뒷면 선택, 동기 분석은 별 스레드에서 돌린다.
async fn identify_pill(
    State(state): State<AppState>,
    axum::Extension(_auth): axum::Extension<AuthContext>,
    mut multipart: Multipart,
) -> Result<Json<PillIdentifyResponse>, AppError> {
    let (front, back) = receive_photos(&mut multipart).await?;
    // 일치도가 낮아 전체를 다시 받을 때만 뒤에서 실행한다.
    // 약 데이터가 mock이거나 키가 없으면 `None` (Python `pill_refresher_dep`과 같음).
    let can_refresh =
        !state.settings.is_mock("drug_db") && !state.settings.pill_id_api_key.is_empty();
    let handle = Handle::current();
    let vision = make_vision(&state.settings);
    let now = chrono::Utc::now();
    let owned = state.clone();
    let (result, sql_error) = tokio::task::spawn_blocking(move || {
        let repo = RequestPills::of(&owned, handle.clone());
        let out = handle.block_on(services::pill_photo::identify_pill(
            &vision,
            &repo,
            &front,
            back.as_deref(),
            now,
            can_refresh,
        ));
        (out, repo.take_error())
    })
    .await
    .map_err(|_| AppError::internal())?;
    let response = result?;
    if let Some(err) = sql_error {
        return Err(err);
    }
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
        .route("/api/v1/pills/identify", post(identify_pill))
        // axum 기본 2MB 제한을 끄고 사진 한도(10MB+1)는 직접 잰다.
        .layer(DefaultBodyLimit::disable())
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

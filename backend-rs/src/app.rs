//! 라우터 조립. Python `main.create_app`의 자리다.
//!
//! 공개: `/health`, `/api/v1/auth/*`(핸들러가 토큰을 직접 본다).
//! `/docs`·`/openapi.json`은 `ENABLE_DOCS=true`일 때만 공개한다.
//! 그 밖의 `/api/v1` 아래는 로그인 필수다. 인증 검사는 보호 라우터에만 걸고
//! fallback(404)은 인증 밖에 둔다 (Python Starlette와 순서가 같다:
//! 라우트 매칭 먼저, 로그인 확인은 그 다음).

use axum::{
    Router,
    extract::{Request, State},
    http::HeaderValue,
    middleware::{self, Next},
    response::Response,
};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_swagger_ui::SwaggerUi;
use uuid::Uuid;

use crate::{
    auth,
    errors::{AppError, ErrorBody, RequestId, error_response},
    routers::{
        admin as admin_router, auth as auth_router, chat as chat_router,
        chat_agent as chat_agent_router, chat_ws as chat_ws_router, consents as consents_router,
        drugs_animal as drugs_animal_router, drugs_human as drugs_human_router,
        drugs_plant as drugs_plant_router, foods as foods_router,
        health::{self, HealthResponse},
        hospitals as hospitals_router, interactions as interactions_router,
        medications as medications_router, ocr_envelope as ocr_envelope_router,
        pharmacies as pharmacies_router, pill_photo as pill_photo_router,
        schedule as schedule_router, search as search_router,
        search_stream as search_stream_router, summary as summary_router,
        supplements as supplements_router,
    },
    state::AppState,
};

const REQUEST_ID_HEADER: &str = "x-request-id";

/// 요청마다 ID를 붙이고 응답 헤더로 돌려준다 (Python `add_request_id`와 동일).
/// 없으면 만든다. 오류 응답 본문에도 같은 값이 들어간다.
/// 덤으로 클라이언트 IP도 뽑아 둔다 (신뢰 프록시 뒤면 `X-Forwarded-For` 첫 값).
/// `layer`로 걸어 fallback(404)까지 감싼다 (`route_layer`는 fallback을 빼놓는다).
pub async fn request_id_middleware(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    let request_id = req
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string())
        .unwrap_or_else(|| Uuid::new_v4().simple().to_string());
    req.extensions_mut().insert(RequestId(request_id.clone()));
    let peer = req
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0);
    let forwarded = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    if let Some(ip) = crate::rate_limit::resolve_client_ip(
        peer,
        forwarded.as_deref(),
        &state.settings.trusted_proxies,
    ) {
        req.extensions_mut().insert(crate::rate_limit::ClientIp(ip));
    }
    let mut res = next.run(req).await;
    if let Ok(value) = HeaderValue::from_str(&request_id) {
        res.headers_mut().insert(REQUEST_ID_HEADER, value);
    }
    res
}

/// Authorization 헤더에서 Bearer 토큰을 꺼낸다.
fn bearer_token(req: &Request) -> Option<String> {
    req.headers()
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()
        .filter(|v| v.starts_with("Bearer ") && v.len() > "Bearer ".len())
        .map(|v| v["Bearer ".len()..].to_string())
}

/// 로그인 검사 + 슬라이딩 갱신. 보호 라우터에만 `route_layer`로 건다
/// (라우트 매칭이 먼저라 없는 경로는 404로 빠진다).
/// 성공하면 `AuthContext`를 넣어주고, 같은 세션으로 만료만 연장한 토큰을
/// `X-Access-Token` 응답 헤더로 돌려준다 (Python `auth_context_dep`과 동일).
async fn auth_middleware(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let request_id = req
        .extensions()
        .get::<RequestId>()
        .map(|r| r.0.clone())
        .unwrap_or_default();
    let ctx = match bearer_token(&req) {
        Some(token) => auth::authenticate(&state, &token).await,
        None => Err(AppError::unauthorized()),
    };
    let ctx = match ctx {
        Ok(ctx) => ctx,
        Err(err) => return error_response(&err, &request_id),
    };
    req.extensions_mut().insert(ctx.clone());
    let mut res = next.run(req).await;
    // 슬라이딩: 갱신에 실패할 일은 없으니(방금 검증한 값) 조용히 붙인다.
    let fresh = auth::create_access_token(
        &ctx.user.id.to_string(),
        &ctx.sid,
        &state.settings.jwt_secret_key,
        state.settings.jwt_expire_minutes,
        Some(ctx.login_at),
    );
    if let Ok(value) = HeaderValue::from_str(&fresh) {
        res.headers_mut()
            .insert(auth::REFRESHED_TOKEN_HEADER, value);
    }
    res
}

/// 보호 라우터를 감싼다. 토큰 검사·슬라이딩 갱신이 붙는다.
/// 라우트를 먼저 등록한 뒤에 씌운다 (빈 라우터에 걸면 패닉이 나므로 순서가 중요하다).
pub fn protect(router: Router<AppState>, state: &AppState) -> Router<AppState> {
    router.route_layer(middleware::from_fn_with_state(
        state.clone(),
        auth_middleware,
    ))
}

/// 사진 파이프라인 입구 5곳. Python `middleware/photo_gate.py`의 `PHOTO_PATHS`와 같다.
const PHOTO_PATHS: [&str; 5] = [
    "/api/v1/chat/photo",
    "/api/v1/ocr/envelope",
    "/api/v1/ocr/envelope/stream",
    "/api/v1/pills/look",
    "/api/v1/pills/imprint",
];

/// 사진 동시 상한 문. 인증·DB 사용 전에 줄을 세운다 (Python 미들웨어와 같은 지점).
/// 응답이 끝나면 상태로 표본을 남긴다 (5xx 오류·4xx 제외·그 밖 성공).
/// 패닉·취소로 응답을 못 끝내면 자리가 떨구면서 오류로 친다.
async fn photo_gate_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    if req.method() != axum::http::Method::POST || !PHOTO_PATHS.contains(&req.uri().path()) {
        return next.run(req).await;
    }
    let permit = match state.photo_gate.enter().await {
        Ok(permit) => permit,
        Err(err) => {
            let request_id = req
                .extensions()
                .get::<RequestId>()
                .map(|r| r.0.clone())
                .unwrap_or_default();
            return error_response(&err, &request_id);
        }
    };
    let res = next.run(req).await;
    permit.complete_status(res.status().as_u16());
    res
}

/// 사진 라우터를 감싼다. 문이 바깥(인증보다 먼저), 토큰 검사가 안쪽이다.
pub fn protect_photo(router: Router<AppState>, state: &AppState) -> Router<AppState> {
    protect(router, state).route_layer(middleware::from_fn_with_state(
        state.clone(),
        photo_gate_middleware,
    ))
}

/// 없는 경로 404 (Starlette 기본 문구를 표준 형식에 담는다).
pub async fn fallback_404(req: Request) -> Response {
    let request_id = req
        .extensions()
        .get::<RequestId>()
        .map(|r| r.0.clone())
        .unwrap_or_default();
    error_response(&AppError::not_found(), &request_id)
}

#[derive(OpenApi)]
#[openapi(components(schemas(HealthResponse, ErrorBody)))]
struct ApiDoc;

pub fn build_router(state: AppState) -> Router {
    // 공개 라우터: health + auth (auth 핸들러가 토큰을 직접 검사해 401을 낸다).
    // 보호 라우터: 그 밖의 전부. 모듈마다 `protect`로 감싸 merge한다
    // (빈 라우터에 `route_layer`를 걸면 패닉이 나므로 모듈별로 건다).
    let protected = Router::<AppState>::new()
        .merge(protect(admin_router::router(), &state))
        .merge(protect(consents_router::router(), &state))
        .merge(protect(medications_router::router(), &state))
        .merge(protect(drugs_human_router::router(), &state))
        .merge(protect(drugs_animal_router::router(), &state))
        .merge(protect(supplements_router::router(), &state))
        .merge(protect(foods_router::router(), &state))
        .merge(protect(schedule_router::router(), &state))
        .merge(protect(summary_router::router(), &state))
        .merge(protect(interactions_router::router(), &state))
        .merge(protect(drugs_plant_router::router(), &state))
        .merge(protect(search_router::router(), &state))
        .merge(protect(search_stream_router::router(), &state))
        .merge(protect(pharmacies_router::router(), &state))
        .merge(protect(hospitals_router::router(), &state))
        .merge(protect_photo(ocr_envelope_router::router(), &state))
        .merge(protect_photo(pill_photo_router::router(), &state))
        .merge(protect_photo(chat_router::router(), &state))
        .merge(protect(chat_agent_router::router(), &state));

    let openapi_router: OpenApiRouter<AppState> = OpenApiRouter::with_openapi(ApiDoc::openapi())
        .merge(health::openapi_router())
        .merge(admin_router::openapi_router())
        .merge(auth_router::openapi_router())
        .merge(consents_router::openapi_router())
        .merge(medications_router::openapi_router())
        .merge(drugs_human_router::openapi_router())
        .merge(drugs_animal_router::openapi_router())
        .merge(supplements_router::openapi_router())
        .merge(foods_router::openapi_router())
        .merge(schedule_router::openapi_router())
        .merge(summary_router::openapi_router())
        .merge(interactions_router::openapi_router())
        .merge(drugs_plant_router::openapi_router())
        .merge(search_router::openapi_router())
        .merge(search_stream_router::openapi_router())
        .merge(pharmacies_router::openapi_router())
        .merge(hospitals_router::openapi_router())
        .merge(ocr_envelope_router::openapi_router())
        .merge(pill_photo_router::openapi_router())
        .merge(chat_router::openapi_router());
    let (router, api) = openapi_router.split_for_parts();
    // API 문서는 `ENABLE_DOCS=true`일 때만 노출한다 (기본값 꺼짐, 운영).
    let router = if state.settings.enable_docs {
        router.merge(SwaggerUi::new("/docs").url("/openapi.json", api))
    } else {
        router
    };

    // 요청 ID 미들웨어는 `layer`로 걸어 fallback(404)까지 감싼다
    // (`route_layer`는 fallback을 빼놓는다). 인증은 보호 라우터에만 걸고
    // fallback은 인증 밖에 둔다. 보안 헤더도 같은 층에 둔다
    // (Caddy가 내려가 있어 백엔드가 직접 내보낸다. HSTS는 HTTPS 종단
    // 몫이라 넣지 않는다. 프론트 정적 파일 쪽은 Caddy 재기동 때 별도로 한다).
    Router::<AppState>::new()
        .merge(router)
        .merge(auth_router::router())
        .merge(chat_ws_router::router())
        .merge(protected)
        .fallback(fallback_404)
        .layer(middleware::from_fn(security_headers_middleware))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            request_id_middleware,
        ))
        .with_state(state)
}

/// 보안 응답 헤더. Caddy 대신 백엔드가 직접 내보낸다.
async fn security_headers_middleware(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    res
}

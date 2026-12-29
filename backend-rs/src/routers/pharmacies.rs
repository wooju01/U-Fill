//! F13 약국 찾기. Python `routers/pharmacies.py`의 대응이다.
//!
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
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext, errors::AppError, services::pharmacy_places as service, state::AppState,
    validate as v,
};

/// 약국 번호 모양. Python `Path(pattern=r"^[A-Z0-9]{4,12}$")`와 같다.
static PLACE_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[A-Z0-9]{4,12}$").expect("고정 정규식"));

/// 본문 숫자를 꺼낸다. 글자는 숫자로 바꿔 보고, 다른 모양은 Pydantic과 같은 422를 낸다.
fn parse_coord(body: &Value, field: &str) -> Result<f64, Value> {
    let loc = v::bloc(field);
    let missing = || v::missing(loc.clone(), body.clone());
    let wrong_type = || {
        json!({
            "type": "float_type",
            "loc": loc,
            "msg": "Input should be a valid number",
            "input": body.get(field).cloned().unwrap_or(Value::Null),
        })
    };
    match body.get(field) {
        None => Err(missing()),
        Some(Value::Number(n)) => n.as_f64().ok_or_else(wrong_type),
        Some(Value::String(raw)) => raw.parse::<f64>().map_err(|_| {
            json!({
                "type": "float_parsing",
                "loc": loc,
                "msg": "Input should be a valid number, unable to parse string as a number",
                "input": Value::String(raw.clone()),
            })
        }),
        Some(_) => Err(wrong_type()),
    }
}

/// 범위 검사. Python `Field(ge=.., le=..)`와 같은 모양으로 422를 낸다.
fn check_range(value: f64, field: &str, input: &Value, min: f64, max: f64) -> Result<(), Value> {
    let loc = v::bloc(field);
    if value < min {
        return Err(json!({
            "type": "greater_than_equal",
            "loc": loc,
            "msg": format!("Input should be greater than or equal to {min}"),
            "input": input.clone(),
            "ctx": {"ge": min},
        }));
    }
    if value > max {
        return Err(json!({
            "type": "less_than_equal",
            "loc": loc,
            "msg": format!("Input should be less than or equal to {max}"),
            "input": input.clone(),
            "ctx": {"le": max},
        }));
    }
    Ok(())
}

/// 지역 1건 검사. Python `NearbyArea`와 같은 모양으로 422를 낸다.
/// 목록 안 위치라 `loc`에 숫자 자리가 들어간다 (`validate.rs` 자리가 문자열만 받으므로 여기서 직접 만든다).
fn parse_area(item: &Value, index: usize) -> Result<(), Value> {
    let at = |field: &str| -> Value { json!(["body", "areas", index, field]) };
    let missing = |field: &str| -> Value {
        json!({"type": "missing", "loc": at(field), "msg": "Field required", "input": item.clone()})
    };
    let too_short = |field: &str, min: usize| -> Value {
        json!({
            "type": "string_too_short",
            "loc": at(field),
            "msg": format!("String should have at least {min} characters"),
            "input": item[field].clone(),
            "ctx": {"min_length": min},
        })
    };
    let too_long = |field: &str, max: usize| -> Value {
        json!({
            "type": "string_too_long",
            "loc": at(field),
            "msg": format!("String should have at most {max} characters"),
            "input": item[field].clone(),
            "ctx": {"max_length": max},
        })
    };
    let not_string = |field: &str| -> Value {
        json!({
            "type": "string_type",
            "loc": at(field),
            "msg": "Input should be a valid string",
            "input": item[field].clone(),
        })
    };
    let obj = match item.as_object() {
        Some(obj) => obj,
        None => {
            return Err(json!({
                "type": "model_type",
                "loc": ["body", "areas", index],
                "msg": "Input should be a valid dictionary",
                "input": item.clone(),
            }));
        }
    };
    // 시·도 2–20자
    match obj.get("sido") {
        None => return Err(missing("sido")),
        Some(Value::String(sido)) => {
            let len = sido.chars().count();
            if len < 2 {
                return Err(too_short("sido", 2));
            }
            if len > 20 {
                return Err(too_long("sido", 20));
            }
        }
        Some(_) => return Err(not_string("sido")),
    }
    // 시·군·구 20자 상한. 세종처럼 없으면 빈 글자라 비워도 된다
    match obj.get("sigungu") {
        None | Some(Value::String(_)) => {}
        Some(_) => return Err(not_string("sigungu")),
    }
    if let Some(Value::String(sigungu)) = obj.get("sigungu")
        && sigungu.chars().count() > 20
    {
        return Err(too_long("sigungu", 20));
    }
    Ok(())
}

/// `NearbyRequest` 검사. 모르는 필드(`radius_km` 등)는 Python처럼 그냥 둔다.
/// 병원 라우터와 함께 쓴다.
pub(crate) fn parse_nearby(body: &Value) -> Result<(f64, f64), AppError> {
    if !body.is_object() {
        return Err(AppError::validation(json!([{
            "type": "model_type",
            "loc": ["body"],
            "msg": "Input should be a valid dictionary",
            "input": body,
        }])));
    }
    let mut details = Vec::new();
    // 우리나라 범위 밖 좌표는 받지 않는다
    let lat = match parse_coord(body, "lat") {
        Ok(lat) => match check_range(lat, "lat", &body["lat"], 32.0, 39.5) {
            Ok(()) => Some(lat),
            Err(detail) => {
                details.push(detail);
                None
            }
        },
        Err(detail) => {
            details.push(detail);
            None
        }
    };
    let lng = match parse_coord(body, "lng") {
        Ok(lng) => match check_range(lng, "lng", &body["lng"], 124.0, 132.5) {
            Ok(()) => Some(lng),
            Err(detail) => {
                details.push(detail);
                None
            }
        },
        Err(detail) => {
            details.push(detail);
            None
        }
    };
    // 위치 둘레의 시·군·구 12곳까지 (화면이 카카오로 찾음). 있으면 그 지역 전체에서 찾아 문 닫은 곳도 나온다
    match body.get("areas") {
        None => {}
        Some(Value::Array(items)) => {
            if items.len() > 12 {
                details.push(json!({
                    "type": "too_long",
                    "loc": ["body", "areas"],
                    "msg": format!("List should have at most 12 items after validation, not {}", items.len()),
                    "input": body["areas"].clone(),
                    "ctx": {"field_type": "List", "max_length": 12, "actual_length": items.len()},
                }));
            } else {
                for (i, item) in items.iter().enumerate() {
                    if let Err(detail) = parse_area(item, i) {
                        details.push(detail);
                    }
                }
            }
        }
        Some(_) => details.push(json!({
            "type": "list_type",
            "loc": ["body", "areas"],
            "msg": "Input should be a valid list",
            "input": body["areas"].clone(),
        })),
    }
    let (Some(lat), Some(lng)) = (lat, lng) else {
        return Err(AppError::validation(Value::Array(details)));
    };
    if let Some(err) = v::invalid_if_any(details) {
        return Err(err);
    }
    Ok((lat, lng))
}

/// 약국·병원 번호를 검사한다. Python `Path(pattern=...)`와 같은 모양으로 422를 낸다.
/// 병원 라우터와 함께 쓴다 (`param`은 경로 변수 이름).
pub(crate) fn parse_place_id(raw: &str, param: &str) -> Result<String, AppError> {
    if PLACE_ID.is_match(raw) {
        return Ok(raw.to_string());
    }
    Err(AppError::validation(json!([{
        "type": "string_pattern_mismatch",
        "loc": ["path", param],
        "msg": "String should match pattern '^[A-Z0-9]{4,12}$'",
        "input": raw,
        "ctx": {"pattern": "^[A-Z0-9]{4,12}$"},
    }])))
}

/// 가까운 약국. 지역 목록은 예시(mock)에서는 쓰지 않는다.
async fn nearby(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    body: Json<Value>,
) -> Result<Json<Value>, AppError> {
    let value: &Value = &body;
    let (lat, lng) = parse_nearby(value)?;
    let response = service::find_nearby(&state, "pharmacy", lat, lng).await?;
    serde_json::to_value(response)
        .map(Json)
        .map_err(|_| AppError::internal())
}

/// 약국 상세.
async fn detail(
    State(state): State<AppState>,
    crate::rate_limit::Ip(_ip): crate::rate_limit::Ip,
    _auth: Extension<AuthContext>,
    Path(raw): Path<String>,
) -> Result<Json<Value>, AppError> {
    let pharmacy_id = parse_place_id(&raw, "pharmacy_id")?;
    let response = service::get_detail(&state, "pharmacy", &pharmacy_id).await?;
    serde_json::to_value(response)
        .map(Json)
        .map_err(|_| AppError::internal())
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/v1/pharmacies/nearby", post(nearby))
        .route("/api/v1/pharmacies/nearby/", post(nearby))
        .route("/api/v1/pharmacies/{pharmacy_id}", get(detail))
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

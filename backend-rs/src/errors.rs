//! 표준 오류 형식. Python `core/exceptions.py` + `schemas/common.py` ErrorResponse의 Rust 대응이다.
//!
//! 성공 응답과 오류 응답은 모두 `request_id`를 함께 돌려준다.
//! 형식: `{code, message, status, request_id, details}`.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

/// 요청마다 붙는 ID. 없으면 생성한다 (Python `add_request_id` 미들웨어와 동일).
#[derive(Debug, Clone)]
pub struct RequestId(pub String);

/// 서비스에서 던지는 오류. 라우터는 종류만 고르고, 형식은 여기서 맞춘다.
#[derive(Debug, Clone)]
pub struct AppError {
    pub code: &'static str,
    pub message: String,
    pub status: u16,
    pub details: Option<Value>,
}

impl AppError {
    pub fn new(code: &'static str, message: impl Into<String>, status: u16) -> Self {
        Self {
            code,
            message: message.into(),
            status,
            details: None,
        }
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    /// 로그인이 필요함 (401).
    pub fn unauthorized() -> Self {
        Self::new("UNAUTHORIZED", "로그인이 필요합니다.", 401)
    }

    /// 요청 값이 올바르지 않음 (422).
    pub fn validation(details: Value) -> Self {
        Self::new("VALIDATION_ERROR", "요청 값이 올바르지 않습니다.", 422).with_details(details)
    }

    /// 없는 경로 (404). Starlette 기본 문구(`Not Found`)를 표준 형식에 담는다.
    /// 픽스처 `error_not_found`와 일치해야 한다.
    pub fn not_found() -> Self {
        Self::new("NOT_FOUND", "Not Found", 404)
    }

    /// 아직 만들지 않은 기능 (501). mock 구현이 없을 때도 쓴다.
    pub fn not_implemented_yet() -> Self {
        Self::new("NOT_IMPLEMENTED_YET", "아직 준비 중인 기능입니다.", 501)
    }

    /// 아직 실제 연동이 없는 기능 (501). 메시지는 호출하는 쪽에서 정한다.
    /// Python `NotImplementedYetError`와 코드가 같다 (`NOT_IMPLEMENTED`).
    pub fn not_implemented(message: impl Into<String>) -> Self {
        Self::new("NOT_IMPLEMENTED", message, 501)
    }

    /// 끈 기능 (501). Python `FEATURE_DISABLED`와 같다.
    pub fn feature_disabled(message: impl Into<String>) -> Self {
        Self::new("FEATURE_DISABLED", message, 501)
    }

    /// 로그인 실패 (401). 아이디·비밀번호가 틀리거나 계정이 없음.
    pub fn invalid_credentials() -> Self {
        Self::new(
            "INVALID_CREDENTIALS",
            "아이디 또는 비밀번호가 올바르지 않습니다.",
            401,
        )
    }

    /// 토큰이 유효하지 않음 (401). 서명·형식 오류, 사용자 없음.
    pub fn invalid_token() -> Self {
        Self::new("INVALID_TOKEN", "유효하지 않은 토큰입니다.", 401)
    }

    /// 절대 수명 초과 (401). 최초 로그인부터 일정 시간이 지남.
    pub fn session_expired() -> Self {
        Self::new(
            "SESSION_EXPIRED",
            "로그인 유효기간이 지났습니다. 다시 로그인하세요.",
            401,
        )
    }

    /// 로그아웃된 토큰 (401). 폐기된 세션의 토큰.
    pub fn revoked_token() -> Self {
        Self::new(
            "REVOKED_TOKEN",
            "로그아웃된 토큰입니다. 다시 로그인하세요.",
            401,
        )
    }

    /// 없는 자료 (404). 메시지는 호출하는 쪽에서 정한다.
    /// Python `NotFoundError`와 코드가 같다.
    pub fn not_found_msg(message: impl Into<String>) -> Self {
        Self::new("NOT_FOUND", message, 404)
    }

    /// 중복된 아이디 (409). 입력값을 되돌려주지 않는다.
    pub fn duplicate_login_id() -> Self {
        Self::new("DUPLICATE_LOGIN_ID", "이미 사용 중인 아이디입니다.", 409)
    }

    /// 요청은 맞지만 지금은 못 받음 (422). 버전 불일치 등.
    /// Python `INVALID_REQUEST`와 같다.
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new("INVALID_REQUEST", message, 422)
    }

    /// 비밀번호가 72바이트를 넘음 (422). bcrypt 한계.
    pub fn password_too_long() -> Self {
        Self::new(
            "PASSWORD_TOO_LONG",
            "비밀번호는 72바이트 이하로 입력하세요.",
            422,
        )
    }

    /// 너무 자주 요청함 (429).
    pub fn too_many_requests() -> Self {
        Self::new(
            "TOO_MANY_REQUESTS",
            "요청이 너무 많습니다. 잠시 후 다시 시도하세요.",
            429,
        )
    }

    /// 사진 분석이 밀려 지금은 못 받음 (429). Rust 단독 보호 장치(`photo_gate`).
    pub fn photo_busy() -> Self {
        Self::new(
            "PHOTO_BUSY",
            "지금 사진 분석이 몰려 있어요. 잠시 후 다시 시도하세요.",
            429,
        )
    }

    /// 승인 대기 중이라 로그인할 수 없음 (403). 승인제.
    pub fn pending_approval() -> Self {
        Self::new(
            "PENDING_APPROVAL",
            "관리자 승인 대기 중입니다. 승인 후 로그인할 수 있습니다.",
            403,
        )
    }

    /// 가입이 거절된 계정 (403). 사유는 돌려주지 않는다.
    pub fn account_rejected() -> Self {
        Self::new(
            "ACCOUNT_REJECTED",
            "가입이 거절된 계정입니다. 다른 아이디로 다시 신청하세요.",
            403,
        )
    }

    /// 권한 없음 (403). 관리자 전용 경로에서 쓴다.
    pub fn forbidden() -> Self {
        Self::new("FORBIDDEN", "권한이 없습니다.", 403)
    }

    /// 지금 답을 만들고 있어 동시에 물을 수 없음 (429). 사용자당 1건 제한.
    pub fn chat_busy() -> Self {
        Self::new(
            "CHAT_BUSY",
            "지금 답을 만들고 있어요. 끝난 뒤 다시 물어보세요.",
            429,
        )
    }

    /// 예상 못한 실패 (500). DB 오류 등. Python `_unexpected_error`와 같다.
    pub fn internal() -> Self {
        Self::new("INTERNAL_ERROR", "서버 내부 오류가 발생했습니다.", 500)
    }
}

/// 표준 오류 응답 본문. 필드 이름·순서는 Python과 같다.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
    pub status: u16,
    pub request_id: String,
    pub details: Value,
}

impl ErrorBody {
    pub fn from_error(err: &AppError, request_id: &str) -> Self {
        Self {
            code: err.code.to_string(),
            message: err.message.clone(),
            status: err.status,
            request_id: request_id.to_string(),
            details: err.details.clone().unwrap_or(Value::Null),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        // 라우터 밖(미들웨어)에서 직접 만드는 경우 request_id가 없을 수 있다.
        let body = ErrorBody::from_error(&self, "");
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(body)).into_response()
    }
}

/// `request_id`를 채워 오류 응답을 만든다 (미들웨어·핸들러 공용).
pub fn error_response(err: &AppError, request_id: &str) -> Response {
    let body = ErrorBody::from_error(err, request_id);
    let status = StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(body)).into_response()
}

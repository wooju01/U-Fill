//! 요청 본문 검증. Pydantic v2와 같은 `details` 모양을 만든다.
//!
//! axum의 `Json` 추출기는 오류 모양이 다르므로, 본문을 바이트로 받아
//! 여기서 직접 검사한다. 필드 규칙(길이·필수·리터럴)은 각 라우터가,
//! 공통 모양(type·loc·msg·input·ctx)은 여기서 만든다.
//! 픽스처 `error_validation`·`meds_add_422`·`drugs_human_ids_422`와
//! 한 글자까지 같아야 한다.

use serde_json::{Value, json};

use crate::errors::AppError;

/// `details` 항목 위치. 본문 필드는 `["body", 이름]`이다.
pub fn bloc(field: &str) -> Vec<String> {
    vec!["body".to_string(), field.to_string()]
}

/// 비밀 필드 입력값은 가린다. Python `errors._SENSITIVE_FIELDS`와 같은 집합을
/// 대소문자 구분 없이 본다 (`loc`가 `["body", 이름]` 한 단계라 필드명으로 충분하다).
/// Rust에는 예외 객체가 `ctx`에 들어갈 일이 없어 문자열 변환 규칙은 해당 없다.
const SENSITIVE_FIELDS: &[&str] = &[
    "password",
    "password_hash",
    "access_token",
    "token",
    "secret",
    "api_key",
];

pub fn redact_input(field: &str, input: Value) -> Value {
    if SENSITIVE_FIELDS
        .iter()
        .any(|s| s.eq_ignore_ascii_case(field))
    {
        Value::String("[REDACTED]".to_string())
    } else {
        input
    }
}

/// 필수값 없음. `{"type": "missing", "msg": "Field required"}`.
pub fn missing(loc: Vec<String>, input: Value) -> Value {
    json!({"type": "missing", "loc": loc, "msg": "Field required", "input": input})
}

/// 문자열이 짧음. `min`은 `ctx.min_length`에도 들어간다.
/// 1개일 때는 단수다 (Pydantic과 같음).
pub fn string_too_short(loc: Vec<String>, input: Value, min: usize) -> Value {
    let unit = if min == 1 { "character" } else { "characters" };
    json!({
        "type": "string_too_short",
        "loc": loc,
        "msg": format!("String should have at least {min} {unit}"),
        "input": input,
        "ctx": {"min_length": min},
    })
}

/// 문자열이 긺. 1개일 때는 단수다 (Pydantic과 같음).
pub fn string_too_long(loc: Vec<String>, input: Value, max: usize) -> Value {
    let unit = if max == 1 { "character" } else { "characters" };
    json!({
        "type": "string_too_long",
        "loc": loc,
        "msg": format!("String should have at most {max} {unit}"),
        "input": input,
        "ctx": {"max_length": max},
    })
}

/// 목록이 짧음. Pydantic처럼 1개일 때만 `item` 단수다.
pub fn list_too_short(loc: Vec<String>, input: Value, min: usize, actual: usize) -> Value {
    let unit = if min == 1 { "item" } else { "items" };
    json!({
        "type": "too_short",
        "loc": loc,
        "msg": format!("List should have at least {min} {unit} after validation, not {actual}"),
        "input": input,
        "ctx": {"field_type": "List", "min_length": min, "actual_length": actual},
    })
}

/// 리터럴 값 아님. `expected`는 허용값 목록이다.
pub fn literal_error(loc: Vec<String>, input: Value, expected: &[&str]) -> Value {
    let quoted: Vec<String> = expected.iter().map(|e| format!("'{e}'")).collect();
    let expected_msg = match quoted.as_slice() {
        [one] => one.clone(),
        [a, b] => format!("{a} or {b}"),
        _ => {
            let (last, rest) = quoted.split_last().expect("허용값이 있어야 한다");
            format!("{} or {}", rest.join(", "), last)
        }
    };
    json!({
        "type": "literal_error",
        "loc": loc,
        "msg": format!("Input should be {expected_msg}"),
        "input": input,
        "ctx": {"expected": expected_msg},
    })
}

/// 정수로 안 바뀜 (경로 숫자 자리).
pub fn int_parsing(field: &str, input: &str) -> Value {
    json!({
        "type": "int_parsing",
        "loc": ["path", field],
        "msg": "Input should be a valid integer, unable to parse string as an integer",
        "input": input,
    })
}

/// 본문이 JSON이 아님.
pub fn json_invalid() -> Value {
    json!({
        "type": "json_invalid",
        "loc": ["body"],
        "msg": "JSON decode error",
        "input": "",
    })
}

/// 모은 `details`로 422 오류를 만든다. 비었으면 `None`이다.
pub fn invalid_if_any(details: Vec<Value>) -> Option<AppError> {
    if details.is_empty() {
        None
    } else {
        Some(AppError::validation(Value::Array(details)))
    }
}

/// 본문에서 문자열 필드를 꺼낸다. 없거나 문자열이 아니면 `None`이다.
pub fn get_str<'a>(body: &'a Value, field: &str) -> Option<&'a str> {
    body.get(field)?.as_str()
}

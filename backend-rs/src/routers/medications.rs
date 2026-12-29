//! F01 개인 복약 정보 등록·조회. Python `routers/medications.py`의 대응이다.
//!
//! 전부 로그인 필수라 보호 라우터에 둔다 (`Extension<AuthContext>`로 받는다).
//! 본문은 `Json<Value>`로 받아 여기서 직접 검사한다 (Pydantic v2와 같은 `details` 모양).
//!
//! 본문이 JSON이 아니면 axum이 422를 먼저 낸다. 그 오류 모양은 Pydantic과
//! 다를 수 있는데, 픽스처에 없는 알려진 한계로 둔다.

use std::collections::HashMap;

use axum::{
    Extension,
    extract::{Path, Query, State},
    http::StatusCode,
    response::Json,
    routing::{delete, get, post, put},
};
use serde_json::{Value, json};
use utoipa_axum::router::OpenApiRouter;

use crate::{
    auth::AuthContext,
    errors::AppError,
    schemas::{
        care_visits::{CareVisitCreate, CareVisitImportRow},
        common::normalize_nfkc_basic,
        date_memos::DateMemoUpsertRequest,
        medications::{
            MedicationCreate, MedicationImportPdfRequest, MedicationImportPdfResponse,
            MedicationImportPdfRow, MedicationImportResponse, MedicationImportRow, TIME_SLOTS,
        },
    },
    services::{
        self,
        mock_clients::{DrugCatalog, MockDrugCatalog},
        repos::{CareVisits, ConsentForms, Consents, DateMemos, Medications},
    },
    state::AppState,
    validate as v,
};

/// 값 오류 한 건. Pydantic `ValueError`와 같은 모양이다.
fn value_error(loc: Value, input: Value, message: &str) -> Value {
    json!({
        "type": "value_error",
        "loc": loc,
        "msg": format!("Value error, {message}"),
        "input": input,
        "ctx": {"error": message},
    })
}

/// 본문 숫자 필드 오류. Pydantic `int_parsing`과 같은 모양이다.
fn int_body_error(field: &str, input: &Value) -> Value {
    json!({
        "type": "int_parsing",
        "loc": ["body", field],
        "msg": "Input should be a valid integer, unable to parse string as an integer",
        "input": input,
    })
}

/// 목록이 김. Pydantic `too_long`과 같은 모양이다.
fn list_too_long(loc: Vec<Value>, input: Value, max: usize, actual: usize) -> Value {
    json!({
        "type": "too_long",
        "loc": loc,
        "msg": format!("List should have at most {max} items after validation, not {actual}"),
        "input": input,
        "ctx": {"field_type": "List", "max_length": max, "actual_length": actual},
    })
}

/// 문자열 필드 한 개. 없음·형식·길이 순서로 본다 (Pydantic과 동일).
/// 기본값이 있으면(`default`) 없는 필드는 기본값으로 둔다.
fn check_text(
    body: &Value,
    field: &str,
    default: Option<&str>,
    max: usize,
    details: &mut Vec<Value>,
) -> String {
    match body.get(field) {
        None => {
            if let Some(fallback) = default {
                fallback.to_string()
            } else {
                details.push(v::missing(v::bloc(field), body.clone()));
                String::new()
            }
        }
        Some(Value::Null) => {
            if let Some(fallback) = default {
                fallback.to_string()
            } else {
                details.push(json!({
                    "type": "string_type",
                    "loc": ["body", field],
                    "msg": "Input should be a valid string",
                    "input": Value::Null,
                }));
                String::new()
            }
        }
        Some(Value::String(raw)) => {
            if raw.chars().count() > max {
                details.push(v::string_too_long(
                    v::bloc(field),
                    Value::String(raw.clone()),
                    max,
                ));
            }
            raw.clone()
        }
        Some(other) => {
            details.push(json!({
                "type": "string_type",
                "loc": ["body", field],
                "msg": "Input should be a valid string",
                "input": other.clone(),
            }));
            String::new()
        }
    }
}

/// NFKC 정리·실제 날짜 검사를 거치는 날짜 글자. 빈값은 그대로 둔다.
fn check_day_text(raw: &str, field: &str, input: Value, details: &mut Vec<Value>) -> String {
    match crate::schemas::common::clean_dispense_date(raw) {
        Ok(day) => day,
        Err(message) => {
            details.push(value_error(json!(["body", field]), input, &message));
            String::new()
        }
    }
}

/// 총 투약일수 글자. 빈값은 그대로 둔다.
fn check_days_text(raw: &str, field: &str, input: Value, details: &mut Vec<Value>) -> String {
    match crate::schemas::common::clean_days_total(raw) {
        Ok(days) => days,
        Err(message) => {
            details.push(value_error(json!(["body", field]), input, &message));
            String::new()
        }
    }
}

/// 약 지정(번호 또는 이름) 검사. 번호는 정수만 받는다.
fn check_drug_id(body: &Value, details: &mut Vec<Value>) -> Option<i64> {
    match body.get("drug_id") {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if n.as_f64().is_some_and(|f| f.fract() == 0.0) {
                Some(n.as_f64().expect("검사 통과") as i64)
            } else {
                details.push(json!({
                    "type": "int_from_float",
                    "loc": ["body", "drug_id"],
                    "msg": "Input should be a valid integer, got a number with a fractional part",
                    "input": Value::Number(n.clone()),
                }));
                None
            }
        }
        Some(Value::String(raw)) => match raw.trim().parse::<i64>() {
            Ok(i) => Some(i),
            Err(_) => {
                details.push(int_body_error("drug_id", &Value::String(raw.clone())));
                None
            }
        },
        Some(other) => {
            details.push(int_body_error("drug_id", other));
            None
        }
    }
}

/// 복용 시간대 목록 검사. 비울 수 없고, 4가지 중 하나여야 한다.
fn check_time_slots(body: &Value, details: &mut Vec<Value>) -> Vec<String> {
    match body.get("time_slots") {
        None => {
            details.push(v::missing(v::bloc("time_slots"), body.clone()));
            Vec::new()
        }
        Some(Value::Array(slots)) => {
            if slots.is_empty() {
                details.push(v::list_too_short(
                    v::bloc("time_slots"),
                    Value::Array(vec![]),
                    1,
                    0,
                ));
                return Vec::new();
            }
            let mut out = Vec::new();
            for (i, slot) in slots.iter().enumerate() {
                match slot.as_str() {
                    Some(text) if TIME_SLOTS.contains(&text) => out.push(text.to_string()),
                    _ => details.push(v::literal_error(
                        vec!["body".to_string(), "time_slots".to_string(), i.to_string()],
                        slot.clone(),
                        &TIME_SLOTS,
                    )),
                }
            }
            out
        }
        Some(other) => {
            details.push(json!({
                "type": "list_type",
                "loc": ["body", "time_slots"],
                "msg": "Input should be a valid list",
                "input": other.clone(),
            }));
            Vec::new()
        }
    }
}

/// 복약 1건 등록·수정 본문 검사. 필드 순서대로 오류를 모은다 (Pydantic과 동일).
fn parse_medication_create(body: &Value) -> Result<MedicationCreate, AppError> {
    let mut details = Vec::new();
    let drug_id = check_drug_id(body, &mut details);
    let product_name = check_text(body, "product_name", Some(""), 300, &mut details);
    let time_slots = check_time_slots(body, &mut details);
    let memo = match body.get("memo") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            if raw.chars().count() > 200 {
                details.push(v::string_too_long(
                    v::bloc("memo"),
                    Value::String(raw.clone()),
                    200,
                ));
            }
            Some(raw.clone())
        }
        Some(other) => {
            details.push(json!({
                "type": "string_type",
                "loc": ["body", "memo"],
                "msg": "Input should be a valid string",
                "input": other.clone(),
            }));
            None
        }
    };
    let dispense_raw = check_text(body, "dispense_date", Some(""), 20, &mut details);
    let dispense_date = check_day_text(
        &dispense_raw,
        "dispense_date",
        Value::String(dispense_raw.clone()),
        &mut details,
    );
    let days_raw = check_text(body, "days_total", Some(""), 20, &mut details);
    let days_total = check_days_text(
        &days_raw,
        "days_total",
        Value::String(days_raw.clone()),
        &mut details,
    );
    if details.is_empty() && drug_id.is_none() && normalize_nfkc_basic(&product_name).is_empty() {
        details.push(value_error(
            json!(["body"]),
            body.clone(),
            "약을 고르거나 이름을 직접 입력하세요.",
        ));
    }
    if let Some(err) = v::invalid_if_any(details) {
        return Err(err);
    }
    Ok(MedicationCreate {
        drug_id,
        product_name: normalize_nfkc_basic(&product_name),
        time_slots,
        memo,
        dispense_date,
        days_total,
    })
}

/// 진찰 1건 등록·수정 본문 검사.
fn parse_care_visit_create(body: &Value) -> Result<CareVisitCreate, AppError> {
    let mut details = Vec::new();
    let visit_date = match body.get("visit_date") {
        None => String::new(),
        Some(Value::String(raw)) => {
            if raw.chars().count() > 20 {
                details.push(v::string_too_long(
                    v::bloc("visit_date"),
                    Value::String(raw.clone()),
                    20,
                ));
                String::new()
            } else {
                let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
                if digits.is_empty() {
                    details.push(value_error(
                        json!(["body", "visit_date"]),
                        Value::String(raw.clone()),
                        "진찰일자를 입력하세요.",
                    ));
                    String::new()
                } else {
                    check_day_text(
                        &digits,
                        "visit_date",
                        Value::String(raw.clone()),
                        &mut details,
                    )
                }
            }
        }
        Some(other) => {
            details.push(json!({
                "type": "string_type",
                "loc": ["body", "visit_date"],
                "msg": "Input should be a valid string",
                "input": other.clone(),
            }));
            String::new()
        }
    };
    let institution = check_text(body, "institution", Some(""), 200, &mut details);
    let department = check_text(body, "department", Some(""), 100, &mut details);
    let visit_type = check_text(body, "visit_type", Some(""), 20, &mut details);
    let disease_code = check_text(body, "disease_code", Some(""), 50, &mut details);
    let disease_name = check_text(body, "disease_name", Some(""), 300, &mut details);
    let visit_days = check_text(body, "visit_days", Some(""), 20, &mut details);
    if let Some(err) = v::invalid_if_any(details) {
        return Err(err);
    }
    Ok(CareVisitCreate {
        visit_date,
        institution,
        department,
        visit_type,
        disease_code,
        disease_name,
        visit_days,
    })
}

/// 진료 가져오기 1행 검사 (`loc` 앞에 붙일 위치를 받는다).
fn parse_visit_import_row(body: &Value, loc: &[String]) -> Result<CareVisitImportRow, Vec<Value>> {
    let mut details = Vec::new();
    let at = |field: &str| {
        let mut full = loc.to_vec();
        full.push(field.to_string());
        full
    };
    let at_value = |field: &str| Value::Array(at(field).into_iter().map(Value::String).collect());
    let visit_date = match body.get("visit_date") {
        None => String::new(),
        Some(Value::String(raw)) => {
            if raw.chars().count() > 20 {
                details.push(v::string_too_long(
                    at("visit_date"),
                    Value::String(raw.clone()),
                    20,
                ));
                String::new()
            } else {
                let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
                match crate::schemas::common::clean_dispense_date(&digits) {
                    Ok(day) => day,
                    Err(message) => {
                        details.push(value_error(
                            at_value("visit_date"),
                            Value::String(raw.clone()),
                            &message,
                        ));
                        String::new()
                    }
                }
            }
        }
        Some(other) => {
            details.push(json!({
                "type": "string_type",
                "loc": at("visit_date"),
                "msg": "Input should be a valid string",
                "input": other.clone(),
            }));
            String::new()
        }
    };
    let mut text = |field: &str, max: usize| match body.get(field) {
        None => String::new(),
        Some(Value::String(raw)) => {
            if raw.chars().count() > max {
                details.push(v::string_too_long(
                    at(field),
                    Value::String(raw.clone()),
                    max,
                ));
            }
            raw.clone()
        }
        Some(other) => {
            details.push(json!({
                "type": "string_type",
                "loc": at(field),
                "msg": "Input should be a valid string",
                "input": other.clone(),
            }));
            String::new()
        }
    };
    let row = CareVisitImportRow {
        visit_date,
        institution: text("institution", 200),
        department: text("department", 100),
        visit_type: text("visit_type", 20),
        disease_code: text("disease_code", 50),
        disease_name: text("disease_name", 300),
        visit_days: text("visit_days", 20),
        total_cost: text("total_cost", 50),
        benefit_amount: text("benefit_amount", 50),
        self_cost: text("self_cost", 50),
    };
    if details.is_empty() {
        Ok(row)
    } else {
        Err(details)
    }
}

/// 엑셀 가져오기 1행 검사. 제품명만 필수, 나머지는 빈 문자열 허용.
fn parse_medication_import_row(
    body: &Value,
    loc: &[String],
) -> Result<MedicationImportRow, Vec<Value>> {
    let mut details = Vec::new();
    let at = |field: &str| {
        let mut full = loc.to_vec();
        full.push(field.to_string());
        full
    };
    let at_value = |field: &str| Value::Array(at(field).into_iter().map(Value::String).collect());
    let text = |field: &str, max: usize, details: &mut Vec<Value>| match body.get(field) {
        None => String::new(),
        Some(Value::String(raw)) => {
            if raw.chars().count() > max {
                details.push(v::string_too_long(
                    at(field),
                    Value::String(raw.clone()),
                    max,
                ));
            }
            raw.clone()
        }
        Some(other) => {
            details.push(json!({
                "type": "string_type",
                "loc": at(field),
                "msg": "Input should be a valid string",
                "input": other.clone(),
            }));
            String::new()
        }
    };
    let days_raw = text("days_total", 20, &mut details);
    let days_total = match crate::schemas::common::clean_days_total(&days_raw) {
        Ok(days) => days,
        Err(message) => {
            details.push(value_error(
                at_value("days_total"),
                Value::String(days_raw.clone()),
                &message,
            ));
            String::new()
        }
    };
    let row = MedicationImportRow {
        dispense_date: text("dispense_date", 20, &mut details),
        prescriber: text("prescriber", 200, &mut details),
        dispenser: text("dispenser", 200, &mut details),
        product_name: text("product_name", 300, &mut details),
        efficacy_class: text("efficacy_class", 200, &mut details),
        ingredient_text: text("ingredient_text", 500, &mut details),
        item_code: text("item_code", 50, &mut details),
        unit: text("unit", 20, &mut details),
        dose_once: text("dose_once", 50, &mut details),
        doses_daily: text("doses_daily", 20, &mut details),
        days_total,
    };
    if details.is_empty() {
        Ok(row)
    } else {
        Err(details)
    }
}

/// PDF 가져오기 투약 1행 검사. 날짜는 숫자만 남기고 기존 검사를 탄다.
fn parse_medication_import_pdf_row(
    body: &Value,
    loc: &[String],
) -> Result<MedicationImportPdfRow, Vec<Value>> {
    let mut details = Vec::new();
    let at = |field: &str| {
        let mut full = loc.to_vec();
        full.push(field.to_string());
        full
    };
    let at_value = |field: &str| Value::Array(at(field).into_iter().map(Value::String).collect());
    let text = |field: &str, max: usize, details: &mut Vec<Value>| match body.get(field) {
        None => String::new(),
        Some(Value::String(raw)) => {
            if raw.chars().count() > max {
                details.push(v::string_too_long(
                    at(field),
                    Value::String(raw.clone()),
                    max,
                ));
            }
            raw.clone()
        }
        Some(other) => {
            details.push(json!({
                "type": "string_type",
                "loc": at(field),
                "msg": "Input should be a valid string",
                "input": other.clone(),
            }));
            String::new()
        }
    };
    let date_raw = text("dispense_date", 20, &mut details);
    let digits: String = date_raw.chars().filter(|c| c.is_ascii_digit()).collect();
    let dispense_date = match crate::schemas::common::clean_dispense_date(&digits) {
        Ok(day) => day,
        Err(message) => {
            details.push(value_error(
                at_value("dispense_date"),
                Value::String(date_raw.clone()),
                &message,
            ));
            String::new()
        }
    };
    let days_raw = text("days_total", 20, &mut details);
    let days_total = match crate::schemas::common::clean_days_total(&days_raw) {
        Ok(days) => days,
        Err(message) => {
            details.push(value_error(
                at_value("days_total"),
                Value::String(days_raw.clone()),
                &message,
            ));
            String::new()
        }
    };
    let row = MedicationImportPdfRow {
        dispense_date,
        institution: text("institution", 200, &mut details),
        origin: text("origin", 20, &mut details),
        product_name: text("product_name", 300, &mut details),
        ingredient_text: text("ingredient_text", 500, &mut details),
        dose_once: text("dose_once", 50, &mut details),
        doses_daily: text("doses_daily", 20, &mut details),
        days_total,
    };
    if details.is_empty() {
        Ok(row)
    } else {
        Err(details)
    }
}

/// 엑셀 가져오기 요청 검사. 행 1–500개와 각 행을 함께 본다.
fn parse_medication_import(body: &Value) -> Result<Vec<MedicationImportRow>, AppError> {
    let mut details = Vec::new();
    let mut rows = Vec::new();
    match body.get("rows") {
        None => details.push(v::missing(v::bloc("rows"), body.clone())),
        Some(Value::Array(items)) => {
            if items.is_empty() {
                details.push(v::list_too_short(
                    v::bloc("rows"),
                    body["rows"].clone(),
                    1,
                    0,
                ));
            } else if items.len() > 500 {
                details.push(list_too_long(
                    vec![json!("body"), json!("rows")],
                    body["rows"].clone(),
                    500,
                    items.len(),
                ));
            } else {
                for (i, item) in items.iter().enumerate() {
                    let loc = vec!["body".to_string(), "rows".to_string(), i.to_string()];
                    match parse_medication_import_row(item, &loc) {
                        Ok(row) => rows.push(row),
                        Err(mut row_errors) => details.append(&mut row_errors),
                    }
                }
            }
        }
        Some(other) => details.push(json!({
            "type": "list_type",
            "loc": ["body", "rows"],
            "msg": "Input should be a valid list",
            "input": other.clone(),
        })),
    }
    if let Some(err) = v::invalid_if_any(details) {
        return Err(err);
    }
    Ok(rows)
}

/// 목록 필드 꺼내기. 없으면 빈 목록, 목록이 아니면 오류로 둔다.
fn take_list<'a>(body: &'a Value, field: &str, details: &mut Vec<Value>) -> Vec<&'a Value> {
    match body.get(field) {
        None => Vec::new(),
        Some(Value::Array(items)) => items.iter().collect(),
        Some(other) => {
            details.push(json!({
                "type": "list_type",
                "loc": ["body", field],
                "msg": "Input should be a valid list",
                "input": other.clone(),
            }));
            Vec::new()
        }
    }
}

/// PDF 가져오기 요청 검사. 각 목록 500개 이하·둘 중 하나는 있어야 함·동의 버전을 본다.
fn parse_medication_import_pdf(body: &Value) -> Result<MedicationImportPdfRequest, AppError> {
    let mut details = Vec::new();
    let dose_items = take_list(body, "doses", &mut details);
    let visit_items = take_list(body, "visits", &mut details);
    if dose_items.len() > 500 {
        details.push(list_too_long(
            vec![json!("body"), json!("doses")],
            body["doses"].clone(),
            500,
            dose_items.len(),
        ));
    }
    if visit_items.len() > 500 {
        details.push(list_too_long(
            vec![json!("body"), json!("visits")],
            body["visits"].clone(),
            500,
            visit_items.len(),
        ));
    }
    let mut doses = Vec::new();
    let mut visits = Vec::new();
    if details.is_empty() {
        for (i, item) in dose_items.iter().enumerate() {
            let loc = vec!["body".to_string(), "doses".to_string(), i.to_string()];
            match parse_medication_import_pdf_row(item, &loc) {
                Ok(row) => doses.push(row),
                Err(mut row_errors) => details.append(&mut row_errors),
            }
        }
        for (i, item) in visit_items.iter().enumerate() {
            let loc = vec!["body".to_string(), "visits".to_string(), i.to_string()];
            match parse_visit_import_row(item, &loc) {
                Ok(row) => visits.push(row),
                Err(mut row_errors) => details.append(&mut row_errors),
            }
        }
    }
    // 동의서 버전 (frontend 동의 체크박스). `services.consents`와 같은 값이어야 한다.
    let consent_version = match body.get("consent_version") {
        None => String::new(),
        Some(Value::String(raw)) => {
            if raw.chars().count() > 20 {
                details.push(v::string_too_long(
                    v::bloc("consent_version"),
                    Value::String(raw.clone()),
                    20,
                ));
            }
            raw.clone()
        }
        Some(other) => {
            details.push(json!({
                "type": "string_type",
                "loc": ["body", "consent_version"],
                "msg": "Input should be a valid string",
                "input": other.clone(),
            }));
            String::new()
        }
    };
    if details.is_empty() {
        if doses.is_empty() && visits.is_empty() {
            details.push(value_error(
                json!(["body"]),
                body.clone(),
                "저장할 행이 없습니다.",
            ));
        } else if consent_version.trim().is_empty() {
            details.push(value_error(
                json!(["body"]),
                body.clone(),
                "민감정보 수집·이용에 동의해야 저장할 수 있습니다.",
            ));
        }
    }
    if let Some(err) = v::invalid_if_any(details) {
        return Err(err);
    }
    Ok(MedicationImportPdfRequest {
        doses,
        visits,
        consent_version,
    })
}

/// 일자별 메모 올리기·고치기 본문 검사.
fn parse_memo_upsert(body: &Value) -> Result<DateMemoUpsertRequest, AppError> {
    let mut details = Vec::new();
    let text = check_text(body, "text", Some(""), 500, &mut details);
    if let Some(err) = v::invalid_if_any(details) {
        return Err(err);
    }
    Ok(DateMemoUpsertRequest { text })
}

/// 경로 약 번호를 정수로 바꾼다.
fn parse_path_id(raw: &str, field: &str) -> Result<i64, AppError> {
    raw.parse::<i64>()
        .map_err(|_| AppError::validation(json!([v::int_parsing(field, raw)])))
}

/// 저장소를 꺼낸다. mock 설정이면 메모리, 아니면 SQL이다 (DB 분기는 여기서만).
fn repos(
    state: &AppState,
) -> (
    Medications,
    CareVisits,
    DateMemos,
    Consents,
    ConsentForms,
    DrugCatalog,
) {
    if state.use_mock_db() {
        (
            Medications::Mock(state.mem.medications.clone()),
            CareVisits::Mock(state.mem.care_visits.clone()),
            DateMemos::Mock(state.mem.date_memos.clone()),
            Consents::Mock(state.mem.consents.clone()),
            ConsentForms::Mock(state.mem.consent_forms.clone()),
            DrugCatalog::Mock(MockDrugCatalog::new()),
        )
    } else {
        let pool = state.pool.clone().expect("SQL 풀이 있어야 한다");
        (
            Medications::Sql(
                crate::repositories::medications::SqlMedicationsRepository::new(pool.clone()),
            ),
            CareVisits::Sql(
                crate::repositories::care_visits::SqlCareVisitsRepository::new(pool.clone()),
            ),
            DateMemos::Sql(
                crate::repositories::date_memos::SqlDateMemosRepository::new(pool.clone()),
            ),
            Consents::Sql(crate::repositories::consents::SqlConsentsRepository::new(
                pool.clone(),
            )),
            ConsentForms::Sql(
                crate::repositories::consents::SqlConsentFormsRepository::new(pool.clone()),
            ),
            DrugCatalog::Sql(crate::repositories::drugs::SqlDrugsRepository::new(pool)),
        )
    }
}

/// 등록·수정 직후 복용 주의를 미리 계산·저장한다 (Python `caution_service.prefetch`와 같다).
/// mock이면 예시 자료라 미리 받을 게 없고, 실DB면 저장된 자료를 뒤에서 받게 한다.
/// 실패해도 등록은 그대로 둔다.
async fn prefetch_cautions(
    state: &AppState,
    meds: &Medications,
    catalog: &DrugCatalog,
    user_id: &str,
) {
    if state.use_mock_db() {
        return;
    }
    let Ok(provider) = crate::providers::drug_safety::make_drug_safety(&state.settings) else {
        return;
    };
    let crate::providers::drug_safety::DrugSafetyProvider::Live(inner) = provider else {
        return;
    };
    let Some(pool) = state.pool.clone() else {
        return;
    };
    let lookups = crate::repositories::drug_safety::SqlDrugSafetyLookups::new(pool);
    let stored = std::sync::Arc::new(services::drug_safety_store::StoredDrugSafety::new(
        inner, lookups,
    ));
    services::medication_cautions::prefetch_with(
        meds,
        catalog,
        &services::medication_cautions::Safety::Stored(&stored),
        user_id,
    )
    .await;
}

/// 저장된 복약을 그대로 돌려준다.
async fn list_medications(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
) -> Result<Json<crate::schemas::medications::MedicationListResponse>, AppError> {
    let (meds, _, _, _, _, _) = repos(&state);
    Ok(Json(
        services::medications::list_medications(&meds, &ctx.user.id.to_string()).await?,
    ))
}

/// 오늘 먹는 약만 (약 검색 화면의 조합확인 목록, 복용 요약과 같은 기준).
async fn list_current_medications(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
) -> Result<Json<crate::schemas::medications::MedicationListResponse>, AppError> {
    let (meds, _, _, _, _, _) = repos(&state);
    Ok(Json(
        services::medications::list_current_medications(&meds, &ctx.user.id.to_string()).await?,
    ))
}

/// 최근 한 달 동안 먹은 약의 복용 주의: 하루 용량·복용 기간·마약류·같은 성분.
/// 아직 받는 중인 약은 pending. retry는 전에 실패한 조회를 다시 시도한다
/// (mock 자료는 바로 답하므로 아무 일도 하지 않는다).
async fn medication_cautions(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<crate::schemas::medication_cautions::MedicationCautionsResponse>, AppError> {
    let _retry = query
        .get("retry")
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on"));
    let (meds, _, _, _, _, catalog) = repos(&state);
    // mock이면 예시 자료, 실DB면 저장된 식약처 자료 (Python `drug_safety_dep`와 같다).
    let stored;
    let safety = if state.use_mock_db() {
        services::medication_cautions::Safety::Mock
    } else {
        let provider = crate::providers::drug_safety::make_drug_safety(&state.settings)?;
        let crate::providers::drug_safety::DrugSafetyProvider::Live(inner) = provider else {
            return Err(AppError::internal());
        };
        let pool = state.pool.clone().expect("SQL 풀이 있어야 한다");
        let lookups = crate::repositories::drug_safety::SqlDrugSafetyLookups::new(pool);
        stored = std::sync::Arc::new(
            services::drug_safety_store::StoredDrugSafety::new(inner, lookups),
        );
        services::medication_cautions::Safety::Stored(&stored)
    };
    Ok(Json(
        services::medication_cautions::check_medications_with(
            &meds,
            &catalog,
            &safety,
            &ctx.user.id.to_string(),
        )
        .await?,
    ))
}

/// 최근 한 달 동안 같은 날 먹은 약끼리의 병용금기·효능군 중복. 아직 받는 중인 약은 pending.
async fn medication_caution_combinations(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
) -> Result<Json<crate::schemas::medication_cautions::MedicationCautionsResponse>, AppError> {
    let (meds, _, _, _, _, catalog) = repos(&state);
    let stored;
    let safety = if state.use_mock_db() {
        services::medication_cautions::Safety::Mock
    } else {
        let provider = crate::providers::drug_safety::make_drug_safety(&state.settings)?;
        let crate::providers::drug_safety::DrugSafetyProvider::Live(inner) = provider else {
            return Err(AppError::internal());
        };
        let pool = state.pool.clone().expect("SQL 풀이 있어야 한다");
        let lookups = crate::repositories::drug_safety::SqlDrugSafetyLookups::new(pool);
        stored = std::sync::Arc::new(
            services::drug_safety_store::StoredDrugSafety::new(inner, lookups),
        );
        services::medication_cautions::Safety::Stored(&stored)
    };
    Ok(Json(
        services::medication_cautions::check_combinations_with(
            &meds,
            &catalog,
            &safety,
            &ctx.user.id.to_string(),
        )
        .await?,
    ))
}

/// 약 한 건을 고친다. 남의 약은 404.
async fn update_medication(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(raw): Path<String>,
    body: Json<Value>,
) -> Result<Json<crate::schemas::medications::MedicationResponse>, AppError> {
    let med_id = parse_path_id(&raw, "med_id")?;
    let value: &Value = &body;
    let data = parse_medication_create(value)?;
    let (meds, _, _, _, _, catalog) = repos(&state);
    let user_id = ctx.user.id.to_string();
    let result =
        services::medications::update_medication(&meds, &catalog, &user_id, med_id, &data).await?;
    prefetch_cautions(&state, &meds, &catalog, &user_id).await;
    Ok(Json(result))
}

/// 그날 약·진찰·메모를 지운다. 사용자별로만 지운다.
async fn delete_by_date(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(day): Path<String>,
) -> Result<Json<crate::schemas::medications::MedicationDateDeleteResponse>, AppError> {
    let (meds, visits, memos, _, _, _) = repos(&state);
    Ok(Json(
        services::medications::delete_by_date(
            &meds,
            &visits,
            &memos,
            &ctx.user.id.to_string(),
            &day,
        )
        .await?,
    ))
}

/// 약 한 건을 지운다. 남의 약은 404.
async fn delete_medication(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(raw): Path<String>,
) -> Result<Json<crate::schemas::medications::MedicationDeleteResponse>, AppError> {
    let med_id = parse_path_id(&raw, "med_id")?;
    let (meds, _, _, _, _, _) = repos(&state);
    Ok(Json(
        services::medications::delete_medication(&meds, &ctx.user.id.to_string(), med_id).await?,
    ))
}

/// 일자별 메모 목록. 사용자별로 분리된다.
async fn list_date_memos(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
) -> Result<Json<crate::schemas::date_memos::DateMemoListResponse>, AppError> {
    let (_, _, memos, _, _, _) = repos(&state);
    Ok(Json(
        services::date_memos::list_date_memos(&memos, &ctx.user.id.to_string()).await?,
    ))
}

/// 일자별 메모를 쓴다. 빈 글이면 지운다.
async fn upsert_date_memo(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(memo_date): Path<String>,
    body: Json<Value>,
) -> Result<Json<crate::schemas::date_memos::DateMemoResponse>, AppError> {
    let value: &Value = &body;
    let data = parse_memo_upsert(value)?;
    let (_, _, memos, _, _, _) = repos(&state);
    Ok(Json(
        services::date_memos::upsert_date_memo(
            &memos,
            &ctx.user.id.to_string(),
            &memo_date,
            &data.text,
        )
        .await?,
    ))
}

/// 저장된 진찰 기록 목록. 사용자별로 분리된다.
async fn list_care_visits(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
) -> Result<Json<crate::schemas::care_visits::CareVisitListResponse>, AppError> {
    let (_, visits, _, _, _, _) = repos(&state);
    Ok(Json(
        services::care_visits::list_visits(&visits, &ctx.user.id.to_string()).await?,
    ))
}

/// 진찰 기록 1건을 직접 등록한다. 사용자별로 저장된다.
async fn add_care_visit(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    body: Json<Value>,
) -> Result<
    (
        StatusCode,
        Json<crate::schemas::care_visits::CareVisitResponse>,
    ),
    AppError,
> {
    let value: &Value = &body;
    let data = parse_care_visit_create(value)?;
    let (_, visits, _, _, _, _) = repos(&state);
    Ok((
        StatusCode::CREATED,
        Json(services::care_visits::add_visit(&visits, &ctx.user.id.to_string(), &data).await?),
    ))
}

/// 진찰 기록 1건을 고친다. 남의 기록은 404.
async fn update_care_visit(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(raw): Path<String>,
    body: Json<Value>,
) -> Result<Json<crate::schemas::care_visits::CareVisitResponse>, AppError> {
    let visit_id = parse_path_id(&raw, "visit_id")?;
    let value: &Value = &body;
    let data = parse_care_visit_create(value)?;
    let (_, visits, _, _, _, _) = repos(&state);
    Ok(Json(
        services::care_visits::update_visit(&visits, &ctx.user.id.to_string(), visit_id, &data)
            .await?,
    ))
}

/// 진찰 기록 1건을 지운다. 남의 기록은 404.
async fn delete_care_visit(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    Path(raw): Path<String>,
) -> Result<Json<crate::schemas::care_visits::CareVisitDeleteResponse>, AppError> {
    let visit_id = parse_path_id(&raw, "visit_id")?;
    let (_, visits, _, _, _, _) = repos(&state);
    Ok(Json(
        services::care_visits::delete_visit(&visits, &ctx.user.id.to_string(), visit_id).await?,
    ))
}

/// 약 한 건을 직접 등록한다.
async fn add_medication(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    body: Json<Value>,
) -> Result<
    (
        StatusCode,
        Json<crate::schemas::medications::MedicationResponse>,
    ),
    AppError,
> {
    let value: &Value = &body;
    let data = parse_medication_create(value)?;
    let (meds, _, _, _, _, catalog) = repos(&state);
    let user_id = ctx.user.id.to_string();
    let result = services::medications::add_medication(&meds, &catalog, &user_id, &data).await?;
    prefetch_cautions(&state, &meds, &catalog, &user_id).await;
    Ok((StatusCode::CREATED, Json(result)))
}

/// 편집된 행을 저장한다. 11컬럼 해시로 사용자별 중복을 막는다.
async fn import_medications(
    State(state): State<AppState>,
    crate::rate_limit::Ip(ip): crate::rate_limit::Ip,
    Extension(ctx): Extension<AuthContext>,
    body: Json<Value>,
) -> Result<(StatusCode, Json<MedicationImportResponse>), AppError> {
    state.rate_limiter.check("import", &ip)?;
    let value: &Value = &body;
    let rows = parse_medication_import(value)?;
    let (meds, _, _, _, _, catalog) = repos(&state);
    let user_id = ctx.user.id.to_string();
    let result =
        services::medications::import_medications(&meds, &catalog, &user_id, &rows).await?;
    prefetch_cautions(&state, &meds, &catalog, &user_id).await;
    Ok((StatusCode::CREATED, Json(result)))
}

/// 내 진료정보 열람 PDF에서 뽑은 투약·진료 행을 따로 저장한다.
/// 투약은 11컬럼 해시, 진료는 5컬럼 해시로 중복을 막는다.
async fn import_medications_pdf(
    State(state): State<AppState>,
    crate::rate_limit::Ip(ip): crate::rate_limit::Ip,
    Extension(ctx): Extension<AuthContext>,
    body: Json<Value>,
) -> Result<(StatusCode, Json<MedicationImportPdfResponse>), AppError> {
    state.rate_limiter.check("import", &ip)?;
    let value: &Value = &body;
    let data = parse_medication_import_pdf(value)?;
    // 동의 버전이 다르면 여기서 422로 막고 행은 하나도 저장하지 않는다
    let user_id = ctx.user.id.to_string();
    let (meds, visits_repo, _, consents_repo, forms_repo, catalog) = repos(&state);
    services::consents::require_consent(
        &forms_repo,
        &consents_repo,
        &user_id,
        services::consents::HEALTH_INFO_KEY,
        data.consent_version.trim(),
    )
    .await?;
    let (dose_items, dose_skipped, dose_duplicates) = if data.doses.is_empty() {
        (Vec::new(), Vec::new(), Vec::new())
    } else {
        let out =
            services::medications::import_pdf_doses(&meds, &catalog, &user_id, &data.doses).await?;
        prefetch_cautions(&state, &meds, &catalog, &user_id).await;
        out
    };
    let (visit_items, visit_skipped, visit_duplicates) = if data.visits.is_empty() {
        (Vec::new(), Vec::new(), Vec::new())
    } else {
        let result =
            services::care_visits::import_visits(&visits_repo, &user_id, &data.visits).await?;
        (result.items, result.skipped, result.duplicates)
    };
    Ok((
        StatusCode::CREATED,
        Json(MedicationImportPdfResponse {
            disclaimer: crate::schemas::common::default_disclaimer(),
            dose_items,
            dose_skipped,
            dose_duplicates,
            visit_items,
            visit_skipped,
            visit_duplicates,
        }),
    ))
}

pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route(
            "/api/v1/medications",
            get(list_medications).post(add_medication),
        )
        .route("/api/v1/medications/current", get(list_current_medications))
        .route("/api/v1/medications/cautions", get(medication_cautions))
        .route(
            "/api/v1/medications/cautions/combinations",
            get(medication_caution_combinations),
        )
        .route("/api/v1/medications/import", post(import_medications))
        .route(
            "/api/v1/medications/import-pdf",
            post(import_medications_pdf),
        )
        .route("/api/v1/medications/by-date/{day}", delete(delete_by_date))
        .route(
            "/api/v1/medications/{med_id}",
            put(update_medication).delete(delete_medication),
        )
        .route("/api/v1/medications/date-memos", get(list_date_memos))
        .route(
            "/api/v1/medications/date-memos/{memo_date}",
            put(upsert_date_memo),
        )
        .route(
            "/api/v1/medications/visits",
            get(list_care_visits).post(add_care_visit),
        )
        .route(
            "/api/v1/medications/visits/{visit_id}",
            put(update_care_visit).delete(delete_care_visit),
        )
}

pub fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

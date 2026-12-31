//! F05 약 봉투 사진 분석 모델. Python `schemas/ocr.py`의 Rust 대응이다.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::common::{check_len, default_disclaimer};

/// 봉투 분석 진행·결과 종류.
pub const OCR_STATUSES: [&str; 2] = ["done", "failed"];
/// 진행 상황 줄 종류.
pub const OCR_EVENT_TYPES: [&str; 5] = ["step", "lines", "search", "done", "error"];
/// 진행 단계: 준비 → 글자 읽기 → 약 찾기 → (못 찾은 약 크게 다시 읽기) → 정리.
pub const OCR_STEPS: [&str; 5] = ["prepare", "read", "match", "reread", "finish"];

/// 봉투에서 읽은 약 하나. 읽지 못한 값은 비어 있다 (지어내지 않음).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EnvelopeDrug {
    /// 읽은 그대로 (OCR이 틀리게 읽었을 수 있음).
    #[serde(default)]
    pub name: Option<String>,
    /// 1회 양 ('1', '0.5').
    #[serde(default)]
    pub amount: Option<String>,
    /// 단위 ('정', '캡슐', '포', 'mL', '매'). 정·캡슐은 이름의 제형,
    /// 물약·가루약은 봉투에 또렷이 읽힌 글자 먼저. 모르면 비움.
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub times_per_day: Option<i64>,
    #[serde(default)]
    pub days: Option<i64>,
    /// 복용 시간 ('식후 30분'). 봉투에 문장으로 적혀 있을 때만.
    #[serde(default)]
    pub timing: Option<String>,
    /// 읽은 이름(괄호·띄어쓰기 빼고)이 우리 약 데이터의 제품명과 똑같으면 `true`.
    #[serde(default)]
    pub verified: bool,
    /// 이름에 흐린 글자(확신 점수 0.6 미만)가 있어 이름을 지웠으면 `true` ('글자가 흐려서 읽을 수 없어요').
    #[serde(default)]
    pub unclear: bool,
    /// `unclear`일 때 비교용으로 보여 줄 사진에서 읽힌 글자. 흐린 글자는 `?` ('세토?이?서방정').
    #[serde(default)]
    pub read_text: Option<String>,
    /// 봉투에 이름이 '...'으로 잘려 인쇄돼 있으면 `true` ('이름이 잘려 있어요'). `name`은 잘린 앞부분.
    #[serde(default)]
    pub truncated: bool,
    /// 또렷하게 읽었지만 약 데이터(DB·공공 API)에 똑같은 약도 비슷한 약도 없으면 `true`
    /// ('약 데이터에서 찾지 못했어요').
    #[serde(default)]
    pub not_found: bool,
    /// 식약처 허가가 끝난 약이면 그 상태('취하'·'취소'·'유효기간만료')와 날짜('YYYYMMDD').
    /// 사용자 결정, 실측: 알비스정 취하 2024-02-07.
    #[serde(default)]
    pub cancelled: Option<String>,
    #[serde(default)]
    pub cancelled_date: Option<String>,
    /// 약 데이터에 없는데 식약처가 제때 답하지 않아 확인하지 못했으면 `true`
    /// ('식약처에서 확인하지 못했어요', 사용자 결정).
    #[serde(default)]
    pub lookup_failed: bool,
    /// 흐린 글자가 있어 지운 복용방법 값 ('amount', 'times_per_day', 'days') —
    /// 화면에 그 값만 '읽지 못했어요'.
    #[serde(default)]
    pub unclear_fields: Vec<String>,
    /// 똑같은 약이 없을 때 비슷한 제품명 (최대 3개, '혹시 이 약인가요?').
    /// 이름을 바꾸지 않고 사용자가 고른다.
    #[serde(default)]
    pub suggestions: Vec<String>,
    /// 1회 양은 있는데 단위를 모를 때, 제안 이름마다 그 이름의 제형으로 정한 단위
    /// ({'세브론캡슐': '캡슐'}). 사용자가 제안을 고르면 화면이 이 단위로 채우고,
    /// 선택을 취소하면 다시 비운다 (사용자 결정).
    #[serde(default)]
    pub suggestion_units: HashMap<String, String>,
}

impl EnvelopeDrug {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 약 봉투 분석 결과. 원본 사진은 저장하지 않고, 추출한 약 이름만 돌려준다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrEnvelopeResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub job_id: String,
    pub status: String,
    /// 추출한 약 이름.
    pub extracted_names: Vec<String>,
    /// 약 이름과 복용방법.
    #[serde(default)]
    pub drugs: Vec<EnvelopeDrug>,
    /// 읽은 글자 전체 (표 제목 줄부터, 개인정보 줄은 뺌). 저장하지 않는다.
    #[serde(default)]
    pub lines: Vec<String>,
    /// `lines`의 줄마다 흐린 글자(확신 점수 0.6 미만)의 글자 위치.
    /// 점수를 못 주는 OCR이면 모두 빈 목록.
    #[serde(default)]
    pub line_marks: Vec<Vec<i64>>,
    /// 사진에서 읽은 조제일자 ('YYYYMMDD').
    /// 못 읽었으면 없음 — 그때는 저장한 날을 쓴다 (사용자 결정).
    #[serde(default)]
    pub dispense_date: Option<String>,
}

impl OcrEnvelopeResponse {
    /// `status` 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !OCR_STATUSES.contains(&self.status.as_str()) {
            return Err("status는 done·failed 중 하나여야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 분석 결과에서 사용자가 직접 고친 약 이름 (사용자 결정: 고친 이름으로 약 데이터를 다시 찾음).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvelopeNameCheckRequest {
    pub name: String,
}

impl EnvelopeNameCheckRequest {
    /// 이름 1–100자를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("name", &self.name, Some(1), Some(100))?;
        Ok(())
    }
}

/// 고친 이름을 사진 분석과 같은 기준으로 찾은 결과.
///
/// 똑같은 약이 있으면 `verified`, 비슷한 약만 있으면 `suggestions`(최대 3개),
/// 아무것도 없으면 `not_found`다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvelopeNameCheckResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub name: String,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub suggestions: Vec<String>,
    /// 제안 이름마다 그 이름의 제형으로 정한 단위 ({'세브론캡슐': '캡슐'}). 고친 칸에 단위가 없을 때 화면이 씀.
    #[serde(default)]
    pub suggestion_units: HashMap<String, String>,
    #[serde(default)]
    pub not_found: bool,
    /// 허가가 끝난 약·식약처 확인 실패 (`EnvelopeDrug`와 같은 뜻).
    #[serde(default)]
    pub cancelled: Option<String>,
    #[serde(default)]
    pub cancelled_date: Option<String>,
    #[serde(default)]
    pub lookup_failed: bool,
}

impl EnvelopeNameCheckResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 진행 상황 스트림(NDJSON)의 한 줄 (사용자 결정: 분석 진행 상황 표시).
///
/// - `step`: 단계가 바뀜 (prepare 사진 준비 → read 글자 읽기 → match 약 데이터 찾기
///   → (reread 못 찾은 약이 있으면 크게 다시 읽기) → finish 정리)
/// - `lines`: 지금까지 읽은 줄 수 (`count`). 읽은 글자 내용은 보내지 않는다 —
///   다 읽기 전에는 개인정보 줄을 가릴 수 없어서
/// - `done`: 마지막 줄, 결과 (`result`)
/// - `error`: 마지막 줄, 표준 오류 (`error`)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrEnvelopeEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    // 스트림은 `None`인 칸을 빼고 보낸다 (Python `exclude_none=True`와 같음).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
    /// `search` 줄에서 지금 찾는 약 이름들 (흐린 글자는 `?`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<OcrEnvelopeResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<super::common::ErrorResponse>,
}

impl OcrEnvelopeEvent {
    /// 줄 종류·단계 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !OCR_EVENT_TYPES.contains(&self.event_type.as_str()) {
            return Err("type이 올바르지 않습니다.".to_string());
        }
        if let Some(step) = &self.step
            && !OCR_STEPS.contains(&step.as_str())
        {
            return Err("step이 올바르지 않습니다.".to_string());
        }
        Ok(())
    }
}

//! F07 AI 채팅 모델. Python `schemas/chat.py`의 Rust 대응이다.
//!
//! HTTP 채팅(`/chat`, `/chat/stream`)은 화면이 대화 기록을 매번 보내고,
//! WebSocket 채팅(`/chat/ws`)은 서버가 대화방(DB)에서 읽는다.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::common::{AnyMap, check_len, default_disclaimer};
use super::drugs::{DRUG_KINDS, SECTION_TYPES};

/// 한 질문에 함께 물을 수 있는 약 이름 수 (사진에서 고른 약).
/// 약 봉투·처방전 여러 장이면 10개를 넘기도 한다.
/// 화면 `frontend/src/constants/chat.js`의 `MAX_DRUG_NAMES`와 같이 바꾼다.
pub const MAX_DRUG_NAMES: usize = 20;

/// 채팅 말 역할.
pub const CHAT_ROLES: [&str; 2] = ["user", "assistant"];
/// 답 블록 종류.
pub const CHAT_BLOCK_KINDS: [&str; 3] = ["tool", "answer", "reasoning"];
/// 스트림 진행 상황 종류.
pub const CHAT_EVENT_TYPES: [&str; 10] = [
    "status",
    "thinking",
    "thought",
    "reasoning",
    "tool",
    "tool_done",
    "answering",
    "delta",
    "done",
    "error",
];
/// 답 아래 화면 이동 버튼의 갈 수 있는 화면.
pub const CHAT_LINK_PAGES: [&str; 2] = ["medications", "medications_import"];

/// 지난 대화·이번 질문에 들어가는 말 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

impl ChatMessage {
    /// 역할 선택지와 본문 1–2000자를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !CHAT_ROLES.contains(&self.role.as_str()) {
            return Err("role은 user·assistant 중 하나여야 합니다.".to_string());
        }
        check_len("content", &self.content, Some(1), Some(2000))?;
        Ok(())
    }
}

/// HTTP 채팅 요청. 지난 대화 + 이번 질문 (마지막은 반드시 `user`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRequest {
    pub messages: Vec<ChatMessage>,
    /// 이번 질문의 약 이름들 (사진에서 사용자가 확인한 이름). 2개 이상이면 약마다 따로 찾는다.
    #[serde(default)]
    pub drug_names: Vec<String>,
    /// 답할 채팅 모델 (`GET /chat/models`의 id). 비우면 서버 기본값(`models.jsonc`).
    #[serde(default)]
    pub model: Option<String>,
}

impl ChatRequest {
    /// 말 1–20개·마지막 말은 사용자 질문·약 이름·모델을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if self.messages.is_empty() || self.messages.len() > 20 {
            return Err("messages는 1개 이상 20개 이하이어야 합니다.".to_string());
        }
        for message in &self.messages {
            message.validate()?;
        }
        if self.messages.last().map(|m| m.role.as_str()) != Some("user") {
            return Err("마지막 메시지는 사용자 질문이어야 합니다.".to_string());
        }
        validate_drug_names(&self.drug_names)?;
        if let Some(model) = &self.model {
            check_len("model", model, Some(1), Some(60))?;
        }
        Ok(())
    }
}

/// WebSocket 질문 (`type: ask`). 대화 기록은 보내지 않는다 — 서버가 대화방(DB)에서 읽는다.
/// `conversation_id`가 없으면 새 대화방을 만든다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatAsk {
    #[serde(default)]
    pub conversation_id: Option<i64>,
    pub content: String,
    #[serde(default)]
    pub drug_names: Vec<String>,
    /// 답할 채팅 모델 (`GET /chat/models`의 id). 비우면 서버 기본값(`models.jsonc`).
    #[serde(default)]
    pub model: Option<String>,
}

impl ChatAsk {
    /// 본문 1–2000자·약 이름·모델을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("content", &self.content, Some(1), Some(2000))?;
        validate_drug_names(&self.drug_names)?;
        if let Some(model) = &self.model {
            check_len("model", model, Some(1), Some(60))?;
        }
        Ok(())
    }
}

/// 사진 약 이름 목록의 공통 검사. 각 1–60자, 전체 최대 `MAX_DRUG_NAMES`개다.
pub fn validate_drug_names(names: &[String]) -> Result<(), String> {
    if names.len() > MAX_DRUG_NAMES {
        return Err(format!(
            "drug_names는 {MAX_DRUG_NAMES}개까지 물을 수 있어요."
        ));
    }
    for name in names {
        check_len("drug_names", name, Some(1), Some(60))?;
    }
    Ok(())
}

/// WebSocket 이어받기 (`type: resume`). 답(`assistant`) 번호와, 이미 받은 진행 상황 개수(`from_seq`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatResume {
    pub message_id: i64,
    #[serde(default)]
    pub from_seq: i64,
}

impl ChatResume {
    /// `from_seq`는 0 이상이어야 한다.
    pub fn validate(&self) -> Result<(), String> {
        if self.from_seq < 0 {
            return Err("from_seq는 0 이상이어야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 답변 근거로 쓴 약 정보.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSource {
    pub drug_id: i64,
    pub kind: String,
    pub product_name: String,
    pub section_type: String,
    pub source: String,
}

impl ChatSource {
    /// 약 종류·구역 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !DRUG_KINDS.contains(&self.kind.as_str()) {
            return Err("kind는 human·animal·supplement·plant 중 하나여야 합니다.".to_string());
        }
        if !SECTION_TYPES.contains(&self.section_type.as_str()) {
            return Err("section_type이 올바르지 않습니다.".to_string());
        }
        Ok(())
    }
}

/// 답변 근거로 쓴 식약처 약 설명서 (e약은요·허가정보).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LabelSource {
    pub product_name: String,
    pub section_type: String,
    pub source: String,
    pub url: String,
    /// 답의 근거가 된 설명서 원문 문장 (증상으로 약 찾기: 효능 첫 문장·음주 주의 문장).
    /// 없으면 항목 이름만 보여 준다.
    #[serde(default)]
    pub quote: Option<String>,
}

impl LabelSource {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 답변 근거로 쓴 웹 검색 결과 (확인되지 않은 정보).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebSource {
    pub title: String,
    pub url: String,
}

impl WebSource {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 답변 근거로 쓴 내 정보 기록 (내 약·진찰). 목록이 어디서 왔는지 보여 주는 카드 한 장이다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordSource {
    pub title: String,
    pub detail: String,
}

impl RecordSource {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 답 아래에 붙는 화면 이동 버튼. `page`는 화면 이름(경로는 프론트 `constants/routes.js`가 정함).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatLink {
    pub label: String,
    pub page: String,
}

impl ChatLink {
    /// 갈 수 있는 화면 이름인지 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !CHAT_LINK_PAGES.contains(&self.page.as_str()) {
            return Err("page는 medications·medications_import 중 하나여야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 약 이름 제안: 질문 속 `original`을 `name`으로 바꿔 다시 물어볼 수 있다 (오타 대응).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NameSuggestion {
    pub original: String,
    pub name: String,
}

impl NameSuggestion {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 에이전트가 한 단계에서 생각하고 부른 도구 (화면 표시용).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentStep {
    pub thought: String,
    /// 화면에 보여 줄 도구 이름.
    pub tool: String,
    pub query: String,
    /// 도구가 결과를 찾았는지.
    pub found: bool,
    /// AI 대신 규칙이 정한 단계인지 (AI 형식 오류·결과 없이 멈춤 등).
    #[serde(default)]
    pub by_rule: bool,
    /// 오류로 호출이 끝나지 못함 (`found=False`와 구분: 그건 호출은 됐는데 결과 없음).
    #[serde(default)]
    pub failed: bool,
    /// 답에서 이 단계가 속한 약 머리줄 이름 (여러 약 답의 위치 고정용, AI 검색어와 다를 수 있음).
    #[serde(default)]
    pub anchor: Option<String>,
}

impl AgentStep {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 답을 이루는 블록 하나 (순서대로 붙여서 보여 준다, 매칭 없음).
///
/// `tool`은 그 자리에서 부른 도구 호출, `answer`는 그 자리에서 쓴 답 토막,
/// `reasoning`은 답을 쓰기 전 AI의 생각 (모델 원문 그대로, 영어일 수 있음 — 안전 검사 전이라 화면은 접어서 보여 준다).
/// 같은 답의 블록은 같은 `chat_id`를 갖고 `seq` 1, 2, 3... 순서대로 붙인다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatBlock {
    pub kind: String,
    /// 이 답의 조립 키 (uuidv7 32자리 hex).
    #[serde(default)]
    pub chat_id: String,
    /// 답 안의 순서 (1부터).
    #[serde(default)]
    pub seq: i64,
    /// `tool` 블록의 도구 호출.
    #[serde(default)]
    pub step: Option<AgentStep>,
    /// `answer` 블록의 답 글자, `reasoning` 블록의 생각 글.
    #[serde(default)]
    pub text: String,
    /// `reasoning` 블록: 생각한 시간(초).
    #[serde(default)]
    pub seconds: Option<f64>,
}

impl ChatBlock {
    /// 블록 종류 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !CHAT_BLOCK_KINDS.contains(&self.kind.as_str()) {
            return Err("kind는 tool·answer·reasoning 중 하나여야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 지도 답장: 찾을 장소 이름(비면 내 위치)과 종류. 좌표는 남기지 않는다.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatPlaceMap {
    pub place: String,
    pub kinds: Vec<String>,
}

impl ChatPlaceMap {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 채팅의 약 봉투 모달에서 찾은 약 하나 (모달이 고른 이름·고친 복용방법을 덮어쓴 값).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvelopeRecordDrug {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub times_per_day: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<String>,
    /// 알약 모달에서 고른 후보의 식약처 각인 (앞/뒤). 약 봉투는 비움.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imprint: Option<String>,
}

/// 모달의 분석 결과 중 채팅 말풍선에 남길 요점 (찾은 약 목록·조제일자).
/// `kind`: 'envelope'(약 봉투·처방전) / 'pill'(알약 사진 — 후보 중 사용자가 고른 약 하나만).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvelopeRecordCard {
    #[serde(default = "default_envelope_kind")]
    pub kind: String,
    pub drugs: Vec<EnvelopeRecordDrug>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispense_date: Option<String>,
}

/// 모달의 분석 결과를 남긴 대화방·카드 메시지 번호 (대화방이 없었으면 새로 만듦).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvelopeRecorded {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub conversation_id: i64,
    pub message_id: i64,
}

fn default_envelope_kind() -> String {
    "envelope".to_string()
}

/// 채팅 답변 본문.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub reply: String,
    /// 답 블록 조립 순서 (tool 호출과 답 토막이 나온 순서 그대로). 없으면 예전처럼 `reply` + `steps`로 보여 준다.
    #[serde(default)]
    pub blocks: Vec<ChatBlock>,
    /// 이 답의 조립 키 (uuidv7 32자리 hex, `blocks`의 `chat_id`와 같음).
    #[serde(default)]
    pub chat_id: String,
    pub sources: Vec<ChatSource>,
    /// 우리 약 데이터에 근거가 없어 식약처 약 설명서로 답했을 때만 채워진다.
    #[serde(default)]
    pub label_sources: Vec<LabelSource>,
    /// 우리 데이터·식약처 모두 없어 백과사전으로 보충했을 때만 채워진다.
    #[serde(default)]
    pub web_sources: Vec<WebSource>,
    /// 내 약·내 기록 도구로 답했을 때 (내 정보 기록에서 가져온 목록).
    #[serde(default)]
    pub record_sources: Vec<RecordSource>,
    /// 에이전트가 이번 답변에 쓴 도구 이름 (화면 표시용).
    #[serde(default)]
    pub tools_used: Vec<String>,
    /// 에이전트가 단계마다 생각한 것과 부른 도구.
    #[serde(default)]
    pub steps: Vec<AgentStep>,
    /// 아무 자료도 못 찾았을 때, 오타로 보이는 약 이름의 비슷한 실제 이름 ("혹시 이 약인가요?").
    #[serde(default)]
    pub suggestions: Vec<NameSuggestion>,
    /// 답 아래 화면 이동 버튼 (진료정보 넣기 요청 → 내 정보·가져오기 화면).
    #[serde(default)]
    pub links: Vec<ChatLink>,
    /// `true`면 규칙이 응급 표현을 감지해 AI 대신 고정 안내를 돌려준 것이다.
    pub emergency: bool,
    /// 약국·병원 찾기 질문이면 지도 답장 (없으면 null — Python과 같은 모양).
    #[serde(default)]
    pub place_map: Option<ChatPlaceMap>,
}

impl ChatResponse {
    /// 들어 있는 근거·버튼들의 선택지를 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for source in &self.sources {
            source.validate()?;
        }
        for block in &self.blocks {
            block.validate()?;
        }
        for link in &self.links {
            link.validate()?;
        }
        Ok(())
    }
}

/// `POST /api/v1/chat/stream`이 한 줄씩 보내는 진행 상황 (NDJSON).
///
/// `status`·`thinking`·`answering`은 지금 하는 일, `tool`은 도구를 부르기 시작,
/// `tool_done`은 도구 결과, `thought`는 계획 중인 AI의 생각(받은 데까지의 전체 글, `text`),
/// `delta`는 답변 문장 하나 (검사를 통과한 것만, `text`),
/// `reasoning`은 답을 쓰기 전 AI의 생각 조각 (모델 원문, 이어 붙인다, `text`),
/// `done`은 최종 답변 (`response`, 마지막 줄),
/// `error`는 처리 중 오류 (`error`, 마지막 줄, 표준 오류 형식).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    /// 화면에 보여 줄 짧은 설명.
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub step: Option<AgentStep>,
    /// `delta`: 이어 붙일 답변 문장.
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub response: Option<ChatResponse>,
    #[serde(default)]
    pub error: Option<super::common::ErrorResponse>,
}

impl ChatEvent {
    /// 진행 상황 종류 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !CHAT_EVENT_TYPES.contains(&self.event_type.as_str()) {
            return Err("type이 올바르지 않습니다.".to_string());
        }
        Ok(())
    }
}

/// 사진에서 찾은 약 이름 하나. `confirmed`면 실제 약 이름과 맞춰 본 것이고,
/// 아니면 사용자가 확인해야 한다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhotoDrug {
    /// 사진에서 읽은 글자 (OCR 결과).
    pub text: String,
    pub confirmed: bool,
    /// 확인된 제품명 (우리 약 정보·식약처).
    #[serde(default)]
    pub name: Option<String>,
    /// 질문에 넣을 이름 (괄호 속 성분명 등을 뺀 것).
    #[serde(default)]
    pub ask_name: Option<String>,
    /// 확인한 자료.
    #[serde(default)]
    pub source: Option<String>,
    /// 확인 못 했을 때 '혹시 이 약?' 후보 (`suggestions`의 첫째).
    #[serde(default)]
    pub suggestion: Option<String>,
    /// '혹시 이 약인가요?' 후보 (최대 3개, 약 봉투 분석 F05와 같은 제안).
    #[serde(default)]
    pub suggestions: Vec<String>,
    /// 이름에 흐린 글자가 있어 읽을 수 없음 (`text`는 흐린 글자를 `?`로 바꾼 글자).
    #[serde(default)]
    pub unclear: bool,
    /// 봉투에 이름이 잘려 인쇄됨 ('이름이 잘려 있어요').
    #[serde(default)]
    pub truncated: bool,
    /// 약 데이터·공공 API에 없음 ('약 데이터에서 찾지 못했어요.').
    #[serde(default)]
    pub not_found: bool,
    /// 식약처 허가가 끝난 약의 상태 ('취하' 등)와 날짜 ('YYYYMMDD'). 확인됨으로 보지 않는다.
    #[serde(default)]
    pub cancelled: Option<String>,
    #[serde(default)]
    pub cancelled_date: Option<String>,
    /// 식약처가 제때 답하지 않아 확인하지 못함.
    #[serde(default)]
    pub lookup_failed: bool,
    /// 복용방법 (약 봉투 분석 F05에서 읽은 그대로, 읽지 못한 값은 비어 있음).
    /// 카드에 '1회 1정 · 하루 3번 · 7일 · 식후 30분'으로 보여 준다.
    #[serde(default)]
    pub amount: Option<String>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub times_per_day: Option<i64>,
    #[serde(default)]
    pub days: Option<i64>,
    #[serde(default)]
    pub timing: Option<String>,
    /// 흐린 글자라 지운 복용방법 값 (`amount` 등) — 그 값만 '읽지 못했어요'.
    #[serde(default)]
    pub unclear_fields: Vec<String>,
    /// 단위를 모를 때 제안 이름마다 그 제형 단위.
    #[serde(default)]
    pub suggestion_units: HashMap<String, String>,
}

impl PhotoDrug {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 채팅 사진 첨부: 사진에서 찾은 약 이름들. 사진과 OCR 원문은 저장하지 않는다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatPhotoResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub drugs: Vec<PhotoDrug>,
    /// 사진에서 읽은 조제일자 ('YYYYMMDD', 약 봉투 분석 F05).
    /// 못 읽었으면 없음 — '내 정보에 추가'는 오늘 날짜를 묻는다.
    #[serde(default)]
    pub dispense_date: Option<String>,
    /// 카드를 남긴 대화 기록 (대화방이 없었으면 새로 만든 대화방, 카드 메시지 번호 — '질문함'·'추가함'을 남길 때 씀).
    #[serde(default)]
    pub conversation_id: Option<i64>,
    #[serde(default)]
    pub message_id: Option<i64>,
}

impl ChatPhotoResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 사진 카드에서 한 일: 고른 약으로 질문함(`used`)·내 정보에 추가함(`added`). 보낸 것만 바꾼다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhotoCardMark {
    #[serde(default)]
    pub used: Option<bool>,
    #[serde(default)]
    pub added: Option<bool>,
}

impl PhotoCardMark {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 사진 카드 표시 결과.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhotoCardMarked {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub card: AnyMap,
}

impl PhotoCardMarked {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 채팅에서 고를 수 있는 모델 (프롬프트가 등록된 = 팀이 시험한 모델).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatModelOption {
    pub id: String,
    pub label: String,
    /// llama 서버 설정(`scripts/llm-models.ini`)에 있는지. 없으면 고를 수 없다.
    pub available: bool,
}

impl ChatModelOption {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 고를 수 있는 채팅 모델 목록.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatModels {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub models: Vec<ChatModelOption>,
    pub default: String,
}

impl ChatModels {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

//! F11 하루 복용 일정 모델. Python `schemas/schedule.py`의 Rust 대응이다.
//!
//! 사용자가 입력한 처방을 시간대별로 정리만 한다.

use serde::{Deserialize, Serialize};

use super::common::{check_len, default_disclaimer};
use super::medications::{TIME_SLOTS, validate_time_slots};

/// 일정에 넣을 약 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleItemInput {
    pub drug_name: String,
    pub time_slots: Vec<String>,
    #[serde(default)]
    pub dose: Option<String>,
}

impl ScheduleItemInput {
    /// 약 이름 1–200자·시간대 1개 이상·용량 50자 상한을 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        check_len("drug_name", &self.drug_name, Some(1), Some(200))?;
        validate_time_slots(&self.time_slots)?;
        if let Some(dose) = &self.dose {
            check_len("dose", dose, None, Some(50))?;
        }
        Ok(())
    }
}

/// 하루 복용 일정 요청.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleRequest {
    pub items: Vec<ScheduleItemInput>,
}

impl ScheduleRequest {
    /// 약 1–30개와 각 약을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if self.items.is_empty() || self.items.len() > 30 {
            return Err("items는 1개 이상 30개 이하이어야 합니다.".to_string());
        }
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// 시간대별 일정에 들어가는 약 1건.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleEntry {
    pub drug_name: String,
    #[serde(default)]
    pub dose: Option<String>,
}

impl ScheduleEntry {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 시간대 1칸과 그 시간에 먹을 약들.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleSlot {
    pub time_slot: String,
    pub entries: Vec<ScheduleEntry>,
}

impl ScheduleSlot {
    /// 시간대 선택지를 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        if !TIME_SLOTS.contains(&self.time_slot.as_str()) {
            return Err("time_slot은 아침·점심·저녁·자기전 중 하나여야 합니다.".to_string());
        }
        Ok(())
    }
}

/// 하루 복용 일정 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    pub slots: Vec<ScheduleSlot>,
}

impl ScheduleResponse {
    /// 들어 있는 시간대 칸들을 함께 검사한다.
    pub fn validate(&self) -> Result<(), String> {
        for slot in &self.slots {
            slot.validate()?;
        }
        Ok(())
    }
}

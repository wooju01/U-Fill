//! F11 하루 복용 일정. 사용자가 입력한 처방을 시간대별로 정리만 한다 (판단·추천 없음).
//! Python `services/schedule.py`의 대응이다.

use crate::{
    config::DISCLAIMER,
    schemas::{
        medications::TIME_SLOTS,
        schedule::{ScheduleEntry, ScheduleItemInput, ScheduleResponse, ScheduleSlot},
    },
};

/// 시간대별로 처방을 정리한다. 시간대 순서는 `TIME_SLOTS`(아침·점심·저녁·자기전) 그대로다.
pub fn build_schedule(items: Vec<ScheduleItemInput>) -> ScheduleResponse {
    let slots = TIME_SLOTS
        .iter()
        .map(|slot| ScheduleSlot {
            time_slot: (*slot).to_string(),
            entries: items
                .iter()
                .filter(|item| item.time_slots.iter().any(|s| s == slot))
                .map(|item| ScheduleEntry {
                    drug_name: item.drug_name.clone(),
                    dose: item.dose.clone(),
                })
                .collect(),
        })
        .collect();
    ScheduleResponse {
        disclaimer: DISCLAIMER.to_string(),
        slots,
    }
}

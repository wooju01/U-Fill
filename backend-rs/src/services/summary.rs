//! F12 복용 상태 2~3줄 요약. 숫자·경고는 규칙으로 계산하고, AI는 마지막 한 줄만 만든다.
//! Python `services/summary.py`의 대응이다.

use chrono::{Duration, NaiveDate};

use crate::{
    config::DISCLAIMER,
    errors::AppError,
    providers::llm::make_llm,
    repositories::medications::{MedicationsRepository, SqlMedicationsRepository},
    schemas::{medications::Medication, summary::SummaryResponse},
    state::AppState,
};

use super::interactions::judge_interactions;

const SYSTEM: &str = "복용 현황을 한 문장으로 부드럽게 정리하라. 의학적 판단은 하지 마라.";
/// AI 한 줄을 만들지 못했을 때 대신 붙이는 안내 문장. 규칙 줄 2개는 그대로 둔다.
const SUMMARY_FALLBACK: &str =
    "매일 같은 시간에 챙겨 드시고, 궁금한 점은 의사나 약사와 상의하세요.";

fn slots_of(med: &Medication) -> &[String] {
    &med.time_slots
}

/// 오늘 먹는 약인지. 조제일자가 없으면(직접 등록) 먹는 중으로 보고, 있으면 조제일부터 복용일수 동안만.
///
/// 가져온 약은 지난 처방이 모두 쌓여 있어, 몇 년 전 약끼리 조합 경고가 나오지 않게 한다.
/// 복용일수가 없으면 조제일 하루다.
pub fn is_current(med: &Medication, today: NaiveDate) -> bool {
    if med.dispense_date.trim().is_empty() {
        return true;
    }
    let digits: String = med
        .dispense_date
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    if digits.len() < 8 {
        return false;
    }
    let start = match NaiveDate::parse_from_str(&digits[..8], "%Y%m%d") {
        Ok(start) => start,
        Err(_) => return false,
    };
    let day_digits: String = med
        .days_total
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let days: i64 = if day_digits.is_empty() {
        1
    } else {
        day_digits.parse().unwrap_or(1)
    };
    start <= today && today < start + Duration::days(days.max(1))
}

/// 복용 상태 요약. 조합 경고는 조합 경고 화면(F08·F09)과 같은 판정 (약 데이터 + 식약처 DUR),
/// 오늘 먹는 약끼리만 본다.
pub async fn summarize(state: &AppState, user_id: &str) -> Result<SummaryResponse, AppError> {
    let meds: Vec<Medication> = if state.use_mock_db() {
        state
            .mem
            .medications
            .lock()
            .expect("잠금 오류")
            .list(user_id)
    } else {
        let pool = state.pool.clone().ok_or_else(AppError::internal)?;
        SqlMedicationsRepository::new(pool)
            .list(user_id)
            .await
            .map_err(|_| AppError::internal())?
    };
    if meds.is_empty() {
        return Ok(SummaryResponse {
            disclaimer: DISCLAIMER.to_string(),
            user_id: user_id.to_string(),
            med_count: 0,
            lines: vec!["등록된 약이 없습니다.".to_string()],
        });
    }

    let mut lines = vec![{
        let used: Vec<&str> = crate::schemas::medications::TIME_SLOTS
            .iter()
            .copied()
            .filter(|slot| meds.iter().any(|m| slots_of(m).iter().any(|s| s == slot)))
            .collect();
        if used.is_empty() {
            // 가져온 약은 시간대가 없어 조제일자 기준으로만 센다
            format!("등록된 약 {}개가 있습니다.", meds.len())
        } else {
            format!(
                "등록된 약 {}개를 {}에 복용하고 있습니다.",
                meds.len(),
                used.join(", ")
            )
        }
    }];

    let today = chrono::Local::now().date_naive();
    let current: Vec<&Medication> = meds.iter().filter(|m| is_current(m, today)).collect();
    if current.len() < 2 {
        lines.push("지금 먹는 약이 2개보다 적어 조합 경고는 확인하지 않았습니다.".to_string());
    } else {
        let mut ids: Vec<i64> = current.iter().filter_map(|m| m.drug_id).collect();
        ids.sort_unstable();
        ids.dedup();
        let j = judge_interactions(state, &ids, true).await?;
        let warn = j.contraindications.len() + j.duplicates.len() + j.same_ingredients.len();
        // 약 데이터와 연결되지 않은 약(가져오기에서 못 찾은 약 등)도 확인하지 못한 약으로 센다
        let unchecked = j.unchecked.len() + current.iter().filter(|m| m.drug_id.is_none()).count();
        if warn > 0 {
            lines.push(format!(
                "지금 먹는 약 {}개의 조합 확인 결과 경고 {}건이 있습니다.",
                current.len(),
                warn
            ));
        } else {
            lines.push(format!(
                "지금 먹는 약 {}개에서 식약처 DUR로 확인된 조합 경고는 없습니다.",
                current.len()
            ));
        }
        if unchecked > 0 {
            let last = lines.pop().expect("두 번째 줄이 있어야 한다");
            lines.push(format!("{last} 약 {unchecked}개는 확인하지 못했습니다."));
        }
    }

    // 마지막 한 줄만 AI가 만든다 (Python `summarize`와 같다).
    // AI가 없거나 실패해도 규칙 줄은 그대로 두고 안내 문장을 붙인다 (에러로 죽지 않음).
    let llm = make_llm(&state.settings, None);
    let last = llm.generate(SYSTEM, &lines[0]).await.unwrap_or_else(|e| {
        tracing::warn!("복용 요약 문장 실패: {}", e.message);
        SUMMARY_FALLBACK.to_string()
    });
    lines.push(last);
    Ok(SummaryResponse {
        disclaimer: DISCLAIMER.to_string(),
        user_id: user_id.to_string(),
        med_count: meds.len() as i64,
        lines,
    })
}

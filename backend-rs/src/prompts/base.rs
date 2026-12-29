//! 채팅 모델 하나에 맞춘 프롬프트 묶음 (파이썬 `backend/app/prompts/base.py`를 옮김).
//!
//! - 구조체·함수 이름은 파이썬과 같다 (`ChatPrompts`, `build_prompts`).
//! - 프롬프트 문장 자체는 `common.rs`가 원문 그대로 들고 있다.

use std::collections::BTreeMap;

use crate::errors::AppError;

use super::common::COMMON;

/// `ChatPrompts`가 받을 수 있는 칸 이름 전부 (파이썬 dataclass 필드와 같다).
/// `build_prompts`·`loader`가 오타 검사용으로 함께 쓴다.
pub const FIELD_NAMES: &[&str] = &[
    "model",
    "plan",
    "hint",
    "plan_observation_limit",
    "answer_head",
    "web_rule",
    "answer_tail",
    "symptom_rule",
    "section_rule",
    "symptom_tail",
    "symptom_intro",
    "symptom_drug",
    "symptom_caution_note",
    "symptom_type_note",
    "record_rule",
    "missing_food_rule",
    "missing_food_alcohol",
    "length_short",
    "length_overview",
    "length_overview_one",
    "multi_one",
    "overview",
    "small_talk",
    "capability",
    "general_health",
    "summary",
    "extract",
    "label",
    "no_source",
    "narcotic_rule",
    "length_markdown",
    "length_whole_drug",
];

/// 받침에 맞는 조사 ('우유와', '자몽과' — 파이썬 `_wa`와 같다).
fn wa(word: &str) -> &'static str {
    match word.chars().last() {
        Some(last)
            if ('가'..='힣').contains(&last) && !(last as u32 - 0xAC00).is_multiple_of(28) =>
        {
            "과"
        }
        _ => "와",
    }
}

/// `{이름}` 자리만 한 번 훑으며 채운다.
/// 값 안에 든 `{...}`는 건드리지 않는다 (파이썬 `str.format`이 치환된 값을 다시 보지 않는 것과 같다).
/// 모르는 자리는 그대로 둔다 (실제로는 모든 자리가 알려져 있다).
fn fill(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) => {
                let key = &after[..end];
                match vars.iter().find(|(k, _)| *k == key) {
                    Some((_, value)) => out.push_str(value),
                    None => {
                        out.push('{');
                        out.push_str(key);
                        out.push('}');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 채팅 모델 하나에 맞춘 프롬프트 묶음.
/// 공통(`common.rs`)에 그 모델의 세부 칸을 덮어쓴 결과다.
#[derive(Debug, Clone)]
pub struct ChatPrompts {
    /// `backend/.env`의 `CHAT_MODEL` (= `scripts/llm-models.ini`의 섹션 이름).
    pub model: String,
    /// 계획: `{tools}`(도구 목록), `{hint}`, `{done}` 자리를 채운다.
    pub plan: String,
    /// 계획 힌트: `{hints}` 자리에 키워드 규칙이 고른 도구 이름.
    pub hint: String,
    /// 계획 프롬프트에 넣을 도구 결과 길이 (모델 문맥 크기에 맞춘다).
    pub plan_observation_limit: i64,
    /// 답변 = answer_head (+ web_rule) + [도구 결과] + answer_tail. `{length}` 자리에 길이 지시.
    pub answer_head: String,
    pub web_rule: String,
    pub answer_tail: String,
    /// 증상으로 약 찾기 결과로 답할 때 덧붙이는 지시.
    pub symptom_rule: String,
    /// 증상 도구가 부작용·주의사항·상호작용 글에서 찾은 결과로 답할 때 symptom_rule 대신 쓰는 지시 (`{section}`).
    pub section_rule: String,
    /// 증상(효능) 답에만 도구 결과 뒤 맨 끝에 붙이는 짧은 다시 말하기.
    pub symptom_tail: String,
    /// 증상 답을 약마다 따로 쓸 때: 첫머리·끝맺음 지시 (`{names}`, 약 카드는 주지 않음).
    pub symptom_intro: String,
    /// 약 하나의 목록 줄·주의 줄 지시 (`{card}`).
    pub symptom_drug: String,
    /// 약 종류의 주의 질문일 때 (`{drug_type}`).
    pub symptom_caution_note: String,
    /// 약 종류의 부작용 질문일 때 symptom_intro·symptom_drug 뒤에 붙임 (`{drug_type}`).
    pub symptom_type_note: String,
    /// 내 약·내 기록 결과로 답할 때 맨 끝에 붙이는 지시 (작은 모델은 끝 지시를 잘 따른다).
    pub record_rule: String,
    /// 질문한 음식이 찾은 자료에 없을 때 맨 끝에 붙이는 지시 (`{foods}`, 자료에 술 주의가 있으면 `{alcohol}`).
    pub missing_food_rule: String,
    pub missing_food_alcohol: String,
    /// 답변 길이: 특정 항목을 콕 집어 물을 때 / 약을 통째로 물을 때 / 여러 약 중 하나를 쓸 때.
    pub length_short: String,
    pub length_overview: String,
    pub length_overview_one: String,
    /// 여러 약 중 하나만 쓰게 할 때 덧붙이는 지시 (`{name}`).
    pub multi_one: String,
    /// 약을 통째로 물을 때 항목별 정리의 칸 채우기 (`{context}`).
    pub overview: String,
    /// 인사·잡담, 할 수 있는 일 안내, 자료 없는 몸 상태 질문의 일반 건강 정보, 앞 답변 요약, 질문에서 약 이름 뽑기.
    pub small_talk: String,
    /// 할 수 있는 일을 물을 때 AI가 기능 소개로 답한다.
    pub capability: String,
    /// 자료를 못 찾은 몸 상태·증상 질문: 모델 자신의 의학 지식으로 일반 건강 정보 (약 이름·숫자 없이).
    pub general_health: String,
    pub summary: String,
    pub extract: String,
    /// 화면에 보일 모델 이름.
    pub label: String,
    /// (실험) 도구가 다 빈손일 때 AI가 자기 지식으로 답하는 지시. 비면 예전처럼 정해진 '찾지 못했어요'.
    pub no_source: String,
    /// 자료에 마약류 표시가 있을 때 답 끝에 붙이는 지시. 위험 판단은 AI가 한다 (코드는 표시·개수만).
    pub narcotic_rule: String,
    /// (실험 브랜치) 글로 답할 때 markdown 쓰기: 화면이 그리는 것(굵은 글씨·`- ` 목록)만, 쓸지는 AI가 정함.
    pub length_markdown: String,
    /// 실험 모드: 약을 통째로 물을 때 (칸을 정하지 않음).
    pub length_whole_drug: String,
}

impl ChatPrompts {
    /// 최종 답변 프롬프트를 만든다 (파이썬 `ChatPrompts.answer`와 같은 순서로 붙인다).
    #[allow(clippy::too_many_arguments)] // 파이썬 시그니처 그대로 (계약 동결)
    pub fn answer<S: AsRef<str>>(
        &self,
        context: &str,
        length: &str,
        from_web: bool,
        symptom: bool,
        missing_foods: &[S],
        label_alcohol: bool,
        records: bool,
        narcotic: bool,
    ) -> String {
        self.answer_with_section(
            context,
            length,
            from_web,
            symptom,
            missing_foods,
            label_alcohol,
            records,
            narcotic,
            "",
        )
    }

    /// `answer`에 증상 항목(`symptom_section`) 자리를 더한 판
    /// (파이썬 `ChatPrompts.answer`와 같다 — 빈 문자열이면 효능 지시).
    /// 기존 호출 자리(`flow.rs`·`multi.rs`·`prompts.rs`)를 그대로 두려고
    /// `answer`는 이 함수에 `""`를 넘긴다.
    #[allow(clippy::too_many_arguments)] // 파이썬 시그니처 그대로 (계약 동결)
    pub fn answer_with_section<S: AsRef<str>>(
        &self,
        context: &str,
        length: &str,
        from_web: bool,
        symptom: bool,
        missing_foods: &[S],
        label_alcohol: bool,
        records: bool,
        narcotic: bool,
        symptom_section: &str,
    ) -> String {
        let mut head = String::with_capacity(self.answer_head.len() + 512);
        head.push_str(&self.answer_head);
        if from_web {
            head.push_str(&self.web_rule);
        }
        // 증상 도구 결과: 효능 글이면 증상 지시, 부작용 등 다른 항목 글이면 그 항목 전용 지시.
        if symptom {
            if !symptom_section.is_empty() && !self.section_rule.is_empty() {
                head.push_str(&fill(&self.section_rule, &[("section", symptom_section)]));
            } else {
                head.push_str(&self.symptom_rule);
            }
        }
        let template = format!("{head}[도구 결과]\n{{context}}{}", self.answer_tail);
        let mut text = fill(&template, &[("context", context), ("length", length)]);
        if symptom && symptom_section.is_empty() && !self.symptom_tail.is_empty() {
            text.push_str(&self.symptom_tail);
        }
        if !missing_foods.is_empty() {
            let foods: Vec<&str> = missing_foods.iter().map(|s| s.as_ref()).collect();
            let foods = foods.join("·");
            let foods_wa = format!("{foods}{}", wa(&foods));
            let alcohol = if label_alcohol {
                fill(
                    &self.missing_food_alcohol,
                    &[("foods", &foods), ("foods_wa", &foods_wa)],
                )
            } else {
                String::new()
            };
            text.push_str(&fill(
                &self.missing_food_rule,
                &[
                    ("foods", foods.as_str()),
                    ("foods_wa", foods_wa.as_str()),
                    ("alcohol", alcohol.as_str()),
                ],
            ));
        }
        if records {
            text.push_str(&self.record_rule);
        }
        if narcotic {
            text.push_str(&self.narcotic_rule);
        }
        text
    }

    /// 검증용: 모든 칸을 `필드명 → 문자열`로 펼친다.
    /// 호출자가 파이썬 출력과 바이트 단위로 맞추는 용도다.
    pub fn to_map(&self) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        map.insert("model".to_string(), self.model.clone());
        map.insert("plan".to_string(), self.plan.clone());
        map.insert("hint".to_string(), self.hint.clone());
        map.insert(
            "plan_observation_limit".to_string(),
            self.plan_observation_limit.to_string(),
        );
        map.insert("answer_head".to_string(), self.answer_head.clone());
        map.insert("web_rule".to_string(), self.web_rule.clone());
        map.insert("answer_tail".to_string(), self.answer_tail.clone());
        map.insert("symptom_rule".to_string(), self.symptom_rule.clone());
        map.insert("section_rule".to_string(), self.section_rule.clone());
        map.insert("symptom_tail".to_string(), self.symptom_tail.clone());
        map.insert("symptom_intro".to_string(), self.symptom_intro.clone());
        map.insert("symptom_drug".to_string(), self.symptom_drug.clone());
        map.insert(
            "symptom_caution_note".to_string(),
            self.symptom_caution_note.clone(),
        );
        map.insert(
            "symptom_type_note".to_string(),
            self.symptom_type_note.clone(),
        );
        map.insert("record_rule".to_string(), self.record_rule.clone());
        map.insert(
            "missing_food_rule".to_string(),
            self.missing_food_rule.clone(),
        );
        map.insert(
            "missing_food_alcohol".to_string(),
            self.missing_food_alcohol.clone(),
        );
        map.insert("length_short".to_string(), self.length_short.clone());
        map.insert("length_overview".to_string(), self.length_overview.clone());
        map.insert(
            "length_overview_one".to_string(),
            self.length_overview_one.clone(),
        );
        map.insert("multi_one".to_string(), self.multi_one.clone());
        map.insert("overview".to_string(), self.overview.clone());
        map.insert("small_talk".to_string(), self.small_talk.clone());
        map.insert("capability".to_string(), self.capability.clone());
        map.insert("general_health".to_string(), self.general_health.clone());
        map.insert("summary".to_string(), self.summary.clone());
        map.insert("extract".to_string(), self.extract.clone());
        map.insert("label".to_string(), self.label.clone());
        map.insert("no_source".to_string(), self.no_source.clone());
        map.insert("narcotic_rule".to_string(), self.narcotic_rule.clone());
        map.insert("length_markdown".to_string(), self.length_markdown.clone());
        map.insert(
            "length_whole_drug".to_string(),
            self.length_whole_drug.clone(),
        );
        map
    }
}

/// 공통 프롬프트에 그 모델의 세부 칸(다른 부분만)을 덮어써 묶음을 만든다.
///
/// `overrides`는 전체 칸표다 (`loader`가 공통과 합쳐서 넘긴다).
/// 없는 칸 이름을 쓰면 바로 오류를 낸다 (오타로 공통이 그대로 쓰이지 않게).
pub fn build_prompts(
    model: &str,
    label: &str,
    plan_observation_limit: i64,
    overrides: BTreeMap<String, String>,
) -> Result<ChatPrompts, AppError> {
    let mut unknown: Vec<&str> = overrides
        .keys()
        .map(|k| k.as_str())
        .filter(|k| !FIELD_NAMES.contains(k))
        .collect();
    unknown.sort_unstable();
    if !unknown.is_empty() {
        return Err(AppError::new(
            "INVALID_PROMPT_FIELD",
            format!("프롬프트 칸 이름이 아님: {}", unknown.join(", ")),
            500,
        ));
    }
    // 전체 칸표에 없으면 공통 값을 쓴다 (파이썬 `{**COMMON, **overrides}`와 같다).
    let get = |key: &str| -> Result<String, AppError> {
        if let Some(value) = overrides.get(key) {
            return Ok(value.clone());
        }
        COMMON.get(key).cloned().ok_or_else(|| {
            AppError::new(
                "INVALID_PROMPT_FIELD",
                format!("프롬프트 칸 이름이 아님: {key}"),
                500,
            )
        })
    };
    Ok(ChatPrompts {
        model: model.to_string(),
        plan: get("plan")?,
        hint: get("hint")?,
        plan_observation_limit,
        answer_head: get("answer_head")?,
        web_rule: get("web_rule")?,
        answer_tail: get("answer_tail")?,
        symptom_rule: get("symptom_rule")?,
        section_rule: get("section_rule")?,
        symptom_tail: get("symptom_tail")?,
        symptom_intro: get("symptom_intro")?,
        symptom_drug: get("symptom_drug")?,
        symptom_caution_note: get("symptom_caution_note")?,
        symptom_type_note: get("symptom_type_note")?,
        record_rule: get("record_rule")?,
        missing_food_rule: get("missing_food_rule")?,
        missing_food_alcohol: get("missing_food_alcohol")?,
        length_short: get("length_short")?,
        length_overview: get("length_overview")?,
        length_overview_one: get("length_overview_one")?,
        multi_one: get("multi_one")?,
        overview: get("overview")?,
        small_talk: get("small_talk")?,
        capability: get("capability")?,
        general_health: get("general_health")?,
        summary: get("summary")?,
        extract: get("extract")?,
        label: label.to_string(),
        no_source: get("no_source")?,
        narcotic_rule: get("narcotic_rule")?,
        length_markdown: get("length_markdown")?,
        length_whole_drug: get("length_whole_drug")?,
    })
}

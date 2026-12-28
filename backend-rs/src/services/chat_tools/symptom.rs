//! 증상으로 약 찾기 (식약처 e약은요 효능 검색 → 규칙이 약 고르기).
//!
//! Python `services/chat_tools/symptom.py`의 대응이다.

use std::collections::HashMap;

use crate::providers::drug_label::DrugLabel;
use crate::rules::symptoms::{
    ALCOHOL_TALK, CONSULT_ONLY, SYMPTOM_PICK, SymptomDrug, alcohol_quote, efficacy_quote,
    pick_drugs, symptom_evidence, symptom_observation, symptom_phrase, symptom_query_terms,
};
use crate::schemas::chat::LabelSource;

use super::base::{ToolContext, ToolResult};

/// 증상 → 식약처 e약은요 효능 검색. AI는 검색어에 증상 낱말을 적고, 약은 규칙이
/// 고른다(효능 첫 문장에 그 증상이 있는 약).
pub fn find_drugs_by_symptom(ctx: &ToolContext) -> ToolResult {
    let question = if ctx.last_question.is_empty() {
        ctx.asked()
    } else {
        ctx.last_question.clone()
    };
    let mut terms = symptom_query_terms(&ctx.search_text, &question);
    let mut consult: Vec<String> = Vec::new();
    for t in &terms {
        if let Some((_, text)) = CONSULT_ONLY.iter().find(|(term, _)| term == t) {
            consult.push(text.to_string());
        }
    }
    terms.retain(|t| !CONSULT_ONLY.iter().any(|(term, _)| term == t));
    let mut found: HashMap<String, Vec<DrugLabel>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let phrase = symptom_phrase(&ctx.search_text);
    // AI 구절은 사전 낱말을 품을 때만 쓴다.
    let use_phrase = !phrase.is_empty()
        && !terms.contains(&phrase)
        && !CONSULT_ONLY.iter().any(|(term, _)| term == &phrase)
        && (terms.is_empty() || terms.iter().any(|t| phrase.contains(t)));
    if use_phrase {
        let labels = ctx.label.find_by_efficacy(&phrase, 100);
        if !labels.is_empty() {
            order.push(phrase.clone());
            found.insert(phrase, labels);
        }
    } else {
        for term in &terms {
            // 파이썬은 `{term: label.find_by_efficacy(term) for term in terms}`로
            // 만든다 (못 찾은 낱말도 빈 목록으로 자리를 둔다).
            let labels = ctx.label.find_by_efficacy(term, 100);
            order.push(term.clone());
            found.insert(term.clone(), labels);
        }
    }
    // 아무것도 못 찾으면 결과 없음 → AI가 다음 자료를 고른다.
    if consult.is_empty() && !found.values().any(|labels| !labels.is_empty()) {
        return ToolResult::default();
    }
    let mut by_name: HashMap<String, DrugLabel> = HashMap::new();
    for labels in found.values() {
        for label in labels {
            by_name.insert(label.product_name.clone(), label.clone());
        }
    }
    let found_list: Vec<(String, Vec<SymptomDrug>)> = order
        .iter()
        .map(|term| {
            let drugs = found
                .get(term)
                .map(|labels| {
                    labels
                        .iter()
                        .map(|label| SymptomDrug {
                            name: label.product_name.clone(),
                            efficacy: label.section("효능"),
                            cautions: format!(
                                "{}\n{}",
                                label.section("주의사항"),
                                label.section("상호작용")
                            ),
                        })
                        .collect()
                })
                .unwrap_or_default();
            (term.clone(), drugs)
        })
        .collect();
    let picked = pick_drugs(&found_list, SYMPTOM_PICK);
    let labels: Vec<DrugLabel> = picked.iter().map(|d| by_name[&d.name].clone()).collect();
    // 찾은 설명서는 응답 뒤에 우리 약 데이터에 저장한다.
    ctx.found_labels
        .lock()
        .expect("잠금 오류")
        .extend(labels.clone());
    // 근거 카드: 약마다 효능 원문, 술 이야기면 음주 주의 원문도.
    let mut sources: Vec<LabelSource> = Vec::new();
    for (drug, label) in picked.iter().zip(labels.iter()) {
        sources.push(LabelSource {
            product_name: label.product_name.clone(),
            section_type: "효능".to_string(),
            source: label.source.clone(),
            url: label.url.clone(),
            quote: Some(efficacy_quote(drug)),
        });
        if ALCOHOL_TALK(&question) {
            let quote = alcohol_quote(drug);
            if !quote.is_empty() {
                sources.push(LabelSource {
                    product_name: label.product_name.clone(),
                    section_type: "주의사항".to_string(),
                    source: label.source.clone(),
                    url: label.url.clone(),
                    quote: Some(quote),
                });
            }
        }
    }
    // 근거 문구에는 약이 나온 낱말만.
    let shown: Vec<String> = {
        let with_results: Vec<String> = order
            .iter()
            .filter(|t| found.get(*t).is_some_and(|labels| !labels.is_empty()))
            .cloned()
            .collect();
        if with_results.is_empty() {
            order.clone()
        } else {
            with_results
        }
    };
    ToolResult {
        observation: symptom_observation(&shown, &picked, &question, &consult),
        label_sources: sources,
        appendix: symptom_evidence(&shown, &picked, &question, &consult),
        drug_names: Some(picked.iter().map(|d| d.name.clone()).collect()),
        ..Default::default()
    }
}

//! 증상으로 약 찾기 (C 방식 + 예전 e약은요 방식).
//!
//! Python `services/chat_tools/symptom.py`의 대응이다.
//!
//! 먼저 C 방식(2026-12-22 시험): AI가 질문을 정리(종류·찾을 낱말·제형) → 우리 약
//! 데이터의 그 항목 조각을 의미 검색 → 리랭커로 거른 위 5개. 약을 찾는 질문이
//! 아니면(음식·응급·잡담) 약을 찾지 않았다는 사실만 넘긴다.
//! C로 못 찾으면(LLM·임베딩·리랭커가 없거나, 형식이 틀리거나, 리랭커 점수가
//! 기준선 밑) 예전 방식: 식약처 e약은요 효능 검색 → 규칙이 약 고르기.

use std::collections::HashMap;

use crate::prompts::symptom_search::REWRITE;
use crate::providers::drug_label::DrugLabel;
use crate::rules::symptoms::{
    ALCOHOL_TALK, CONSULT_ONLY, SYMPTOM_PICK, SymptomDrug, _found_what, _quoted_subject,
    alcohol_quote, efficacy_quote, keyword_excerpts, pick_drugs, symptom_evidence_full,
    symptom_observation, symptom_phrase, symptom_query_terms,
};
use crate::schemas::chat::{ChatSource, LabelSource};
use crate::schemas::drugs::DrugDetail;

use super::base::{QuestionPlan, ToolContext, ToolResult, loose_rules};
use super::labels::{card_section, caution_fields};

// C 방식 설정 (scripts/rag_eval.py C와 같은 값).
fn c_section(kind: &str) -> Option<&'static str> {
    match kind {
        "symptom" => Some("효능"),
        "side_effect" => Some("부작용"),
        "caution" => Some("주의사항"),
        "interaction" => Some("상호작용"),
        _ => None,
    }
}
const C_FORM_WORDS: &[(&str, &[&str])] = &[
    (
        "바르는",
        &[
            "연고",
            "크림",
            "겔",
            "로션",
            "외용",
            "스프레이",
            "패치",
            "플라스타",
            "카타플라스마",
        ],
    ),
    ("어린이", &["어린이", "키즈", "시럽", "현탁액", "소아"]),
];
const C_POOL: usize = 60;
const C_POOL_FORM: usize = 400;
const C_RERANK: usize = 30;
const C_PICK: usize = 5;
// 증상(효능) 질문은 리랭커 위 3개만 카드로 — 약 5개를 견주는 일이 작은 모델에게
// 커서 지시를 놓고 답 한도에서 끊겼음. 부작용·주의·병용 질문은 약마다 한 줄이라 그대로 5개.
const C_CARD_PICK: usize = 3;
const C_DOC_CHARS: usize = 500; // 리랭커에 넘기는 약 하나의 글 길이
// 리랭커 1등 점수가 이보다 낮으면 맞는 약이 없다고 보고, 2등부터는 1등 점수의
// 70%(증상 질문만)배 밑이면 뺀다. 리랭커 점수는 설명서 말이면 0.6~0.9대,
// 엉뚱하면 0.01 안팎.
const C_THRESHOLD: f32 = 0.01;
const C_RELATIVE_SYMPTOM: f32 = 0.7;
// 약 종류 질문은 먼저 효능 글을 '{종류}에 쓰는 약'으로 리랭커에 보내 1등의
// 50% 밑을 뺀 뒤, 남은 약에서 그 항목을 찾는다. 두 점수를 곱한 순서로 고른다.
const C_TYPE_RELATIVE: f32 = 0.5;
// 리랭커에 보내는 질문 모양. 낱말 하나만 보내면 같은 주제의 반대 약도 가깝게 봄.
fn c_query(kind: &str, word: &str) -> String {
    match kind {
        // 부작용은 낱말 그대로 (이름에 '졸'이 든 약이 끌려와 나빠짐).
        "side_effect" => word.to_string(),
        "caution" => format!("{word}일 때 주의해야 하는 약"),
        "interaction" => format!("{word}와 함께 먹을 때 주의해야 하는 약"),
        _ => format!("{word}에 쓰는 약"),
    }
}
const C_WHERE: &str = "우리 약 데이터(식약처 설명서)";
// 질문 정리 전에 생각할 토큰 (시험값).
const C_THINK: u32 = 128;
// AI가 질문을 '응급'으로 정리하면 코드가 답 맨 앞에 붙이는 안내 (판단은 AI,
// 안내 문장은 코드).
pub const EMERGENCY_NOTE: &str =
    "지금 상황이 위급할 수 있어요. 바로 119에 전화하거나 가까운 응급실로 가세요.";
// 약을 찾는 질문이 아니라고 AI가 정했을 때 넘기는 사실 (무엇을 말할지는 AI가 정한다).
fn c_not_drug(kind: &str) -> Option<&'static str> {
    match kind {
        "food" => Some(
            "[질문 분류: 음식·생활] 약이 아니라 음식·음료·생활 습관이 괜찮은지 묻는 질문이라 약 자료는 찾지 않았음. \
            그 음식·습관이 말한 병(혈당·혈압·간·위 등)에 어떤지는 일반 건강 상식으로 답할 수 있는 질문.",
        ),
        "emergency" => {
            Some("[질문 분류: 응급] 지금 생명이 위험할 수 있는 상황으로 보여 약을 찾지 않았음.")
        }
        "none" => Some("[질문 분류: 약·건강과 관계없음] 약을 찾지 않았음."),
        // 이름을 말한 약이 무엇인지 묻는 질문 — 바로가기 없이 계획으로 가고,
        // 계획이 증상 도구를 골라도 이 사실만 준다.
        "drug" => Some(
            "[질문 분류: 약 이름 질문] 증상이 아니라 이름을 말한 약을 묻는 질문이라 증상으로는 찾지 않았음. \
            그 이름으로 우리 약 검색·식약처 약 설명서를 찾을 수 있음.",
        ),
        // 앞 답의 약끼리 비교·고르기 — 증상으로 새로 찾으면 엉뚱한 약이 근거로 붙음.
        "previous" => Some(
            "[질문 분류: 앞 답의 약 비교] 새 약은 찾지 않았음. 앞 답에서 보여 준 약을 비교하려면 \
            그 약 이름으로 설명서(부작용·주의사항 등)를 찾아 견줄 수 있음.",
        ),
        _ => None,
    }
}

/// 질문 종류(symptom·side_effect·caution·interaction·food·emergency·none).
/// C를 쓸 수 없거나 실패하면 `None`. 정리 결과는 `ctx`에 담아 두어 같은 질문에서
/// 증상 도구가 다시 묻지 않는다.
pub fn question_kind(ctx: &ToolContext) -> Option<String> {
    if ctx.llm.is_none() || ctx.embedder.is_none() || ctx.reranker.is_none() {
        return None;
    }
    _c_plan(ctx).map(|plan| plan.kind)
}

/// AI가 질문을 정리한다. 이미 정리했으면 그것을 쓰고, 지원하지 않거나 형식이
/// 틀리면 `None`.
fn _c_plan(ctx: &ToolContext) -> Option<QuestionPlan> {
    if let Some(plan) = ctx.question_plan.lock().expect("잠금 오류").clone() {
        return Some(plan);
    }
    let plan = _ask_plan(ctx);
    *ctx.question_plan.lock().expect("잠금 오류") = plan.clone();
    plan
}

fn _ask_plan(ctx: &ToolContext) -> Option<QuestionPlan> {
    let llm = ctx.llm.as_ref()?;
    let last = if ctx.last_question.is_empty() {
        ctx.asked()
    } else {
        ctx.last_question.clone()
    };
    let earlier = if ctx.question.is_empty() {
        String::new()
    } else {
        ctx.question.replace(&last, "").trim().to_string()
    };
    let content = if earlier.is_empty() {
        last
    } else {
        format!("앞 질문: {earlier}\n지금 질문: {last}")
    };
    let _ = C_THINK;
    // 지시·질문을 넘기면 종류·낱말·제형·약 종류를 돌려받는다 (형식 검사는 자리 쪽).
    llm.chat_json_think(REWRITE, &content)
}

/// 응급 문장 규칙에 걸린 질문의 결과 — AI 질문 정리 없이 같은 사실과 119 안내.
pub fn emergency_result() -> ToolResult {
    ToolResult {
        observation: c_not_drug("emergency").unwrap_or("").to_string(),
        notices: vec![EMERGENCY_NOTE.to_string()],
        ..Default::default()
    }
}

// 따옴표 + 받침에 맞춘 주격 조사 ("'졸음'이", "'피로'가").
// `rules::symptoms`에 같은 함수가 있지만 바깥에 열려 있지 않아 여기서 mirrors.
/// C 방식. `None`이면 예전 방식으로 찾는다.
fn _c_find(ctx: &ToolContext, question: &str) -> Option<ToolResult> {
    let embedder = ctx.embedder.as_ref()?;
    let reranker = ctx.reranker.as_ref()?;
    if ctx.llm.is_none() {
        return None;
    }
    let plan = _c_plan(ctx)?;
    if let Some(text) = c_not_drug(&plan.kind) {
        let notices = if plan.kind == "emergency" {
            vec![EMERGENCY_NOTE.to_string()]
        } else {
            Vec::new()
        };
        return Some(ToolResult {
            observation: text.to_string(),
            notices,
            ..Default::default()
        });
    }
    // 약 종류의 부작용을 통째로 물으면('감기약 부작용이 뭐야', 찾을 말 없음) 그
    // 종류에 맞는 약을 효능으로 찾아 증상 질문처럼 카드로 넘긴다. 약 종류의 주의
    // 질문('임신 중인데 진통제 먹어도 돼?')도 같은 길.
    let type_only = !plan.drug_type.is_empty()
        && ((plan.kind == "side_effect" && plan.keywords.is_empty()) || plan.kind == "caution");
    if plan.keywords.is_empty() && !type_only {
        return None;
    }
    let as_cards = plan.kind == "symptom" || type_only;
    let rank_kind = if as_cards {
        "symptom"
    } else {
        plan.kind.as_str()
    };
    let section = if type_only {
        "효능"
    } else {
        c_section(&plan.kind)?
    };
    // 약 종류를 말했으면('콧물약 먹으면 졸려?') 효능에 그 낱말이 적힌 약 중에서만
    // 찾는다. 증상 질문은 찾을 말이 곧 효능이라 안 씀. 끝의 '약·제'는 뗀다.
    let type_words: Vec<String> = if plan.kind == "symptom" {
        Vec::new()
    } else {
        plan.drug_type
            .split([',', ' ', '·', '/'])
            .map(_strip_yakje)
            .filter(|w| w.chars().count() >= 2)
            .collect()
    };
    let word = if type_only {
        if type_words.is_empty() {
            plan.drug_type.clone()
        } else {
            type_words.join(" ")
        }
    } else {
        plan.keywords.clone()
    };
    let vector = embedder.embed(&word)?;
    // 증상에 먹을 약을 소개할 때는 일반의약품만 — 효능에 '구역·구토'가 적힌
    // 정신과 약·항암제가 나옴. 약 종류를 물을 때도 일반의약품만. 제품을 말하지
    // 않은 부작용·주의·병용 질문만 모든 약.
    let otc_only = plan.kind == "symptom" || !type_words.is_empty();
    let limit = if plan.form.is_empty() {
        C_POOL
    } else {
        C_POOL_FORM
    };
    let hits = {
        let _guard = ctx.db_lock.lock().expect("잠금 오류");
        ctx.retriever
            .search_section(&vector, section, limit, otc_only, &type_words)
    };
    let mut hits = if let Some(forms) = C_FORM_WORDS.iter().find(|(f, _)| *f == plan.form) {
        let narrowed: Vec<_> = hits
            .iter()
            .filter(|h| forms.1.iter().any(|w| h.product_name.contains(w)))
            .cloned()
            .collect();
        if narrowed.is_empty() { hits } else { narrowed }
    } else {
        hits
    };
    hits.truncate(C_RERANK);
    if hits.is_empty() && !type_words.is_empty() {
        // 그 종류의 약은 있는데 그 항목이 맞는 약이 없음 — 다른 약으로 채우지
        // 않고 사실만 넘긴다 (말은 AI가).
        let what = if type_only {
            String::new()
        } else {
            format!("{section}에 '{}'와(과) 맞는 ", plan.keywords)
        };
        return Some(ToolResult::new(format!(
            "[찾은 결과] 우리 약 데이터의 일반의약품에서 효능에 '{}'이(가) 적힌 약 중 {}약을 찾지 못했음.",
            plan.drug_type, what
        )));
    }
    let mut type_scores: HashMap<i64, f32> = HashMap::new();
    let mut hits = hits;
    if !type_words.is_empty() && !type_only && !hits.is_empty() {
        let (kept, scores) = _type_filter(ctx, &plan.drug_type, &hits)?;
        hits = kept;
        type_scores = scores;
    }
    if hits.is_empty() {
        return None;
    }
    let docs: Vec<String> = hits
        .iter()
        .map(|h| {
            format!(
                "{} · {section}: {}",
                h.product_name,
                _head_chars(&h.snippet, C_DOC_CHARS)
            )
        })
        .collect();
    let scores = reranker.rerank(&c_query(rank_kind, &word), &docs)?;
    // 약 종류 질문이면 '그 종류다운 정도 × 그 항목이 맞는 정도'로 순서를 정한다
    // (기준 검사는 항목 점수 그대로).
    let mut ranked: Vec<(usize, f32)> = scores
        .iter()
        .enumerate()
        .take(hits.len())
        .map(|(i, s)| {
            (
                i,
                s * type_scores.get(&hits[i].drug_id).copied().unwrap_or(1.0),
            )
        })
        .collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    ranked.truncate(C_PICK);
    if ranked.is_empty() {
        return None;
    }
    let best = ranked.iter().map(|(_, s)| *s).fold(0.0f32, f32::max);
    if best < C_THRESHOLD {
        return None;
    }
    let floor = C_THRESHOLD.max(
        best * if rank_kind == "symptom" {
            C_RELATIVE_SYMPTOM
        } else {
            0.0
        },
    );
    let mut picked: Vec<usize> = ranked
        .iter()
        .filter(|(_, s)| *s >= floor)
        .map(|(i, _)| *i)
        .collect();
    if as_cards {
        picked.truncate(C_CARD_PICK);
    }
    let mut details: HashMap<i64, Option<DrugDetail>> = HashMap::new();
    {
        let _guard = ctx.db_lock.lock().expect("잠금 오류");
        let repo = ctx.drug_repo();
        for &i in &picked {
            let id = hits[i].drug_id;
            details.insert(id, repo.as_ref().and_then(|r| r.get_drug(id)));
        }
    }
    if as_cards {
        _fill_ingredients(ctx, &mut details);
    }

    let cautions = |drug_id: i64| -> String {
        details
            .get(&drug_id)
            .and_then(|d| d.as_ref())
            .map(|d| {
                d.sections
                    .iter()
                    .filter(|s| s.section_type == "주의사항" || s.section_type == "상호작용")
                    .map(|s| s.body.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    };
    let drugs: Vec<SymptomDrug> = picked
        .iter()
        .map(|&i| {
            let h = &hits[i];
            SymptomDrug {
                name: h.product_name.clone(),
                efficacy: h.snippet.clone(),
                cautions: cautions(h.drug_id),
            }
        })
        .collect();
    let terms = vec![word.clone()];
    let among = if !type_words.is_empty() && !type_only {
        format!("효능에 '{}'이(가) 적힌 일반의약품의 ", plan.drug_type)
    } else {
        String::new()
    };
    let basis = if type_only {
        format!(
            "**고른 기준** 약 종류 '{word}'에 쓰는 일반의약품을 우리 약 데이터의 효능 글로 찾아 리랭커로 골랐어요. \
            부작용은 제품마다 달라 예로 보여 드려요. 근거 카드를 누르면 약 정보를 볼 수 있어요."
        )
    } else {
        format!(
            "**고른 기준** AI가 질문을 '{word}'(으)로 정리하고, 우리 약 데이터에서 {among}{section} 글 중 \
            그 말과 가장 잘 맞는 약을 리랭커로 골랐어요. 근거 카드를 누르면 약 정보를 볼 수 있어요."
        )
    };
    let sources: Vec<ChatSource> = picked
        .iter()
        .map(|&i| {
            let h = &hits[i];
            ChatSource {
                drug_id: h.drug_id,
                kind: h.kind.clone(),
                product_name: h.product_name.clone(),
                section_type: section.to_string(),
                source: h.source.clone(),
            }
        })
        .collect();
    let (observation, cards) = if as_cards {
        let shown = _quoted_subject(&terms.join("·"));
        let header = _found_what(C_WHERE, "효능", &terms, &shown, "맞는");
        let cards = _cards(_c_card_drugs(&hits, &picked, &details));
        let observation = _card_observation(&header, cards.len(), &cards, &drugs, question, &[]);
        (observation, cards)
    } else {
        (
            _keyword_observation(&plan, section, &hits, &picked, &details),
            Vec::new(),
        )
    };
    Some(ToolResult {
        observation,
        sources,
        appendix: symptom_evidence_full(
            &terms,
            &drugs,
            question,
            &[],
            C_WHERE,
            section,
            &basis,
            "맞는",
            false,
            false,
        ),
        drug_names: Some(drugs.iter().map(|d| d.name.clone()).collect()),
        symptom_section: if as_cards {
            String::new()
        } else {
            section.to_string()
        },
        // 부작용·주의·병용 질문은 카드가 없음 (약마다 따로 쓰지 않음).
        symptom_cards: _one_card_each(&cards, &drugs, question),
        symptom_focus: if type_only {
            format!("{}:{word}", plan.kind)
        } else {
            String::new()
        },
        ..Default::default()
    })
}

/// 앞에서 두 글자 이상이면 끝의 '약·제'를 뗀다 ('진통제' → '진통' — 효능 글에
/// 그 글자가 거의 없음).
fn _strip_yakje(word: &str) -> String {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() >= 3 && matches!(chars.last(), Some('약' | '제')) {
        chars[..chars.len() - 1].iter().collect()
    } else {
        word.to_string()
    }
}

/// 앞 `n`자만 (리랭커에 넘기는 글 길이).
fn _head_chars(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// 약 종류 질문: 효능 글이 '{종류}에 쓰는 약'과 1등의 절반 이상 맞는 약만
/// 남기고, 그 점수(약 번호별)도 준다.
fn _type_filter(
    ctx: &ToolContext,
    drug_type: &str,
    hits: &[crate::schemas::search::SearchHit],
) -> Option<(Vec<crate::schemas::search::SearchHit>, HashMap<i64, f32>)> {
    let reranker = ctx.reranker.as_ref()?;
    let bodies: Vec<String> = {
        let _guard = ctx.db_lock.lock().expect("잠금 오류");
        let repo = ctx.drug_repo();
        hits.iter()
            .map(|h| {
                repo.as_ref()
                    .and_then(|r| r.get_drug(h.drug_id))
                    .map(|d| {
                        d.sections
                            .iter()
                            .filter(|s| s.section_type == "효능")
                            .map(|s| s.body.as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default()
            })
            .collect()
    };
    let docs: Vec<String> = hits
        .iter()
        .zip(bodies.iter())
        .map(|(h, body)| {
            format!(
                "{} · 효능: {}",
                h.product_name,
                _head_chars(body, C_DOC_CHARS)
            )
        })
        .collect();
    let scores = reranker.rerank(&c_query("symptom", drug_type), &docs)?;
    let max = scores.iter().copied().fold(0.0f32, f32::max);
    let floor = C_THRESHOLD.max(max * C_TYPE_RELATIVE);
    let mut kept: Vec<crate::schemas::search::SearchHit> = Vec::new();
    let mut type_scores: HashMap<i64, f32> = HashMap::new();
    for (h, s) in hits.iter().zip(scores.iter()) {
        if *s >= floor {
            kept.push(h.clone());
            type_scores.insert(h.drug_id, *s);
        }
    }
    Some((kept, type_scores))
}

/// 부작용·주의사항·상호작용 질문: 약마다 그 항목 글 전체가 아니라 찾을 말이
/// 적힌 곳만 원문으로 넘긴다. 적혀 있지 않으면 그 사실만 (리랭커가 비슷한
/// 글로 골랐을 뿐). 어느 약이 해당되는지 말하는 건 AI.
fn _keyword_observation(
    plan: &QuestionPlan,
    section: &str,
    hits: &[crate::schemas::search::SearchHit],
    picked: &[usize],
    details: &HashMap<i64, Option<DrugDetail>>,
) -> String {
    let mut lines = vec![format!(
        "[찾은 결과] {C_WHERE}의 {section} 글이 '{}'와(과) 가까운 약 {}개 (약마다 그 말이 적힌 곳만 원문으로 옮김):",
        plan.keywords,
        picked.len()
    )];
    for &i in picked {
        let h = &hits[i];
        let text = details
            .get(&h.drug_id)
            .and_then(|d| d.as_ref())
            .map(|d| {
                d.sections
                    .iter()
                    .filter(|s| s.section_type == section)
                    .map(|s| s.body.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_else(|| h.snippet.clone());
        let found = keyword_excerpts(&text, &plan.keywords, 30, 2);
        if found.is_empty() {
            lines.push(format!(
                "- {}: {section} 글에 '{}' 낱말은 없음",
                h.product_name, plan.keywords
            ));
        } else {
            lines.push(format!(
                "- {}: {section}에 적혀 있음 — {}",
                h.product_name,
                found
                    .iter()
                    .map(|x| format!("\"{x}\""))
                    .collect::<Vec<_>>()
                    .join(" / ")
            ));
        }
    }
    lines.join("\n")
}

// 증상 질문 카드: 약마다 넘기는 항목과 한 항목 길이 — 보관법·상호작용은 넣지 않음.
const CARD_SECTIONS: &[&str] = &["사용법", "부작용", "주의사항"];

/// 카드에 넣을 약 하나: 이름·성분·항목 글·효능이 없을 때 쓸 글.
struct _CardDrug {
    name: String,
    ingredients: Vec<String>,
    sections: HashMap<String, String>,
    efficacy_fallback: String,
}

impl _CardDrug {
    fn section_of(&self, section: &str) -> String {
        self.sections.get(section).cloned().unwrap_or_default()
    }
}

/// 약 한 장의 칸: 성분(못 찾았으면 그렇다고 — AI가 성분을 짐작하지 않게)·
/// 효능(통째로)·사용법·부작용·주의사항.
fn _card_fields(drug: &_CardDrug) -> Vec<(String, String)> {
    let efficacy = drug.section_of("효능");
    let efficacy = {
        let e = efficacy.trim();
        if e.is_empty() {
            drug.efficacy_fallback.trim().to_string()
        } else {
            e.to_string()
        }
    };
    let mut fields = vec![
        (
            "성분".to_string(),
            if drug.ingredients.is_empty() {
                "설명서에서 확인하지 못함".to_string()
            } else {
                drug.ingredients.join(", ")
            },
        ),
        ("효능".to_string(), efficacy),
    ];
    for section in CARD_SECTIONS {
        let body = drug.section_of(section);
        if body.trim().is_empty() {
            continue;
        }
        if *section == "주의사항" {
            for (label, text) in caution_fields(&body) {
                fields.push((label, text));
            }
        } else {
            fields.push((section.to_string(), card_section(&body)));
        }
    }
    fields
}

/// 약마다 카드 한 장. 효능이 같은 약도 묶지 않는다 — 묶은 줄에서 약마다 다른
/// 주의를 섞어 말했음. 무엇을 말할지는 AI.
fn _cards(drugs: Vec<_CardDrug>) -> Vec<Vec<String>> {
    drugs
        .into_iter()
        .map(|d| {
            std::iter::once(format!("[{}]", d.name))
                .chain(
                    _card_fields(&d)
                        .into_iter()
                        .map(|(label, text)| format!("- {label}: {text}")),
                )
                .collect()
        })
        .collect()
}

/// 증상(효능) 질문: 약마다 성분·효능·사용법·부작용·주의사항을 한 장으로 넘긴다
/// (C 방식·예전 방식 공통). 무엇을 골라 말할지는 AI가 정한다.
fn _card_observation(
    header: &str,
    drugs_in_cards: usize,
    cards: &[Vec<String>],
    drugs: &[SymptomDrug],
    question: &str,
    consult: &[String],
) -> String {
    let mut lines = vec![format!("{header} {drugs_in_cards}개 (약마다 설명서 요점):")];
    for card in cards {
        lines.extend(card.iter().cloned());
    }
    if ALCOHOL_TALK(question) {
        for drug in drugs {
            let quote = alcohol_quote(drug);
            if !quote.is_empty() {
                lines.push(format!("- {} 설명서의 음주 주의: {quote}", drug.name));
            }
        }
    }
    lines.extend(consult.iter().cloned());
    lines.join("\n")
}

/// 답을 약마다 따로 쓸 때 줄 카드: (약 이름, 그 약 카드 글). 술 이야기면 그 약의
/// 음주 주의 원문도 그 카드에.
fn _one_card_each(
    cards: &[Vec<String>],
    drugs: &[SymptomDrug],
    question: &str,
) -> Vec<(String, String)> {
    cards
        .iter()
        .zip(drugs.iter())
        .map(|(card, drug)| {
            let mut lines: Vec<String> = card.iter().skip(1).cloned().collect();
            if ALCOHOL_TALK(question) {
                let quote = alcohol_quote(drug);
                if !quote.is_empty() {
                    lines.push(format!("- 설명서의 음주 주의: {quote}"));
                }
            }
            (drug.name.clone(), lines.join("\n"))
        })
        .collect()
}

fn _c_card_drugs(
    hits: &[crate::schemas::search::SearchHit],
    picked: &[usize],
    details: &HashMap<i64, Option<DrugDetail>>,
) -> Vec<_CardDrug> {
    picked
        .iter()
        .map(|&i| {
            let h = &hits[i];
            match details.get(&h.drug_id).and_then(|d| d.as_ref()) {
                None => _CardDrug {
                    name: h.product_name.clone(),
                    ingredients: Vec::new(),
                    sections: HashMap::new(),
                    efficacy_fallback: h.snippet.clone(),
                },
                Some(d) => {
                    let mut sections: HashMap<String, String> = HashMap::new();
                    for s in &d.sections {
                        sections
                            .entry(s.section_type.clone())
                            .and_modify(|body| {
                                body.push('\n');
                                body.push_str(&s.body);
                            })
                            .or_insert_with(|| s.body.clone());
                    }
                    _CardDrug {
                        name: h.product_name.clone(),
                        ingredients: d.ingredients.clone(),
                        sections,
                        efficacy_fallback: h.snippet.clone(),
                    }
                }
            }
        })
        .collect()
}

/// C 방식 카드에 넣을 약 중 성분이 빈 약만 식약처에서 받아 채우고 DB에 저장한다.
/// 늦거나 실패한 약은 카드에 '확인하지 못함'으로 쓴다.
fn _fill_ingredients(ctx: &ToolContext, details: &mut HashMap<i64, Option<DrugDetail>>) {
    let mut codes: Vec<String> = details
        .values()
        .filter_map(|d| d.as_ref())
        .filter(|d| d.ingredients.is_empty() && d.kind == "human")
        .filter_map(|d| d.item_code.clone())
        .filter(|c| !c.is_empty())
        .collect();
    codes.sort();
    codes.dedup();
    if codes.is_empty() {
        return;
    }
    let mut found: HashMap<String, Vec<String>> = HashMap::new();
    for code in &codes {
        if let Some(names) = ctx.label.ingredients_of(code) {
            if !names.is_empty() {
                found.insert(code.clone(), names);
            }
        }
    }
    let repo = ctx.drug_repo();
    for detail in details.values_mut().filter_map(|d| d.as_mut()) {
        if !detail.ingredients.is_empty() {
            continue;
        }
        let code = match detail.item_code.clone() {
            Some(code) => code,
            None => continue,
        };
        let names = match found.get(&code) {
            Some(names) => names.clone(),
            None => continue,
        };
        detail.ingredients = names.clone();
        if let Some(save) = &ctx.save_ingredients {
            save(code, names);
        } else if let Some(repo) = &repo {
            let _guard = ctx.db_lock.lock().expect("잠금 오류");
            repo.set_ingredients(detail.id, names);
        }
    }
}

/// 예전 방식(e약은요 효능 검색)으로 찾은 설명서의 빈 성분을 채운다.
/// 응답 뒤 DB에 저장할 때 성분도 함께 들어간다.
fn _fill_label_ingredients(ctx: &ToolContext, labels: Vec<DrugLabel>) -> Vec<DrugLabel> {
    let mut out = labels;
    for label in out.iter_mut() {
        if label.ingredients.is_empty() && !label.item_code.is_empty() {
            if let Some(names) = ctx.label.ingredients_of(&label.item_code) {
                if !names.is_empty() {
                    label.ingredients = names;
                }
            }
        }
    }
    out
}

// 내 약에서 찾을 때 볼 항목: 졸음 같은 부작용은 주의사항('운전 금지')에도 적혀 있다.
const _MY_DRUGS_LIMIT: usize = 20;

/// 내 약·내 기록에 나온 약마다 설명서에 찾을 말이 적혀 있는지 원문 그대로
/// (어느 약이 해당되는지 말하는 건 AI).
fn _my_drugs_check(ctx: &ToolContext) -> ToolResult {
    let plan = _c_plan(ctx);
    let keywords = plan
        .as_ref()
        .map(|p| p.keywords.clone())
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| {
            let phrase = symptom_phrase(&ctx.search_text);
            if phrase.is_empty() {
                ctx.search_text.clone()
            } else {
                phrase
            }
        });
    let sections: &[&str] = match plan.as_ref().map(|p| p.kind.as_str()) {
        Some("side_effect") => &["부작용", "주의사항"],
        Some("caution") => &["주의사항"],
        Some("interaction") => &["상호작용", "주의사항"],
        _ => &["부작용", "주의사항"],
    };
    let items: Vec<(String, Option<i64>)> = ctx
        .my_drugs
        .lock()
        .expect("잠금 오류")
        .iter()
        .take(_MY_DRUGS_LIMIT)
        .cloned()
        .collect();
    if items.is_empty() {
        return ToolResult::new("[내 약에서 찾음] 내 약·내 기록에 확인할 약이 없음.");
    }
    let where_ = sections.join("·");
    let mut lines = vec![format!(
        "[내 약에서 찾음] 위 '내 약·내 기록'에 나온 약의 설명서({where_})에서만 '{keywords}'을(를) 찾았음 — 다른 약은 찾지 않았음."
    )];
    let repo = ctx.drug_repo();
    let mut found = 0usize;
    let mut missing: Vec<String> = Vec::new();
    for (name, drug_id) in &items {
        let texts: Vec<String> = drug_id
            .and_then(|id| {
                let _guard = ctx.db_lock.lock().expect("잠금 오류");
                repo.as_ref().and_then(|r| r.get_drug(id))
            })
            .map(|detail| {
                detail
                    .sections
                    .iter()
                    .filter(|s| sections.contains(&s.section_type.as_str()))
                    .map(|s| s.body.clone())
                    .collect()
            })
            .unwrap_or_default();
        if texts.is_empty() {
            missing.push(name.clone());
            continue;
        }
        let hits = if keywords.is_empty() {
            Vec::new()
        } else {
            keyword_excerpts(&texts.join("\n"), &keywords, 30, 2)
        };
        if hits.is_empty() {
            lines.push(format!(
                "- {name}: {where_}에 '{keywords}' 낱말은 없음 (같은 뜻을 다른 말로 적었을 수는 있음)"
            ));
        } else {
            found += 1;
            lines.push(format!(
                "- {name}: 적혀 있음 — {}",
                hits.iter()
                    .map(|x| format!("\"{x}\""))
                    .collect::<Vec<_>>()
                    .join(" / ")
            ));
        }
    }
    if !missing.is_empty() {
        lines.push(format!(
            "- 우리 약 데이터에 설명서가 없어 확인하지 못한 약: {}",
            missing.join(", ")
        ));
    }
    let _ = found;
    ToolResult::new(lines.join("\n"))
}

/// 증상 → 약 찾기. 이번 질문에서 내 약을 봤으면 내 약 설명서에서만 찾고,
/// C 방식으로 찾고, 안 되면 예전 방식(식약처 e약은요 효능 검색 → 규칙이 약 고르기).
pub fn find_drugs_by_symptom(ctx: &ToolContext) -> ToolResult {
    let question = if ctx.last_question.is_empty() {
        ctx.asked()
    } else {
        ctx.last_question.clone()
    };
    if !ctx.my_drugs.lock().expect("잠금 오류").is_empty() {
        // 이번 질문에서 내 약을 봤으면 우리 약 데이터 전체가 아니라 내 약
        // 설명서에서만 찾는다.
        return _my_drugs_check(ctx);
    }
    if let Some(result) = _c_find(ctx, &question) {
        return result;
    }
    let plan = ctx.question_plan.lock().expect("잠금 오류").clone();
    if let Some(plan) = &plan {
        if matches!(
            plan.kind.as_str(),
            "side_effect" | "caution" | "interaction"
        ) && !plan.drug_type.is_empty()
        {
            // 약 종류 질문인데 C가 못 찾음 — 예전 방식(e약은요 효능 검색)은
            // 증상 질문용이라 증상 답이 되어 버린다. 사실만 넘긴다.
            return ToolResult::new(format!(
                "[찾은 결과] 우리 약 데이터에서 '{}'에 쓰는 약 중 질문에 맞는 약을 찾지 못했음.",
                plan.drug_type
            ));
        }
    }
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
            // 못 찾은 낱말도 빈 목록으로 자리를 둔다.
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
    let picked = pick_drugs(
        &found_list,
        if loose_rules() {
            C_CARD_PICK
        } else {
            SYMPTOM_PICK
        },
    );
    let mut labels: Vec<DrugLabel> = picked.iter().map(|d| by_name[&d.name].clone()).collect();
    if loose_rules() {
        // 정식 방식: C 방식과 같은 카드로 넘기려고 빈 성분을 식약처에서 채운다.
        labels = _fill_label_ingredients(ctx, labels);
    }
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
    let (observation, one_each) = if loose_rules() && !picked.is_empty() {
        let header = _found_what(
            "식약처 e약은요",
            "효능",
            &shown,
            &_quoted_subject(&shown.join("·")),
            "적힌",
        );
        let cards = _cards(
            labels
                .iter()
                .map(|label| _CardDrug {
                    name: label.product_name.clone(),
                    ingredients: label.ingredients.clone(),
                    sections: {
                        let mut map: HashMap<String, String> = HashMap::new();
                        for s in &label.sections {
                            map.entry(s.section_type.clone())
                                .and_modify(|body: &mut String| {
                                    body.push('\n');
                                    body.push_str(&s.body);
                                })
                                .or_insert_with(|| s.body.clone());
                        }
                        map
                    },
                    efficacy_fallback: String::new(),
                })
                .collect(),
        );
        let one_each = if consult.is_empty() {
            _one_card_each(&cards, &picked, &question)
        } else {
            Vec::new()
        };
        (
            _card_observation(&header, labels.len(), &cards, &picked, &question, &consult),
            one_each,
        )
    } else {
        (
            symptom_observation(&shown, &picked, &question, &consult),
            Vec::new(),
        )
    };
    ToolResult {
        observation,
        label_sources: sources,
        appendix: symptom_evidence_full(
            &shown,
            &picked,
            &question,
            &consult,
            "식약처 e약은요",
            "효능",
            "",
            "적힌",
            !loose_rules(),
            !loose_rules(),
        ),
        drug_names: Some(picked.iter().map(|d| d.name.clone()).collect()),
        symptom_cards: one_each,
        ..Default::default()
    }
}

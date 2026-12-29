//! 병용 확인: 실제 DUR 병용금기 + mock 예시 규칙.
//!
//! Python `services/chat_tools/interactions.py`의 대응이다.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::providers::web_search::keywords;
use crate::rules::chat_guard::interactions::interaction_warning;
use crate::rules::interaction_rules::{
    ContraindicationHit, DuplicateHit, MedItem, find_contraindications, find_efficacy_duplicates,
    taboo_matches,
};
use crate::schemas::drugs::DrugDetail;

use super::base::{ComboTaboo, ToolContext, ToolResult};
use super::our_drugs::_find_drugs;

// "내 약", "내가 먹는" 처럼 사용자 자신의 약을 가리키는 말.
pub static _MY_MEDS_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("내\\s*약|내가\\s*(먹는|먹고|복용)|복용\\s*중").expect("고정 정규식")
});

/// 우리 데이터의 약이 질문 낱말(약 이름·성분 이름)과 맞으면 부를 이름. 성분으로
/// 맞았으면 질문 낱말 ('와파린').
pub fn _named(drug: &DrugDetail, words: &[String]) -> Option<String> {
    for w in words {
        if drug.product_name.contains(w) {
            return Some(drug.product_name.clone());
        }
        if drug.ingredients.iter().any(|i| i == w) {
            return Some(w.clone());
        }
    }
    None
}

/// 내 복약 목록의 약 중 약 정보가 있는 것 (로그인했을 때만).
///
/// 내 약의 `drug_id`는 우리 약 데이터 번호로 등록한다. 가져온 약(심평원)은
/// `drug_id`가 없어 빠진다.
pub fn _my_drugs(ctx: &ToolContext) -> Vec<DrugDetail> {
    if ctx.user_id.is_empty() {
        return Vec::new();
    }
    let meds = ctx.my_meds.list(&ctx.user_id);
    let repo = ctx.drug_repo();
    meds.iter()
        .filter_map(|m| m.drug_id)
        .filter_map(|id| repo.as_ref().and_then(|r| r.get_drug(id)))
        .collect()
}

// 병용금기 사유는 길 수 있어 근거에는 앞부분만.
pub const _TABOO_REASON_MAX: usize = 120;
// 약 하나만 물었을 때 근거로 넘길 병용금기 성분 수.
pub const _TABOO_LIST_MAX: usize = 8;

pub fn _squash(text: &str) -> String {
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new("\\s+").expect("고정 정규식"));
    SPACES.replace_all(text, "").to_string()
}

/// 병용금기 상대 성분·제품이 이 약(이름·성분)과 같은지 (조합 경고와 같은 규칙).
pub fn _taboo_matches(taboo: &ComboTaboo, item: &MedItem) -> bool {
    taboo_matches(taboo, &item.name, &item.ingredients)
}

/// 질문의 약 하나의 실제 DUR 병용금기 (사람 약·품목기준코드가 있을 때만). 조회
/// 실패는 빈 목록 (mock 규칙·설명서로 넘어간다).
pub fn _real_taboos(ctx: &ToolContext, drug: &DrugDetail) -> Vec<ComboTaboo> {
    let combo = match &ctx.combo_taboos {
        Some(c) => c,
        None => return Vec::new(),
    };
    if drug.kind != "human" {
        return Vec::new();
    }
    let code = drug.item_code.as_deref().unwrap_or("");
    if code.is_empty() {
        return Vec::new();
    }
    // 조회 실패는 빈 목록 (mock 규칙·설명서로 넘어간다).
    combo(drug.id, code)
        .map(|(items, _total, _truncated)| items)
        .unwrap_or_default()
}

pub type TabooHits = (
    Vec<(String, MedItem, ComboTaboo)>,
    HashMap<String, Vec<ComboTaboo>>,
);

/// 실제 DUR 병용금기에서 (질문의 약 이름, 상대 약, 금기) 짝을 찾는다. 상대는
/// 다른 약(질문·내 약) 또는 질문 낱말.
///
/// 돌려주는 두 번째 값: 약마다 병용금기 전체 (약 하나만 물었을 때 목록으로
/// 넘긴다).
pub fn _taboo_hits(
    ctx: &ToolContext,
    asked: &[(String, DrugDetail)],
    others: &[MedItem],
    words: &[String],
) -> TabooHits {
    let mut hits: Vec<(String, MedItem, ComboTaboo)> = Vec::new();
    let mut taboos_by_name: HashMap<String, Vec<ComboTaboo>> = HashMap::new();
    for (name, drug) in asked {
        let taboos = _real_taboos(ctx, drug);
        if taboos.is_empty() {
            continue;
        }
        taboos_by_name.insert(name.clone(), taboos.clone());
        let own: HashSet<String> = [name, &drug.product_name]
            .into_iter()
            .chain(drug.ingredients.iter())
            .map(|x| _squash(x))
            .collect();
        let mut partners: Vec<MedItem> = others
            .iter()
            .filter(|o| o.name != *name && o.name != drug.product_name)
            .cloned()
            .collect();
        // 우리 데이터에 없는 낱말도 상대가 될 수 있다.
        let covered: HashSet<String> = partners
            .iter()
            .flat_map(|o| [&o.name].into_iter().chain(o.ingredients.iter()))
            .map(|x| _squash(x))
            .collect();
        for w in words {
            if w.chars().count() >= 2
                && !own.contains(&_squash(w))
                && !covered.iter().any(|c| c.contains(&_squash(w)))
                && !own.iter().any(|c| c.contains(&_squash(w)))
            {
                partners.push(MedItem {
                    name: w.clone(),
                    ingredients: vec![w.clone()],
                    efficacy_group: None,
                });
            }
        }
        for partner in &partners {
            for taboo in &taboos {
                if _taboo_matches(taboo, partner) {
                    hits.push((name.clone(), partner.clone(), taboo.clone()));
                    break;
                }
            }
        }
    }
    (hits, taboos_by_name)
}

/// 약 하나만 물었을 때: 함께 쓰면 안 되는 성분 목록 (식약처 DUR).
pub fn _taboo_list(name: &str, taboos: &[ComboTaboo]) -> String {
    let mut lines = vec![format!(
        "[식약처 DUR 병용금기] {name} — 함께 쓰면 안 되는 성분 {}개",
        taboos.len()
    )];
    for t in taboos.iter().take(_TABOO_LIST_MAX) {
        let reason: String = t.reason.trim().chars().take(_TABOO_REASON_MAX).collect();
        lines.push(format!("- {}: {reason}", t.ingredient));
    }
    if taboos.len() > _TABOO_LIST_MAX {
        lines.push(format!(
            "- 그 밖에 {}개 성분이 더 있습니다.",
            taboos.len() - _TABOO_LIST_MAX
        ));
    }
    lines.push("- 이 목록에 없다고 함께 먹어도 안전하다는 뜻은 아닙니다.".to_string());
    lines.join("\n")
}

/// 내 약 + 질문에 나온 약을 DUR 규칙으로 확인한다. 판정은 규칙이 한다.
///
/// 질문의 약에 대한 경고를 못 찾으면 '경고 없음'으로 답하지 않고 빈 결과를 돌려
/// 식약처 설명서의 상호작용으로 넘어간다.
pub fn check_interactions(ctx: &ToolContext) -> ToolResult {
    let words = keywords(&ctx.asked(), 5);
    let mine = _MY_MEDS_WORDS.is_match(&ctx.asked());
    // mock 예시 규칙은 약 데이터가 mock일 때만 (실제 데이터에 예시 경고가 섞이지
    // 않게).
    let rules = match &ctx.client {
        Some(c) => c.get_dur_rules(),
        None => Vec::new(),
    };
    // 질문에 나온 약: 우리 데이터에서 이름·성분이 질문 낱말과 맞는 것만 (벡터
    // 검색은 관련 없는 약도 돌려준다).
    let mut asked: Vec<DrugDetail> = Vec::new();
    let mut asked_named: Vec<(String, DrugDetail)> = Vec::new();
    let mut seen_words: HashSet<Option<String>> = HashSet::new();
    let mut asked_items: Vec<MedItem> = Vec::new();
    for drug in _find_drugs(ctx, true) {
        let name = _named(&drug, &words);
        // 질문의 같은 낱말에 걸린 약은 하나만 쓴다. 함량만 다른 여러 제품이
        // 서로 비교 대상이 되지 않게 한다.
        let word = words
            .iter()
            .find(|w| drug.product_name.contains(*w) || drug.ingredients.iter().any(|i| i == *w))
            .cloned();
        if seen_words.contains(&word) {
            continue;
        }
        seen_words.insert(word.clone());
        if name.is_some() && !asked.iter().any(|d| d.id == drug.id) {
            // 병용금기 경고는 사용자가 부른 이름으로.
            asked_named.push((
                word.clone().or(name.clone()).unwrap_or_default(),
                drug.clone(),
            ));
            asked.push(drug.clone());
            asked_items.push(MedItem {
                name: name.unwrap_or_default(),
                ingredients: drug.ingredients.clone(),
                efficacy_group: drug.efficacy_group.clone(),
            });
        }
    }
    // 우리 데이터에 없는 낱말이 규칙의 성분 이름이면 그 성분으로 본다 (DUR 규칙은
    // 성분 기준).
    let covered: HashSet<&str> = asked
        .iter()
        .flat_map(|d| [&d.product_name].into_iter().chain(d.ingredients.iter()))
        .map(|s| s.as_str())
        .collect();
    let rule_ingredients: HashSet<&str> = rules
        .iter()
        .filter(|r| r.rule_type == "병용금기")
        .flat_map(|r| [&r.ingredient_a, &r.ingredient_b])
        .map(|s| s.as_str())
        .collect();
    for w in &words {
        if rule_ingredients.contains(w.as_str()) && !covered.iter().any(|c| c.contains(w.as_str()))
        {
            asked_items.push(MedItem {
                name: w.clone(),
                ingredients: vec![w.clone()],
                efficacy_group: None,
            });
        }
    }
    // 질문의 약을 하나도 못 알아보면 내 약끼리만 비교한 결과로 답하지 않는다.
    if asked_items.is_empty() && !mine {
        return ToolResult::default();
    }

    // 내 약은 '내 약'을 물었을 때만 섞는다.
    let my_drugs = if mine { _my_drugs(ctx) } else { Vec::new() };
    let mut items = asked_items.clone();
    let names: HashSet<String> = items.iter().map(|i| i.name.clone()).collect();
    for d in &my_drugs {
        if names.contains(&d.product_name) {
            continue;
        }
        let my_ings: HashSet<&str> = d.ingredients.iter().map(|s| s.as_str()).collect();
        if items
            .iter()
            .flat_map(|i| i.ingredients.iter())
            .any(|ing| my_ings.contains(ing.as_str()))
        {
            continue;
        }
        items.push(MedItem {
            name: d.product_name.clone(),
            ingredients: d.ingredients.clone(),
            efficacy_group: d.efficacy_group.clone(),
        });
    }
    // 실제 DUR 병용금기 (식약처).
    let (real_hits, taboos_by_name) = _taboo_hits(ctx, &asked_named, &items, &words);
    // 부른 이름('자렐토')도 제품명·성분으로 알아보게 한다.
    let mut called: HashMap<String, Vec<String>> = HashMap::new();
    for (n, d) in &asked_named {
        called.insert(
            n.clone(),
            [&d.product_name]
                .into_iter()
                .chain(d.ingredients.iter())
                .cloned()
                .collect(),
        );
    }
    let item_names: HashSet<String> = items.iter().map(|i| i.name.clone()).collect();
    let mut real_partners: Vec<MedItem> = real_hits
        .iter()
        .map(|(_, p, _)| p.clone())
        .filter(|p| !item_names.contains(&p.name))
        .collect();
    {
        let mut seen: HashSet<String> = HashSet::new();
        real_partners.retain(|p| seen.insert(p.name.clone()));
    }
    items.extend(real_partners);
    if items.len() < 2 {
        // 약 하나만 물었으면 그 약의 병용금기 성분 목록을 근거로 넘긴다.
        if asked_named.len() == 1
            && let Some(taboos) = taboos_by_name.get(&asked_named[0].0)
        {
            return ToolResult::new(_taboo_list(&asked_named[0].0, taboos));
        }
        if mine {
            return ToolResult::new(
                "- 확인할 약이 2개 이상 필요합니다. 내 약을 등록하거나 약 이름을 함께 적어 주세요.",
            );
        }
        return ToolResult::default();
    }

    let asked_names: HashSet<String> = asked_items.iter().map(|i| i.name.clone()).collect();
    let mut contra: Vec<ContraindicationHit> = find_contraindications(&items, &rules);
    let mut dup: Vec<DuplicateHit> = find_efficacy_duplicates(&items, &rules);
    if !mine {
        // 내 약을 묻지 않았으면 질문의 약이 들어간 경고만.
        contra.retain(|h| asked_names.contains(&h.item_a) || asked_names.contains(&h.item_b));
        dup.retain(|h| h.item_names.iter().any(|n| asked_names.contains(n)));
    }
    // 실제 DUR에서 찾은 짝은 mock 규칙과 겹치면 한 번만.
    let real_pairs: HashSet<(String, String)> = real_hits
        .iter()
        .map(|(a, p, _)| {
            if a <= &p.name {
                (a.clone(), p.name.clone())
            } else {
                (p.name.clone(), a.clone())
            }
        })
        .collect();
    contra.retain(|h| {
        let pair = if h.item_a <= h.item_b {
            (h.item_a.clone(), h.item_b.clone())
        } else {
            (h.item_b.clone(), h.item_a.clone())
        };
        !real_pairs.contains(&pair)
    });
    let mut aliases: HashMap<String, Vec<String>> = HashMap::new();
    for i in &items {
        aliases.insert(
            i.name.clone(),
            [&i.name]
                .into_iter()
                .chain(i.ingredients.iter())
                .cloned()
                .collect(),
        );
    }
    for (n, names) in &called {
        aliases.insert(n.clone(), names.clone());
    }
    let alias_of = |name: &str| -> Vec<String> {
        aliases
            .get(name)
            .cloned()
            .unwrap_or_else(|| vec![name.to_string()])
    };
    let mut lines = vec![format!(
        "[확인한 약] {}",
        items
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    )];
    for (a, p, t) in &real_hits {
        let reason: String = t.reason.trim().chars().take(_TABOO_REASON_MAX).collect();
        lines.push(format!(
            "- 병용금기(식약처 DUR): {a} + {} ({}) — {reason}",
            p.name, t.ingredient
        ));
    }
    for h in &contra {
        lines.push(format!(
            "- 병용금기: {} + {} ({}·{}) — {}",
            h.item_a, h.item_b, h.ingredient_a, h.ingredient_b, h.description
        ));
    }
    for h in &dup {
        lines.push(format!(
            "- 효능군 중복: {} ({}) — {}",
            h.efficacy_group,
            h.item_names.join(", "),
            h.description
        ));
    }
    fn names_str(names: &[String]) -> Vec<&str> {
        names.iter().map(String::as_str).collect()
    }
    let mut warnings: Vec<(Vec<Vec<String>>, String)> = Vec::new();
    for (a, p, t) in &real_hits {
        let reason: String = t.reason.trim().chars().take(_TABOO_REASON_MAX).collect();
        warnings.push((
            vec![alias_of(a), alias_of(&p.name)],
            interaction_warning(
                &names_str(&[a.clone(), p.name.clone()]),
                &reason,
                "병용금기",
            ),
        ));
    }
    for h in &contra {
        warnings.push((
            vec![alias_of(&h.item_a), alias_of(&h.item_b)],
            interaction_warning(
                &names_str(&[h.item_a.clone(), h.item_b.clone()]),
                &h.description,
                "병용금기",
            ),
        ));
    }
    for h in &dup {
        warnings.push((
            h.item_names.iter().map(|n| alias_of(n)).collect(),
            interaction_warning(&names_str(&h.item_names), &h.description, "효능군중복"),
        ));
    }
    if lines.len() == 1 {
        if !mine {
            return ToolResult::default();
        }
        lines.push(
            "- 등록된 규칙에서 확인된 경고가 없습니다. (경고가 없다고 안전하다는 뜻은 아닙니다)"
                .to_string(),
        );
    } else {
        lines.push(
            "- 위에 없는 조합은 등록된 규칙에 해당하지 않을 뿐, 안전하다는 뜻은 아닙니다."
                .to_string(),
        );
    }
    ToolResult {
        observation: lines.join("\n"),
        warnings,
        ..Default::default()
    }
}

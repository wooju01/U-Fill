//! 우리 약 데이터(DB) 검색: 질문 낱말·제형으로 약 고르기, 항목을 설명서 형식으로.
//!
//! Python `services/chat_tools/our_drugs.py`의 대응이다.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::providers::web_search::keywords;
use crate::schemas::chat::ChatSource;
use crate::schemas::drugs::DrugDetail;

use super::base::{_ANIMAL_WORDS, _NAME_POOL, ToolContext, ToolResult, is_other_drug, loose_rules};
use super::labels::{
    _section_lines, _topics, OTHER_PRODUCTS, asked_topics, narcotic_label, whole_drug_question,
};

/// 약이 질문에 나왔는지: 질문 낱말이 제품명에 그대로 들어 있거나, 제품명 첫 낱말·
/// 성분 이름이 질문에 있다.
///
/// 제품명 오타 허용(pg_trgm)·의미 검색으로 걸린 약은 다른 약일 수 있어 근거로
/// 쓰지 않는다 (의료 정보라 비슷한 다른 약으로 답하면 위험 — 오타는 '혹시 이 약?'
/// 제안으로 따로 다룬다).
pub fn _mentions(drug: &DrugDetail, text: &str, words: &[String]) -> bool {
    let name = drug.product_name.replace(' ', "");
    let head = drug.product_name.split(' ').next().unwrap_or("");
    words.iter().any(|w| {
        w.chars().count() >= 2 && {
            let w = w.replace(' ', "");
            name.contains(&w)
        }
    }) || (head.chars().count() >= 2 && text.contains(head))
        || drug
            .ingredients
            .iter()
            .any(|i| i.chars().count() >= 2 && text.contains(i))
}

// 이름 뒤에 제형·함량만 붙은 기본 제품 ('타이레놀' → 타이레놀정500밀리그람 O,
// 우먼스타이레놀정·타이레놀콜드-에스정 X).
pub static _BASIC_REST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "^(?:연질|경질)?(?:정|캡슐|산|시럽|액|현탁액|과립|츄어블|정제)?\\s*[\\d.,]*\\s*(?:밀리그램|밀리그람|mg|그램|g)?$",
    )
    .expect("고정 정규식")
});

// 질문이 말한 제형 ('타이레놀정500밀리그람', AI가 띄어 쓴 '타이레놀 정 500mg').
pub static _ASKED_FORM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("연질캡슐|경질캡슐|캡슐|현탁액|시럽|과립|정|산|액").expect("고정 정규식")
});

fn _asked_form_boundary(text: &str, end: usize) -> bool {
    let rest = &text[end..];
    if rest.is_empty() {
        return true;
    }
    let c = rest.chars().next().unwrap();
    c.is_whitespace()
        || c.is_ascii_digit()
        || "?？!.,".contains(c)
        || rest.starts_with("mg")
        || rest.starts_with("밀리")
}

pub fn asked_form(text: &str) -> Option<String> {
    let mut i = 0;
    while i < text.len() {
        match _ASKED_FORM.find(&text[i..]) {
            None => break,
            Some(m) => {
                let at = i + m.start();
                let end = i + m.end();
                if _asked_form_boundary(text, end) {
                    return Some(m.as_str().to_string());
                }
                i = at + 1;
                while i < text.len() && !text.is_char_boundary(i) {
                    i += 1;
                }
            }
        }
    }
    None
}

/// 질문 낱말로 시작하는 이름 → 질문이 말한 제형 → 제형·함량만 붙은 기본 제품 →
/// 짧은 이름 순.
///
/// 실측: '타이레놀정500밀리그람 뭐야?'에 AI가 '타이레놀 정 500mg'으로 찾아 가루약
/// 타이레놀산500밀리그램이 먼저 나옴.
pub fn _rank(drug: &DrugDetail, words: &[String], form: Option<&str>) -> (bool, bool, bool, usize) {
    static PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new("\\(.*?\\)").expect("고정 정규식"));
    let name = PAREN.replace_all(&drug.product_name, "").replace(' ', "");
    let starts: Vec<String> = words
        .iter()
        .filter(|w| {
            let w = w.replace(' ', "");
            !w.is_empty() && name.starts_with(&w)
        })
        .cloned()
        .collect();
    let rests: Vec<String> = starts
        .iter()
        .map(|w| name[w.replace(' ', "").len()..].to_string())
        .collect();
    let basic = rests.iter().any(|rest| _BASIC_REST.is_match(rest));
    let other_form = match form {
        Some(f) if !f.is_empty() => !rests
            .iter()
            .any(|rest| rest.starts_with(f) || (rest.is_empty() && name.ends_with(f))),
        _ => false,
    };
    (starts.is_empty(), other_form, !basic, name.chars().count())
}

/// 검색어에 나온 약을 우리 약 데이터에서 찾는다 (제품명 일치만).
///
/// 사람 약 질문에는 동물용 약을 섞지 않는다. 다만 동물을 말했거나, 사람 약이 없고
/// 동물용 약 이름이 질문 낱말로 시작하면('하트가드 뭐야?') 동물용 약을 쓴다
/// ('백신 부작용'에 이름 중간에 백신이 든 동물 백신이 걸리지 않게).
pub fn _find_drugs(ctx: &ToolContext, sure_only: bool) -> Vec<DrugDetail> {
    let text = ctx.search_text.clone();
    let mut words: Vec<String> = Vec::new();
    for w in [text.trim().to_string()]
        .into_iter()
        .chain(keywords(&text, 5))
    {
        if w.chars().count() >= 2 && !words.contains(&w) {
            words.push(w);
        }
    }
    let animal = _ANIMAL_WORDS.is_match(&ctx.asked());
    let mut found: HashMap<i64, DrugDetail> = HashMap::new();
    for q in &words {
        let hits = ctx.retriever.search_by_name(q, None, _NAME_POOL);
        for hit in hits {
            if found.contains_key(&hit.drug_id) {
                continue;
            }
            if let Some(drug) = ctx.drug_repo().and_then(|repo| repo.get_drug(hit.drug_id))
                && _mentions(&drug, &text, &words)
                && !(sure_only && is_other_drug(ctx, &drug.product_name, &drug.ingredients))
            {
                found.insert(drug.id, drug);
            }
        }
    }
    let mut people: Vec<DrugDetail> = Vec::new();
    let mut animals: Vec<DrugDetail> = Vec::new();
    // 넣은 순서를 살리려고 약 번호 순으로 꺼낸다 (파이썬 `dict` 순서와 같다).
    let mut ids: Vec<i64> = found.keys().copied().collect();
    ids.sort();
    for id in ids {
        let drug = &found[&id];
        if drug.kind == "animal" {
            animals.push(drug.clone());
        } else {
            people.push(drug.clone());
        }
    }
    if !animal && people.is_empty() {
        animals.retain(|d| !_rank(d, &words, None).0);
    } else if !animal {
        animals = Vec::new();
    }
    let mut drugs = if animal {
        animals.into_iter().chain(people).collect::<Vec<_>>()
    } else {
        people.into_iter().chain(animals).collect::<Vec<_>>()
    };
    // 제형을 말하지 않았으면 가장 흔한 정제를 먼저
    // ('타이레놀 뭐야?' → 이름 길이가 같은 타이레놀산보다 타이레놀정).
    let form = asked_form(&ctx.last_question)
        .or_else(|| asked_form(&text))
        .unwrap_or_else(|| "정".to_string());
    drugs.sort_by_key(|d| (animal && d.kind != "animal", _rank(d, &words, Some(&form))));
    drugs.into_iter().take(ctx.top_k).collect()
}

/// 질문에 우리 약 데이터의 약 이름이 제대로 들어 있는지
/// (관련 없는 질문으로 보기 전에 확인).
///
/// 검색(`_find_drugs`)보다 엄격하게 본다: 제품명이 3글자 이상 질문 낱말로
/// 시작하거나, 낱말 뒤에 제형·함량만 붙은 이름('타이레놀' → 타이레놀정500밀리그람),
/// 제품명 전체, 성분 이름이 질문에 있을 때만. 제품명 첫 낱말만 맞는 약은 약으로
/// 보지 않는다.
pub fn has_our_drug(ctx: &ToolContext) -> bool {
    let text = ctx.search_text.replace(' ', "");
    let words: Vec<String> = keywords(&ctx.search_text, 5)
        .into_iter()
        .filter(|w| w.chars().count() >= 2)
        .map(|w| w.replace(' ', ""))
        .collect();
    let drugs = {
        let _guard = ctx.db_lock.lock().expect("잠금 오류");
        _find_drugs(ctx, false)
    };
    for drug in &drugs {
        static PAREN: LazyLock<Regex> =
            LazyLock::new(|| Regex::new("\\(.*?\\)").expect("고정 정규식"));
        let name = PAREN.replace_all(&drug.product_name, "").replace(' ', "");
        if !name.is_empty() && text.contains(name.as_str()) {
            return true;
        }
        // 이름 앞부분이 3글자 이상 맞거나('판콜에이' → 판콜에이내복액),
        // 뒤에 제형·함량만 붙은 이름.
        if words.iter().any(|w| {
            name.starts_with(w)
                && (w.chars().count() >= 3
                    || _BASIC_REST.is_match(&name[w.len().min(name.len())..]))
        }) {
            return true;
        }
        if drug
            .ingredients
            .iter()
            .any(|i| i.chars().count() >= 2 && ctx.search_text.contains(i))
        {
            return true;
        }
    }
    false
}

pub fn _drug_section(drug: &DrugDetail, section_type: &str) -> String {
    drug.sections
        .iter()
        .filter(|s| s.section_type == section_type)
        .map(|s| s.body.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 찾은 약 중 첫 약의, 질문한 항목을 식약처 설명서와 같은 형식으로 넘긴다.
///
/// 질문한 항목이 이 약 자료에 하나도 없거나, 약을 통째로 물었는데 기본 항목이
/// 3개도 안 되면(DUR만 있는 전문의약품 등) 빈 결과로 넘겨 식약처 설명서(허가정보:
/// 부작용·상호작용 전문)를 찾게 한다.
pub fn _our_drug_result(drugs: &[DrugDetail], question: &str) -> ToolResult {
    let drug = &drugs[0];
    let others: Vec<String> = drugs[1..].iter().map(|d| d.product_name.clone()).collect();
    let mut sources: Vec<String> = drug.sections.iter().map(|s| s.source.clone()).collect();
    sources.dedup();
    if sources.is_empty() {
        sources.push(drug.source.clone());
    }
    let head = format!(
        "[{}] {} ({})",
        sources.join(" · "),
        drug.product_name,
        drug.company_name.as_deref().unwrap_or("업체 정보 없음")
    );
    if drug.kind == "animal" {
        // 동물용 약 자료는 허가정보(구분·성분·업체 등)뿐이다. 효능·부작용이 없다고
        // 분명히 적는다.
        let mut lines = vec![
            head,
            format!("- 허가정보: {}", _drug_section(drug, "허가정보")),
        ];
        if let Some(status) = &drug.permit_status {
            lines.push(format!("- 허가 상태: {status}"));
        }
        lines.push("- 이 자료에는 효능·용법·부작용 항목이 없습니다.".to_string());
        if !others.is_empty() {
            lines.push(format!("- {OTHER_PRODUCTS}: {}", others.join(", ")));
        }
        return ToolResult {
            observation: lines.join("\n"),
            sources: vec![ChatSource {
                drug_id: drug.id,
                kind: drug.kind.clone(),
                product_name: drug.product_name.clone(),
                section_type: "허가정보".to_string(),
                source: sources[0].clone(),
            }],
            ..Default::default()
        };
    }

    let asked = if loose_rules() || whole_drug_question(question) {
        Vec::new()
    } else {
        asked_topics(question)
    };
    let present: Vec<String> = _topics(question)
        .into_iter()
        .filter(|t| !_drug_section(drug, t).is_empty())
        .collect();
    if (!asked.is_empty() && present.is_empty()) || (asked.is_empty() && present.len() < 3) {
        return ToolResult::default();
    }
    let (mut lines, shown) = _section_lines(&|t| _drug_section(drug, t), question);
    if let Some(kind) = drug.narcotic_kind.as_deref()
        && !kind.is_empty()
    {
        lines.insert(
            0,
            format!(
                "- 마약류 구분: {} (식약처 허가정보)",
                narcotic_label(Some(kind))
            ),
        );
    }
    // 성분도 넘긴다.
    if !drug.ingredients.is_empty() {
        lines.insert(0, format!("- 성분: {}", drug.ingredients.join(", ")));
    }
    if !others.is_empty() {
        lines.push(format!("- {OTHER_PRODUCTS}: {}", others.join(", ")));
    }
    let mut section_source: HashMap<&str, &str> = HashMap::new();
    for s in &drug.sections {
        section_source.insert(s.section_type.as_str(), s.source.as_str());
    }
    let out: Vec<ChatSource> = shown
        .into_iter()
        .map(|t| ChatSource {
            drug_id: drug.id,
            kind: drug.kind.clone(),
            product_name: drug.product_name.clone(),
            section_type: t.clone(),
            source: section_source.get(t.as_str()).unwrap_or(&"").to_string(),
        })
        .collect();
    ToolResult {
        observation: [head]
            .into_iter()
            .chain(lines)
            .collect::<Vec<_>>()
            .join("\n"),
        sources: out,
        prescription: drug.etc_otc.as_deref() == Some("전문의약품"),
        ..Default::default()
    }
}

/// 우리 약 데이터에서 질문의 약을 찾아 질문한 항목을 넘긴다.
pub fn search_our_drugs(ctx: &ToolContext) -> ToolResult {
    let question = if ctx.last_question.is_empty() {
        ctx.asked()
    } else {
        ctx.last_question.clone()
    };
    let drugs = _find_drugs(ctx, true);
    if drugs.is_empty() {
        return ToolResult::default();
    }
    if loose_rules() {
        let clear: Vec<DrugDetail> = drugs
            .iter()
            .filter(|d| _clearly_named(d, &ctx.search_text))
            .cloned()
            .collect();
        if clear.is_empty() {
            return _candidates_result(&drugs, &ctx.search_text);
        }
        let mut ordered = clear;
        ordered.extend(
            drugs
                .into_iter()
                .filter(|d| !_clearly_named(d, &ctx.search_text)),
        );
        let mut result = _our_drug_result(&ordered, &question);
        if !result.observation.is_empty() {
            let missing = _missing_names(&ordered, &ctx.search_text);
            if !missing.is_empty() {
                result.observation +=
                    &format!("\n[검색어 중 결과에 없는 이름] {}", missing.join(", "));
            }
        }
        return result;
    }
    _our_drug_result(&drugs, &question)
}

// 약 이름처럼 끝나는 낱말 (제형) — '부작용'·'같이' 같은 말은 세지 않는다.
static _NAME_END: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?:정|캡슐|시럽|액|주사|주|산|과립|연고|크림|겔|패치|정제|밀리그램|밀리그람|mg)$")
        .expect("고정 정규식")
});

/// 검색어의 약 이름 같은 낱말 중 결과 약 이름에 없는 것. 도구가 자기 결과에 대한
/// 사실만 알린다.
///
/// 한 검색어로 여러 약을 찾아 하나만 넘기고 나머지 이름은 아무 표시 없이 버리면,
/// AI가 다 찾은 줄 알고 따로 찾지도 되묻지도 않는다.
pub fn _missing_names(drugs: &[DrugDetail], query: &str) -> Vec<String> {
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("[0-9A-Za-z가-힣\\-]+").expect("고정 정규식"));
    static DOSE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("[\\d.,]+\\s*(?:mg|밀리그램|밀리그람)$").expect("고정 정규식"));
    let names: Vec<String> = drugs
        .iter()
        .map(|d| d.product_name.replace(' ', ""))
        .collect();
    let mut out: Vec<String> = Vec::new();
    for m in WORD.find_iter(query) {
        let word = m.as_str();
        // 함량 표기는 떼고 견준다 ('타이레놀정500mg' ↔ 타이레놀정500밀리그람).
        let base = DOSE.replace(word, "");
        if word.chars().count() >= 3
            && _NAME_END.is_match(word)
            && !names.iter().any(|n| n.contains(&*base))
            && !out.iter().any(|o: &String| o == word)
        {
            out.push(word.to_string());
        }
    }
    out
}

/// 검색어가 이 약을 분명히 가리키는지: 제품명 그대로, 검색어 뒤에 제형·함량만 붙은
/// 이름('타이레놀' → 타이레놀정500밀리그람), 또는 성분 이름. 아니면 후보만 보여
/// 주고 AI가 고른다.
pub fn _clearly_named(drug: &DrugDetail, query: &str) -> bool {
    static PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new("\\(.*?\\)").expect("고정 정규식"));
    static INNER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("\\(([^()]+)\\)").expect("고정 정규식"));
    let name = PAREN.replace_all(&drug.product_name, "").replace(' ', "");
    // 성분 칸이 비어 있고 이름 괄호 속에만 성분이 있는 약이 많다.
    // 성분은 세 글자 이상 낱말이 성분 이름 앞부분과 같을 때만 본다.
    let mut ingredients: Vec<String> = drug
        .ingredients
        .iter()
        .map(|i| i.replace(' ', ""))
        .collect();
    for c in INNER.captures_iter(&drug.product_name) {
        ingredients.push(c[1].replace(' ', ""));
    }
    let mut words: Vec<String> = Vec::new();
    for w in [query.trim().to_string()]
        .into_iter()
        .chain(keywords(query, 5))
    {
        if w.chars().count() >= 2 {
            let w = w.replace(' ', "");
            if !words.contains(&w) {
                words.push(w);
            }
        }
    }
    words.iter().any(|w| {
        name == *w
            || (name.starts_with(w) && _BASIC_REST.is_match(&name[w.len().min(name.len())..]))
            || (w.chars().count() >= 3 && ingredients.iter().any(|i| i.starts_with(w)))
    })
}

/// 검색어 낱말이 이름에 들어간 약 후보만 넘기고, 질문한 약인지는 AI가 고른다.
pub fn _candidates_result(drugs: &[DrugDetail], query: &str) -> ToolResult {
    let mut lines = vec![
        format!(
            "[우리 약 후보] 검색어 '{query}'의 낱말이 이름에 들어간 약이에요. 아직 설명서는 넘기지 않았어요."
        ),
        "질문한 약이 이 중에 있으면 그 제품명 그대로 이 도구로 다시 찾고, 없으면 이 후보는 무시하고 다른 도구를 쓰세요."
            .to_string(),
    ];
    for drug in drugs {
        let efficacy = _drug_section(drug, "효능").replace('\n', " ");
        let efficacy = efficacy
            .strip_prefix("이 약은 ")
            .unwrap_or(&efficacy)
            .trim();
        let kind = if drug.kind == "animal" {
            "동물용 약"
        } else {
            "사람 약"
        };
        lines.push(format!(
            "- {} ({kind}{})",
            drug.product_name,
            if efficacy.is_empty() {
                String::new()
            } else {
                format!(", 효능: {}", efficacy.chars().take(40).collect::<String>())
            }
        ));
    }
    ToolResult::new(lines.join("\n"))
}

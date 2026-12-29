//! 도구 호출 교정·재호출: 계획이 깨졌을 때가 아니라, 도구가 다 빈손일 때 한 번만 고쳐 찾는다.

use std::sync::LazyLock;

use regex::Regex;

use crate::{
    providers::web_search::{keywords, similar_names},
    rules::symptoms::{_VAGUE, SYMPTOMS},
    services::chat::plan::{_Step, RECORDS_BY_DATE, SYMPTOM_ACTION},
    services::chat_tools::{_NAME_POOL, SEARCH_CHAIN, TOOLS, ToolContext, ToolResult, run_tool},
};

/// 교정한 단계의 생각 앞에 붙는 표시.
static _CORRECTED_MARK: &str = "(규칙) 오타 교정";

/// 한 번의 교정에서 시도할 후보 수.
pub(crate) static _CORRECT_CANDIDATES: usize = 2;

/// 지금 오타 교정을 할 차례인지: 약 정보 순서를 다 돌았고 다 비었으며, 아직 교정하지 않음.
pub fn correction_due(done: &[_Step]) -> bool {
    if done.is_empty() || done.iter().any(|s| !s.result.observation.is_empty()) {
        return false;
    }
    if done
        .iter()
        .any(|s| _NON_NAME_PATHS.contains(&s.action.as_str()))
    {
        return false;
    }
    let used: std::collections::HashSet<&str> = done.iter().map(|s| s.action.as_str()).collect();
    if SEARCH_CHAIN.iter().any(|t| !used.contains(*t)) {
        return false;
    }
    !done
        .iter()
        .any(|s| s.by_rule && s.thought.starts_with(_CORRECTED_MARK))
}

/// 이름 찾기가 아닌 별도 경로 — 여기가 돌았으면 오타 교정을 하지 않는다.
static _NON_NAME_PATHS: &[&str] = &[SYMPTOM_ACTION, RECORDS_BY_DATE];

/// 교정으로 찾은 약 이름 (결과가 있는 교정 단계의 마지막). 없으면 `None`.
pub fn corrected_name(done: &[_Step]) -> Option<String> {
    done.iter().rev().find_map(|s| {
        if s.by_rule && s.thought.starts_with(_CORRECTED_MARK) && !s.result.observation.is_empty() {
            Some(s.query.clone())
        } else {
            None
        }
    })
}

/// (실험) 오타 교정을 AI에게 사실로 알리는 한 줄. 교정이 없으면 빈 글.
pub fn correction_fact(done: &[_Step]) -> String {
    for s in done.iter().rev() {
        if s.by_rule && s.thought.starts_with(_CORRECTED_MARK) && !s.result.observation.is_empty() {
            let fixed = s.thought[_CORRECTED_MARK.len()..]
                .trim()
                .strip_suffix("찾아요")
                .unwrap_or("")
                .trim();
            if fixed.is_empty() {
                return String::new();
            }
            return format!("[이름 고침] {fixed} 찾음 (사용자가 적은 이름과 다름)");
        }
    }
    String::new()
}

/// '~으로/로 보고'의 조사 (받침 있으면 '으로').
fn _particle_wo(name: &str) -> &'static str {
    match name.chars().last() {
        Some(last)
            if ('가'..='힣').contains(&last) && (last as u32 - 0xAC00).is_multiple_of(28) =>
        {
            "로"
        }
        _ => "으로",
    }
}

/// 교정한 이름으로 답한다는 한 줄 안내 (답 맨 앞에 붙인다).
pub fn correction_note(name: &str) -> String {
    format!("'{name}'{} 보고 답해요.", _particle_wo(name))
}

/// 증상 낱말은 오타가 아니다 ('아프고' → 아프소겐정 같은 엉뚱한 인용 방지).
fn _is_symptom_word(word: &str) -> bool {
    _VAGUE.is_match(word) || SYMPTOMS.iter().any(|(p, _)| p.is_match(word))
}

/// (질문 낱말, 교정된 약 이름) 후보. 우리 약 데이터에서 오타처럼 보이는 실제 이름만 고른다.
pub fn correction_candidates(
    ctx: &ToolContext,
    search_text: &str,
    per_word: usize,
    total: usize,
) -> Vec<(String, String)> {
    let words: Vec<String> = keywords(search_text, 5)
        .into_iter()
        .filter(|w| w.chars().count() >= 3 && !_is_symptom_word(w))
        .collect();
    let mut tried = std::collections::HashSet::new();
    for w in &words {
        tried.insert(w.replace(char::is_whitespace, ""));
    }
    tried.insert(search_text.replace(char::is_whitespace, ""));
    let mut out: Vec<(String, String)> = vec![];
    for word in &words {
        let plain = word.replace(char::is_whitespace, "");
        let names: Vec<String> = ctx
            .retriever
            .search_by_name(word, None, _NAME_POOL)
            .into_iter()
            .map(|h| h.product_name)
            .collect();
        if !names.is_empty() {
            for name in similar_names(&plain, &names, per_word) {
                if !tried.contains(&name.replace(char::is_whitespace, "")) {
                    out.push((word.clone(), name));
                }
            }
        } else if !plain.is_empty() {
            // 검색에 안 걸리는 짧은 오타: 같은 두 글자가 든 제품명에서 닮은 이름을 고른다
            let head: String = plain.chars().take(2).collect();
            let mut pool: Vec<String> = vec![];
            for kind in ["human", "animal"] {
                if let Some(drugs) = &ctx.drugs {
                    pool.extend(drugs.names_containing(kind, &head, 50));
                }
            }
            for name in _short_typo_names(&plain, &pool, per_word) {
                if !tried.contains(&name.replace(char::is_whitespace, "")) {
                    out.push((word.clone(), name));
                }
            }
        }
        if out.len() >= total {
            break;
        }
    }
    out.truncate(total);
    out
}

/// (실험 모드) 오타 후보는 코드가 하나를 골라 찾지 않고 AI에게 사실로 준다.
pub const LOOSE_CANDIDATES: usize = 3;

/// 계획에 덧붙일 사실 한 줄: 못 찾은 낱말과 우리 약 데이터의 비슷한 이름들. 후보가 없으면 빈 글.
pub fn candidates_fact(candidates: &[(String, String)]) -> String {
    if candidates.is_empty() {
        return String::new();
    }
    let mut words: Vec<String> = vec![];
    let mut names: Vec<String> = vec![];
    for (w, n) in candidates {
        if !words.contains(w) {
            words.push(format!("'{w}'"));
        }
        if !names.contains(n) {
            names.push(n.clone());
        }
    }
    format!(
        "Nothing was found for {}; it may be a typo. Similar drug names in our data: {}. \
         If one of them is clearly what the user meant, search it by that exact name. If you are not sure which one, \
         choose answer (the user will be asked which drug they meant).",
        words.join(", "),
        names.join(", ")
    )
}

/// (실험 모드) 후보를 준 뒤 AI가 다른 이름으로 찾아 결과가 나왔으면, 답할 때 알릴 사실 한 줄. 아니면 빈 글.
pub fn loose_correction_fact(
    done: &[_Step],
    candidates: &[(String, String)],
    offered_at: usize,
) -> String {
    if candidates.is_empty() {
        return String::new();
    }
    let found = match done
        .iter()
        .skip(offered_at)
        .find(|s| !s.result.observation.is_empty())
    {
        Some(s) => s,
        None => return String::new(),
    };
    let mut words: Vec<String> = vec![];
    for (w, _) in candidates {
        if !words.contains(w) {
            words.push(format!("'{w}'"));
        }
    }
    format!(
        "[이름 고침] 사용자가 적은 {}(으)로는 찾지 못해 비슷한 이름 '{}'(으)로 찾음 (사용자가 적은 이름과 다름)",
        words.join(", "),
        found.query,
    )
}

static _PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(.*?\)").unwrap());

/// 검색에 안 걸리는 짧은 오타의 교정 후보.
fn _short_typo_names(word: &str, pool: &[String], limit: usize) -> Vec<String> {
    let mut scored: Vec<(f64, String)> = vec![];
    if word.chars().count() < 4 {
        return vec![];
    }
    let word_chars: Vec<char> = word.chars().collect();
    for name in pool {
        let base: String = _PAREN.replace_all(name, "").replace(' ', "");
        let base_chars: Vec<char> = base.chars().collect();
        if base_chars.len() < word_chars.len() {
            continue;
        }
        if base_chars.first() != word_chars.first()
            || base_chars.get(word_chars.len() - 1) != word_chars.last()
        {
            continue;
        }
        let head: String = base_chars[..word_chars.len()].iter().collect();
        let ratio = _sequence_ratio(word, &head);
        if ratio > 0.66 {
            scored.push((-ratio, name.clone()));
        }
    }
    scored.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().take(limit).map(|(_, n)| n).collect()
}

/// `difflib.SequenceMatcher(a, b).ratio()`와 같은 값 (글자 단위 게슈탈트 비교).
fn _sequence_ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let matches = _matching_blocks(&a, &b);
    2.0 * matches as f64 / (a.len() + b.len()) as f64
}

fn _matching_blocks(a: &[char], b: &[char]) -> usize {
    let mut total = 0;
    let mut stack = vec![(0usize, a.len(), 0usize, b.len())];
    while let Some((alo, ahi, blo, bhi)) = stack.pop() {
        let (i, j, k) = _longest_match(a, b, alo, ahi, blo, bhi);
        if k > 0 {
            total += k;
            if alo < i && blo < j {
                stack.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                stack.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    total
}

fn _longest_match(
    a: &[char],
    b: &[char],
    alo: usize,
    ahi: usize,
    blo: usize,
    bhi: usize,
) -> (usize, usize, usize) {
    let mut best = (alo, blo, 0usize);
    for i in alo..ahi {
        for j in blo..bhi {
            let mut k = 0;
            while i + k < ahi && j + k < bhi && a[i + k] == b[j + k] {
                k += 1;
            }
            if k > best.2 {
                best = (i, j, k);
            }
        }
    }
    best
}

/// 후보 이름으로 약 정보 순서를 다시 돈다. (행동, 검색어, 생각, 결과) 목록 — 처음 맞는 것이 나오면 멈춘다.
pub fn correction_attempts(
    ctx: &ToolContext,
    candidates: &[(String, String)],
) -> Vec<(String, String, String, ToolResult)> {
    let mut attempts = vec![];
    for (original, name) in candidates {
        for action in SEARCH_CHAIN {
            let _label = TOOLS.get(action).map(|t| t.label).unwrap_or(*action);
            let thought = format!("{_CORRECTED_MARK} '{original}'을(를) '{name}'으로 보고 찾아요");
            let replaced = ToolContext {
                search_text: name.clone(),
                ..ctx.clone()
            };
            let result = run_tool(action, &replaced);
            let matched = !result.observation.is_empty();
            attempts.push((action.to_string(), name.clone(), thought, result));
            if matched {
                return attempts;
            }
        }
    }
    attempts
}

#[cfg(test)]
mod tests {
    use super::_is_symptom_word;

    #[test]
    fn symptom_words_are_not_typos() {
        // 운영본 D diff: '아프고' → 아프소겐정 같은 엉뚱한 인용 방지.
        assert!(_is_symptom_word("아프고"));
        assert!(_is_symptom_word("두통이"));
        assert!(!_is_symptom_word("열이"));
        assert!(!_is_symptom_word("타이네놀"));
        assert!(!_is_symptom_word("와파린"));
    }
}

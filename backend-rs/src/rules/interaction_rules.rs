//! DUR 판정 (F08 병용금기, F09 효능군 중복) + 같은 성분 중복.
//!
//! 실제 판정은 식약처 DUR 결과(find_taboo_hits·find_group_duplicates),
//! 규칙 목록(find_contraindications·find_efficacy_duplicates)은 mock 예시 데이터용(테스트)이다.
//! 판정은 이 파일의 순수 함수가 맡는다. AI는 판정 결과를 설명하는 문장만 만든다.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

// ---------- 규칙·대상 자료형 ----------

/// 규칙 종류 ("병용금기" 또는 "효능군중복").
pub type RuleType = String;

/// interaction_rules 테이블 한 줄. 효능군중복 규칙은 ingredient_a에 효능군 이름을 넣는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractionRule {
    pub rule_type: RuleType,
    pub ingredient_a: String,
    pub ingredient_b: String,
    pub description: String,
    pub source: String,
}

/// 판정 대상 약 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedItem {
    pub name: String,
    pub ingredients: Vec<String>,
    pub efficacy_group: Option<String>,
}

/// 병용금기 적중 한 건.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContraindicationHit {
    pub item_a: String,
    pub item_b: String,
    pub ingredient_a: String,
    pub ingredient_b: String,
    pub description: String,
    pub source: String,
}

/// 효능군중복 적중 한 건.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateHit {
    pub efficacy_group: String,
    pub item_names: Vec<String>,
    pub description: String,
    pub source: String,
}

/// DUR 병용금기 한 줄 (상대 성분·제품·사유).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taboo {
    pub ingredient: String,
    pub products: Vec<String>,
    pub reason: String,
}

/// 약 두 개씩 짝지어 병용금기 성분 쌍이 있는지 찾는다 (순서 무관).
pub fn find_contraindications(
    items: &[MedItem],
    rules: &[InteractionRule],
) -> Vec<ContraindicationHit> {
    let contra_rules: Vec<&InteractionRule> =
        rules.iter().filter(|r| r.rule_type == "병용금기").collect();
    let mut hits = Vec::new();
    for i in 0..items.len() {
        for j in (i + 1)..items.len() {
            let (a, b) = (&items[i], &items[j]);
            for rule in &contra_rules {
                let pair: HashSet<&str> = [rule.ingredient_a.as_str(), rule.ingredient_b.as_str()]
                    .into_iter()
                    .collect();
                for ing_a in &a.ingredients {
                    for ing_b in &b.ingredients {
                        let got: HashSet<&str> =
                            [ing_a.as_str(), ing_b.as_str()].into_iter().collect();
                        if got == pair {
                            hits.push(ContraindicationHit {
                                item_a: a.name.clone(),
                                item_b: b.name.clone(),
                                ingredient_a: ing_a.clone(),
                                ingredient_b: ing_b.clone(),
                                description: rule.description.clone(),
                                source: rule.source.clone(),
                            });
                        }
                    }
                }
            }
        }
    }
    hits
}

/// 같은 효능군 약이 2개 이상이면 중복으로 본다. 설명은 해당 효능군 규칙에서 가져온다.
pub fn find_efficacy_duplicates(items: &[MedItem], rules: &[InteractionRule]) -> Vec<DuplicateHit> {
    let group_rules: HashMap<&str, &InteractionRule> = rules
        .iter()
        .filter(|r| r.rule_type == "효능군중복")
        .map(|r| (r.ingredient_a.as_str(), r))
        .collect();
    let mut groups: HashMap<&str, Vec<String>> = HashMap::new();
    for item in items {
        if let Some(group) = item.efficacy_group.as_deref() {
            groups.entry(group).or_default().push(item.name.clone());
        }
    }
    let mut hits = Vec::new();
    for (group, names) in &groups {
        if names.len() < 2 {
            continue;
        }
        let rule = group_rules.get(group);
        hits.push(DuplicateHit {
            efficacy_group: (*group).to_string(),
            item_names: names.clone(),
            description: rule
                .map(|r| r.description.clone())
                .unwrap_or_else(|| "같은 효능군의 약이 함께 있습니다.".to_string()),
            source: rule
                .map(|r| r.source.clone())
                .unwrap_or_else(|| "rules".to_string()),
        });
    }
    hits
}

// ---------- 실제 DUR (식약처) 결과로 판정 ----------

/// DUR 판정 출처 표기.
pub const DUR_TABOO_SOURCE: &str = "식약처 DUR 병용금기";
/// DUR 판정 출처 표기.
pub const DUR_DUPLICATE_SOURCE: &str = "식약처 DUR 효능군중복";
/// 효능군중복 안내 문장.
pub const DUR_DUPLICATE_NOTE: &str =
    "같은 효능군의 약이에요. 함께 먹으면 같은 작용이 겹쳐 지나치게 많이 먹게 될 수 있어요.";

/// 띄어쓰기를 뗀 비교용 문자열.
fn _squash(text: &str) -> String {
    text.split_whitespace().collect()
}

/// DUR 병용금기 한 줄(상대 성분·제품)이 이 약(이름·성분)과 같은지.
///
/// 염 이름 차이는 포함 관계로 본다 ('와파린' ⊂ '와파린나트륨'). 성분이 비어 있으면 제품명으로만 본다.
pub fn taboo_matches(taboo: &Taboo, name: &str, ingredients: &[String]) -> bool {
    let ingredient = _squash(&taboo.ingredient);
    if !ingredient.is_empty() {
        let mut names = vec![name.to_string()];
        names.extend(ingredients.iter().cloned());
        for n in names {
            let n = _squash(&n);
            if n.chars().count() >= 2
                && (n.contains(ingredient.as_str()) || ingredient.contains(n.as_str()))
            {
                return true;
            }
        }
    }
    let products: HashSet<String> = taboo.products.iter().map(|p| _squash(p)).collect();
    products.contains(&_squash(name))
}

/// 약 두 개씩 짝지어 DUR 병용금기를 찾는다. taboos[i]는 items[i]의 병용금기(상대 성분별, 조회 못 했으면 None).
///
/// 한쪽 약의 금기 목록에 다른 약이 있으면 경고 (짝마다 한 번). 성분 이름은 DUR이 적은 그대로 쓴다.
pub fn find_taboo_hits(
    items: &[MedItem],
    taboos: &[Option<Vec<Taboo>>],
) -> Vec<ContraindicationHit> {
    let mut hits = Vec::new();
    for i in 0..items.len() {
        for j in (i + 1)..items.len() {
            let (a, b) = (&items[i], &items[j]);
            let mut hit = None;
            if let Some(list) = taboos.get(i).and_then(|t| t.as_ref()) {
                for taboo in list {
                    if taboo_matches(taboo, &b.name, &b.ingredients) {
                        let own = a
                            .ingredients
                            .first()
                            .cloned()
                            .unwrap_or_else(|| a.name.clone());
                        hit = Some(ContraindicationHit {
                            item_a: a.name.clone(),
                            item_b: b.name.clone(),
                            ingredient_a: own,
                            ingredient_b: taboo.ingredient.clone(),
                            description: _reason(taboo),
                            source: DUR_TABOO_SOURCE.to_string(),
                        });
                        break;
                    }
                }
            }
            if hit.is_none()
                && let Some(list) = taboos.get(j).and_then(|t| t.as_ref())
            {
                for taboo in list {
                    if taboo_matches(taboo, &a.name, &a.ingredients) {
                        let own = b
                            .ingredients
                            .first()
                            .cloned()
                            .unwrap_or_else(|| b.name.clone());
                        hit = Some(ContraindicationHit {
                            item_a: a.name.clone(),
                            item_b: b.name.clone(),
                            ingredient_a: taboo.ingredient.clone(),
                            ingredient_b: own,
                            description: _reason(taboo),
                            source: DUR_TABOO_SOURCE.to_string(),
                        });
                        break;
                    }
                }
            }
            if let Some(h) = hit {
                hits.push(h);
            }
        }
    }
    hits
}

/// 금기 사유 문장.
fn _reason(taboo: &Taboo) -> String {
    let reason = taboo.reason.trim();
    if reason.is_empty() {
        "함께 먹으면 안 되는 조합(병용금기)이에요.".to_string()
    } else {
        format!("함께 먹으면 안 되는 조합(병용금기)이에요. 사유: {reason}")
    }
}

/// DUR 효능군중복: 같은 효능군(groups[i]는 items[i]의 효능군 이름들)에 든 약이 2개 이상이면 중복.
pub fn find_group_duplicates(
    items: &[MedItem],
    groups: &[Option<Vec<String>>],
) -> Vec<DuplicateHit> {
    let mut members: HashMap<String, Vec<String>> = HashMap::new();
    for (item, names) in items.iter().zip(groups.iter()) {
        let mut seen = HashSet::new();
        for group in names.as_ref().map(|v| v.as_slice()).unwrap_or(&[]) {
            if !seen.insert(group) {
                continue;
            }
            let entry = members.entry(group.clone()).or_default();
            if !entry.contains(&item.name) {
                entry.push(item.name.clone());
            }
        }
    }
    members
        .into_iter()
        .filter(|(_, names)| names.len() >= 2)
        .map(|(group, names)| DuplicateHit {
            efficacy_group: group,
            item_names: names,
            description: DUR_DUPLICATE_NOTE.to_string(),
            source: DUR_DUPLICATE_SOURCE.to_string(),
        })
        .collect()
}

// ---------- 같은 성분 중복 (DUR 결과와 상관없이 성분으로 판정) ----------

/// 같은 성분 중복 출처 표기.
pub const SAME_INGREDIENT_SOURCE: &str = "성분 비교 (우리 약 데이터·식약처 DUR 품목정보)";
/// 같은 성분 중복 안내 문장.
pub const SAME_INGREDIENT_NOTE: &str = "같은 성분이 든 약이에요. 함께 먹으면 그 성분을 생각보다 많이 먹게 될 수 있어요. \
    같이 먹어야 하는지 의사나 약사에게 꼭 확인하세요.";

// 성분 이름 끝의 염·수화물 표기 (긴 것부터 뗀다). '나프록센나트륨' → '나프록센', '카페인무수물' → '카페인'.
// 원본의 길이 내림차순 정렬을 그대로 굳힌 순서이다.
static _SALT_SUFFIXES: &[&str] = &[
    "브롬화수소산염",
    "타르타르산염",
    "푸마르산염",
    "시트르산염",
    "글루콘산염",
    "살리실산염",
    "말레산염",
    "베실산염",
    "메실산염",
    "토실산염",
    "숙신산염",
    "아세트산염",
    "주석산염",
    "구연산염",
    "삼수화물",
    "이수화물",
    "일수화물",
    "반수화물",
    "염산염",
    "황산염",
    "질산염",
    "인산염",
    "락트산염",
    "젖산염",
    "마그네슘",
    "수화물",
    "무수물",
    "나트륨",
    "칼륨",
    "칼슘",
];

static _PAREN_BRACKET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\([^)]*\)|\[[^\]]*\]").expect("정규식 오류"));

/// 성분 이름을 비교용 기본 이름으로: 띄어쓰기·괄호 속('(미분화)')·끝의 염·수화물 표기를 뗀다.
///
/// '리바록사반(미분화)' → '리바록사반', '세티리진염산염' → '세티리진', '카페인무수물' → '카페인'.
/// 떼고 나서 2글자보다 짧아지면 떼지 않는다 ('나트륨' 자체가 성분인 경우 등).
pub fn base_ingredient(name: &str) -> String {
    let mut text = _squash(&_PAREN_BRACKET.replace_all(name, ""));
    loop {
        let mut changed = false;
        for suffix in _SALT_SUFFIXES {
            if text.ends_with(suffix) && text.chars().count() - suffix.chars().count() >= 2 {
                text = text[..text.len() - suffix.len()].to_string();
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    text
}

/// 같은 성분(기본 이름이 같음) 중복 적중 한 건.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameIngredientHit {
    pub ingredient: String,
    pub item_names: Vec<String>,
    pub description: String,
    pub source: String,
}

/// 같은 성분(기본 이름이 같음)이 든 약이 2개 이상이면 중복. 복합제도 성분마다 본다 (게보린 + 타이레놀 → 아세트아미노펜).
///
/// 성분을 모르는 약(ingredients가 빔)은 비교하지 않는다. 같은 약 이름은 한 번만 센다.
pub fn find_same_ingredients(items: &[MedItem]) -> Vec<SameIngredientHit> {
    let mut members: HashMap<String, Vec<String>> = HashMap::new();
    for item in items {
        for ingredient in &item.ingredients {
            let key = base_ingredient(ingredient);
            if key.chars().count() < 2 {
                continue;
            }
            let names = members.entry(key).or_default();
            if !names.contains(&item.name) {
                names.push(item.name.clone());
            }
        }
    }
    members
        .into_iter()
        .filter(|(_, names)| names.len() >= 2)
        .map(|(key, names)| SameIngredientHit {
            ingredient: key,
            item_names: names,
            description: SAME_INGREDIENT_NOTE.to_string(),
            source: SAME_INGREDIENT_SOURCE.to_string(),
        })
        .collect()
}

static _PRODUCT_PAREN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(([^()]*)\)").expect("정규식 오류"));
static _KOREAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[가-힣]").expect("정규식 오류"));
static _DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d").expect("정규식 오류"));
static _SPLITTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[,·/]").expect("정규식 오류"));

/// 제품명 괄호 속 성분: '자렐토정15밀리그램(리바록사반)' → ('리바록사반',). 수출명·영어 괄호는 뺀다.
///
/// 성분 칸이 비어 있고 DUR로도 못 얻었을 때만 쓴다 (단일 성분 약만 괄호에 성분을 적는 경우가 많다).
pub fn ingredients_from_name(product_name: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for cap in _PRODUCT_PAREN.captures_iter(product_name) {
        let inner = cap[1].trim();
        if inner.is_empty()
            || inner.contains("수출명")
            || !_KOREAN.is_match(inner)
            || _DIGIT.is_match(inner)
        {
            continue;
        }
        for p in _SPLITTER.split(inner) {
            let p = p.trim();
            if !p.is_empty() {
                found.push(p.to_string());
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for f in found {
        if !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

// REGEX-NOTE: Rust regex 크레이트는 전후방탐색을 지원하지 않아, 원본 `rules/animal_query.py`의
// 아래 패턴을 직접 글자 검사로 대체했다. SQL(`~*`)에 묶는 `SPECIES` 문자열은 원본 그대로 둔다.
// ① `_alone`(개·소·말·오리)의 `(?<![가-힣])…(?=용|$|[^가-힣])`: 앞뒤 글자 경계를 코드로 본다.
// ② `_english`의 `(?<![a-z])…(?![a-z])`: 앞뒤가 영문자가 아닐 때만 본다 (대소문자 무시).
// ③ 고양이 `캣(?!슬)`: 뒤에 '슬'이 오면(뉴캣슬) 고양이가 아니다.
// ④ `_PARTICLE`의 `(?<=[가-힣]{2})`: 조사 앞 두 글자가 한글일 때만 뗀다.
// 동등성은 backend-rs/tests/animal_c.rs의 파싱·경계 테스트로 확인한다.
//! 동물용 약 문장 검색어를 동물 이름과 찾을 낱말로 나누는 규칙.
//!
//! 동물용 약 자료에는 효능·대상 동물 칸이 없어 제품명·성분에 적힌 글자로만 찾는다.
//! Python `rules/animal_query.py`의 대응이다.

use crate::rules::animal_classes::class_ingredients;

/// 동물 → 제품명·성분에서 그 동물을 가리키는 표현. Python `SPECIES`와 같다 (SQL `~*`용, 원본 그대로).
pub static SPECIES: &[(&str, &str)] = &[
    (
        "고양이",
        "고양이|캣(?!슬)|(?<![a-z])(?:cats?|feline|kittens?)(?![a-z])",
    ),
    (
        "개",
        "강아지|애견|반려견|케나인|(?<![가-힣])개(?=용|$|[^가-힣])|(?<![a-z])(?:dogs?|canine|pupp(y|ies))(?![a-z])",
    ),
    (
        "돼지",
        "돼지|양돈|자돈|모돈|(?<![a-z])(?:pigs?|swine|porcine)(?![a-z])",
    ),
    (
        "닭",
        "닭|양계|육계|산란계|뉴캣슬|(?<![a-z])(?:chickens?|poultry)(?![a-z])",
    ),
    (
        "소",
        "송아지|젖소|한우|(?<![가-힣])소(?=용|$|[^가-힣])|(?<![a-z])(?:cattle|bovine|cows?|calf)(?![a-z])",
    ),
    (
        "말",
        "망아지|(?<![가-힣])말(?=용|$|[^가-힣])|(?<![a-z])(?:horses?|equine)(?![a-z])",
    ),
    ("토끼", "토끼|(?<![a-z])(?:rabbits?)(?![a-z])"),
    (
        "오리",
        "(?<![가-힣])오리(?=용|$|[^가-힣])|(?<![a-z])(?:ducks?)(?![a-z])",
    ),
    (
        "물고기",
        "물고기|어류|넙치|광어|(?<![a-z])(?:fish)(?![a-z])",
    ),
];

/// 동물 이름 → SQL `~*`용 정규식. Python `SPECIES[이름]`과 같다.
pub fn species_pattern(species: &str) -> Option<&'static str> {
    SPECIES
        .iter()
        .find(|(name, _)| *name == species)
        .map(|(_, pattern)| *pattern)
}

/// 낱말 전체·본문 부분 검색에 함께 쓰는 동물 규칙.
struct SpeciesRule {
    name: &'static str,
    /// 그대로 들어 있으면 그 동물 (한글 이름·별칭).
    plain: &'static [&'static str],
    /// 앞뒤 글자 경계가 필요 (`_alone`: 개·소·말·오리).
    alone: &'static [&'static str],
    /// 영문 별칭 (앞뒤 영문자 경계, 대소문자 무시).
    english: &'static [&'static str],
}

static SPECIES_RULES: &[SpeciesRule] = &[
    SpeciesRule {
        name: "고양이",
        plain: &["고양이"],
        alone: &[],
        english: &["cat", "cats", "feline", "kitten", "kittens"],
    },
    SpeciesRule {
        name: "개",
        plain: &["강아지", "애견", "반려견", "케나인"],
        alone: &["개"],
        english: &["dog", "dogs", "canine", "puppy", "puppies"],
    },
    SpeciesRule {
        name: "돼지",
        plain: &["돼지", "양돈", "자돈", "모돈"],
        alone: &[],
        english: &["pig", "pigs", "swine", "porcine"],
    },
    SpeciesRule {
        name: "닭",
        plain: &["닭", "양계", "육계", "산란계", "뉴캣슬"],
        alone: &[],
        english: &["chicken", "chickens", "poultry"],
    },
    SpeciesRule {
        name: "소",
        plain: &["송아지", "젖소", "한우"],
        alone: &["소"],
        english: &["cattle", "bovine", "cow", "cows", "calf"],
    },
    SpeciesRule {
        name: "말",
        plain: &["망아지"],
        alone: &["말"],
        english: &["horse", "horses", "equine"],
    },
    SpeciesRule {
        name: "토끼",
        plain: &["토끼"],
        alone: &[],
        english: &["rabbit", "rabbits"],
    },
    SpeciesRule {
        name: "오리",
        plain: &[],
        alone: &["오리"],
        english: &["duck", "ducks"],
    },
    SpeciesRule {
        name: "물고기",
        plain: &["물고기", "어류", "넙치", "광어"],
        alone: &[],
        english: &["fish"],
    },
];

/// 사용자가 붙여 쓰는 다른 이름. Python `_ALIASES`와 같다.
const ALIASES: &[(&str, &str)] = &[
    ("냥이", "고양이"),
    ("야옹이", "고양이"),
    ("멍멍이", "개"),
    ("댕댕이", "개"),
];

/// 약을 가리지 못하는 말. Python `_FILLER`와 같다.
const FILLER: &[&str] = &[
    "동물",
    "동물용",
    "반려동물",
    "약",
    "약품",
    "의약품",
    "제품",
    "치료",
    "치료제",
    "치료약",
    "먹는",
    "먹이는",
    "바르는",
    "쓰는",
    "좋은",
    "추천",
    "추천해줘",
    "알려줘",
    "찾아줘",
    "있는",
    "있을",
    "걸렸을",
    "걸린",
    "때",
    "뭐",
    "뭐야",
    "무슨",
    "어떤",
    "있어",
    "있나요",
];

/// 한글 한 글자인지.
fn is_hangul(ch: char) -> bool {
    ('가'..='힣').contains(&ch)
}

/// 조사일 수 있는 끝 글자를 뗀다. Python `_PARTICLE.sub("", token)`과 같다.
fn strip_particle(token: &str) -> &str {
    const PARTICLES: &[&str] = &[
        "에게", "이", "가", "을", "를", "은", "는", "에", "의", "용", "약",
    ];
    for particle in PARTICLES {
        if let Some(stem) = token.strip_suffix(particle) {
            let mut chars = stem.chars().rev();
            match (chars.next(), chars.next()) {
                (Some(a), Some(b)) if is_hangul(a) && is_hangul(b) => return stem,
                _ => {}
            }
        }
    }
    token
}

/// Python `_FILLER.fullmatch(token)`과 같다 (끝의 `?!.`은 무시).
fn is_filler(token: &str) -> bool {
    let core = token.trim_end_matches(['?', '!', '.']);
    !core.is_empty() && FILLER.contains(&core)
}

/// Python `re.escape`와 같다 (ASCII 특수문자만 `\`로 벗긴다).
fn python_escape(text: &str) -> String {
    const SPECIAL: &[char] = &[
        '(', ')', '[', ']', '{', '}', '?', '*', '+', '-', '|', '^', '$', '\\', '.', '&', '~', '#',
        ' ', '\t', '\n', '\r', '\u{b}', '\u{c}',
    ];
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if SPECIAL.contains(&ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// SQL에 묶은 찾을 낱말을 글자로 되돌린다 (`re.escape`가 붙인 `\`만 뗀다).
fn unescape_word(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some(next) => out.push(next),
                None => out.push(ch),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// 문자 위치를 한 글자 앞으로 옮긴다 (바이트 경계를 지킨다).
fn advance(text: &str, pos: usize) -> usize {
    pos + text[pos..]
        .chars()
        .next()
        .map(|c| c.len_utf8())
        .unwrap_or(1)
}

/// 한 글자 동물 이름 경계. Python `_alone`의 둘러보기와 같다.
fn contains_alone(text: &str, word: &str) -> bool {
    let mut start = 0;
    while let Some(rel) = text[start..].find(word) {
        let pos = start + rel;
        let before_ok = pos == 0 || !text[..pos].chars().next_back().is_some_and(is_hangul);
        let after_ok = match text[pos + word.len()..].chars().next() {
            None => true,
            Some('용') => true,
            Some(ch) => !is_hangul(ch),
        };
        if before_ok && after_ok {
            return true;
        }
        start = advance(text, pos);
    }
    false
}

/// '캣' 뒤에 '슬'이 없으면 고양이 (뉴캣슬 제외). Python `캣(?!슬)`과 같다.
fn contains_cat(text: &str) -> bool {
    let mut start = 0;
    while let Some(rel) = text[start..].find("캣") {
        let pos = start + rel;
        if !text[pos + "캣".len()..].starts_with('슬') {
            return true;
        }
        start = advance(text, pos);
    }
    false
}

/// 영문 별칭 경계 (대소문자 무시). Python `_english`의 둘러보기와 같다.
fn contains_english(text: &str, words: &[&str]) -> bool {
    let lower = text.to_lowercase();
    for word in words {
        let mut start = 0;
        while let Some(rel) = lower[start..].find(*word) {
            let pos = start + rel;
            let before_ok = pos == 0
                || !lower[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch.is_ascii_alphabetic());
            let after_ok = lower[pos + word.len()..]
                .chars()
                .next()
                .is_none_or(|ch| !ch.is_ascii_alphabetic());
            if before_ok && after_ok {
                return true;
            }
            start = advance(&lower, pos);
        }
    }
    false
}

/// 낱말 하나가 동물 이름인지. Python `_species_of`와 같다.
fn species_of_token(token: &str) -> Option<&'static str> {
    for form in [token, strip_particle(token)] {
        let name = ALIASES
            .iter()
            .find(|(alias, _)| *alias == form)
            .map(|(_, species)| *species)
            .unwrap_or(form);
        for rule in SPECIES_RULES {
            if rule.plain.contains(&name) || rule.alone.contains(&name) {
                return Some(rule.name);
            }
        }
        // 고양이 '캣' (뒤에 '슬'이 오면 뉴캣슬이라 아니다 — 낱말 전체 비교라 '캣슬'은 걸러진다).
        if name == "캣" {
            return Some("고양이");
        }
        let lower = name.to_lowercase();
        for rule in SPECIES_RULES {
            if rule.english.contains(&lower.as_str()) {
                return Some(rule.name);
            }
        }
    }
    None
}

/// '고양이 구내염 약' → 동물 고양이, 낱말 ['구내염']. Python `parse_animal_query`와 같다.
#[derive(Debug, Default, Clone)]
pub struct AnimalQuery {
    /// 검색어가 말한 동물의 정규식 (SQL `~*`용).
    pub species: Option<String>,
    /// 제품명·성분에 모두 적혀 있어야 하는 낱말의 정규식.
    pub words: Vec<String>,
    /// 약 종류('항생제')의 성분 정규식 (성분 칸에만 견준다).
    pub classes: Vec<String>,
}

/// '고양이 구내염 약' → 동물 고양이, 낱말 ['구내염']. Python `parse_animal_query`와 같다.
pub fn parse_animal_query(query: &str) -> AnimalQuery {
    let mut named: Vec<&'static str> = Vec::new();
    let mut words = Vec::new();
    let mut classes = Vec::new();
    for token in query.split(|ch: char| ch.is_whitespace() || ch == ',') {
        if token.is_empty() {
            continue;
        }
        if let Some(species) = species_of_token(token) {
            named.push(species);
        } else if let Some(pattern) = class_ingredients(token) {
            classes.push(pattern);
        } else if !is_filler(token) {
            // 조사일 수 있는 끝 글자는 뗀 것으로 찾는다 ('구내염이' → '구내염').
            words.push(python_escape(strip_particle(token)));
        }
    }
    // 같은 동물은 한 번만 (질문에 나온 순서대로).
    let mut seen: Vec<&'static str> = Vec::new();
    let mut patterns = Vec::new();
    for species in named {
        if !seen.contains(&species) {
            seen.push(species);
            if let Some(pattern) = species_pattern(species) {
                patterns.push(pattern);
            }
        }
    }
    AnimalQuery {
        species: if patterns.is_empty() {
            None
        } else {
            Some(patterns.join("|"))
        },
        words,
        classes,
    }
}

/// SQL용 종 패턴(`species`, `|`로 이은 것)이 본문에 적힌 동물을 가리키는지.
/// Python `search_animal_words`의 종 조건과 같다.
pub fn species_query_mentioned(joined: &str, text: &str) -> bool {
    SPECIES.iter().any(|(name, pattern)| {
        (joined == *pattern
            || joined.starts_with(&format!("{pattern}|"))
            || joined.ends_with(&format!("|{pattern}"))
            || joined.contains(&format!("|{pattern}|")))
            && species_mentioned(name, text)
    })
}

/// 본문에 그 동물이 적혀 있는지 (SQL `~*` 종 조건과 같은 뜻). 대소문자를 무시한다.
pub fn species_mentioned(species: &str, text: &str) -> bool {
    let Some(rule) = SPECIES_RULES.iter().find(|r| r.name == species) else {
        return false;
    };
    rule.plain.iter().any(|w| text.contains(w))
        || (rule.name == "고양이" && contains_cat(text))
        || rule.alone.iter().any(|w| contains_alone(text, w))
        || contains_english(text, rule.english)
}

/// SQL에 묶은 찾을 낱말이 본문에 적혀 있는지 (`~*`, 대소문자 무시).
/// Python `search_animal_words`의 낱말 조건과 같다.
pub fn word_mentioned(pattern: &str, text: &str) -> bool {
    let lit = unescape_word(pattern).to_lowercase();
    text.to_lowercase().contains(&lit)
}

//! 식약처 약 설명서·백과사전: 물은 항목 고르기, 항목 줄이기.
//!
//! Python `services/chat_tools/labels.py`의 대응이다.

use std::sync::LazyLock;

use regex::Regex;

use crate::providers::drug_label::DrugLabel;
use crate::rules::chat_guard::food::FOOD_WORDS;
use crate::schemas::chat::{LabelSource, WebSource};

use super::base::{ToolContext, ToolResult, is_other_drug, loose_rules};

// 질문에 나온 말 → 보여 줄 약 설명서 항목 (맞는 것이 없으면 `_DEFAULT_TOPICS`).
pub static _TOPICS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    vec![
        (
            Regex::new("부작용|이상\\s*반응").expect("고정 정규식"),
            "부작용",
        ),
        (
            Regex::new("같이|함께|상호|병용").expect("고정 정규식"),
            "상호작용",
        ),
        // 술·음식 주의는 e약은요·허가정보에서 주의사항·상호작용에 들어 있다.
        (
            Regex::new("음식|술|음주|자몽|우유|커피").expect("고정 정규식"),
            "주의사항",
        ),
        (
            Regex::new("음식|술|음주|자몽|우유|커피").expect("고정 정규식"),
            "상호작용",
        ),
        (
            Regex::new("주의|조심|금기|피해|임신|수유|어린이|노인").expect("고정 정규식"),
            "주의사항",
        ),
        // '탁센 뭐야?'처럼 약을 통째로 물으면 효능만이 아니라 기본 항목
        // (효능·부작용·주의사항)을 넘긴다 (효능만 넘기면 답이 한 줄로 끝남).
        (Regex::new("효능|효과|어디에").expect("고정 정규식"), "효능"),
        (
            Regex::new("먹는\\s*법|복용|용법|용량|몇|언제|하루").expect("고정 정규식"),
            "사용법",
        ),
        (Regex::new("보관").expect("고정 정규식"), "보관법"),
    ]
});
pub const _DEFAULT_TOPICS: &[&str] = &["효능", "사용법", "부작용", "주의사항", "상호작용"];
// 항목 하나에서 AI에게 넘길 최대 글자 수 (허가정보 주의사항은 수천 자라 4B 모델
// 문맥에 맞게 자른다).
pub const _SECTION_LIMIT: usize = 600;
// 약을 통째로 물을 때 항목마다 넘길 글자 수.
pub const _OVERVIEW_LIMITS: &[(&str, usize)] = &[
    ("효능", 200),
    ("사용법", 200),
    ("부작용", 750),
    ("주의사항", 750),
    ("상호작용", 400),
];
// 번호 항목마다 앞부분만 남길 항목.
pub const _COMPACT_TOPICS: &[&str] = &["부작용", "주의사항"];
pub const _OVERVIEW_ITEM: usize = 80;

fn _overview_limit(section_type: &str) -> usize {
    _OVERVIEW_LIMITS
        .iter()
        .find(|(t, _)| *t == section_type)
        .map(|(_, n)| *n)
        .unwrap_or(_SECTION_LIMIT)
}

/// 질문이 콕 집어 물은 항목 (부작용·상호작용 등). 없으면 빈 목록.
pub fn asked_topics(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (pattern, section_type) in _TOPICS.iter() {
        if pattern.is_match(text) && !out.iter().any(|t| t == section_type) {
            out.push(section_type.to_string());
        }
    }
    out
}

/// 약을 통째로 묻는지: 항목을 콕 집지 않았거나 효능(효과)만 물었다.
pub fn whole_drug_question(text: &str) -> bool {
    let topics = asked_topics(text);
    topics.is_empty() || topics == ["효능"]
}

/// 찾은 자료에 이 항목이 없으면 다음 자료를 더 찾는다: 콕 집어 물었으면 그 항목,
/// 통째로 물었으면 효능·부작용.
pub fn _needed_topics(question: &str) -> Vec<String> {
    if whole_drug_question(question) {
        vec!["효능".to_string(), "부작용".to_string()]
    } else {
        asked_topics(question)
    }
}

pub fn _topics(text: &str) -> Vec<String> {
    if loose_rules() || whole_drug_question(text) {
        _DEFAULT_TOPICS.iter().map(|t| t.to_string()).collect()
    } else {
        asked_topics(text)
    }
}

// 도구 결과에 그 항목 내용이 있는지 보는 말 ('이 자료에는 부작용 항목이 없습니다'
// 줄은 빼고 본다). 부작용만 본다: 실제로 지어낸 사례가 부작용이었고, 상호작용·음식·
// 먹는 법은 다른 도구 결과가 다른 말을 써서 낱말로 판단하면 있는 자료도 없다고 보게 된다.
pub static _TOPIC_EVIDENCE: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    vec![(
        Regex::new("부작용|이상\\s*반응").expect("고정 정규식"),
        "부작용",
    )]
});
pub static _NO_SECTION_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(?m)^.*항목이 없습니다\\.?$").expect("고정 정규식"));

/// 질문이 콕 집어 물은 항목 중 도구 결과에 내용이 전혀 없는 것.
pub fn missing_topics(question: &str, observation: &str) -> Vec<String> {
    let text = _NO_SECTION_LINE.replace_all(observation, "");
    asked_topics(question)
        .into_iter()
        .filter(|t| {
            _TOPIC_EVIDENCE
                .iter()
                .any(|(pat, topic)| topic == t && !pat.is_match(&text))
        })
        .collect()
}

// 번호 항목의 시작 ('1) ', '12) ', '4. 일반적 주의') — 앞에 공백이나 줄바꿈이 있을 때만.
static _ITEM_START_AT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("\\d{1,2}[).]\\s").expect("고정 정규식"));

fn _item_pieces(text: &str) -> Option<Vec<String>> {
    let mut heads: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let Some(m) = _ITEM_START_AT.find(&text[i..]) else {
            break;
        };
        let at = i + m.start();
        // 앞에 공백이나 줄바꿈(또는 맨 앞)일 때만 항목 시작으로 본다.
        if at == 0
            || text[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_whitespace())
        {
            heads.push(at);
        }
        i += m.end().max(1);
    }
    if heads.is_empty() {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    for (n, at) in heads.iter().enumerate() {
        let end = heads.get(n + 1).copied().unwrap_or(text.len());
        out.push(text[*at..end].to_string());
    }
    Some(out)
}

// 괄호 속 영어 ('(galactose intolerance)') — 같은 말을 한국어로 이미 적었으므로 뺀다.
pub static _ENGLISH_NOTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("\\s*\\([A-Za-z][^)가-힣]*\\)").expect("고정 정규식"));
// 항목을 자를 때 쓰는 끊는점. 숫자 속 마침표('0.02')는 `compact_items`가 직접
// 걸러낸다 (`regex`는 전방탐색을 못 써서 패턴에 못 넣음).
pub static _ITEM_BREAK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(",|ㆍ|\\.").expect("고정 정규식"));

/// 번호 항목마다 앞부분(`per_item`자)만 남긴다. 쉼표·마침표에서 끊어 숫자가
/// 잘리지 않게 한다. 번호 항목이 없는 글은 그대로 둔다.
pub fn compact_items(text: &str, per_item: usize) -> String {
    let Some(pieces) = _item_pieces(text) else {
        return text.to_string();
    };
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new("\\s+").expect("고정 정규식"));
    let mut out: Vec<String> = Vec::new();
    for piece in pieces {
        let mut piece = SPACES
            .replace_all(&_ENGLISH_NOTE.replace_all(&piece, ""), " ")
            .trim()
            .to_string();
        if piece.chars().count() > per_item {
            let cut: String = piece.chars().take(per_item).collect();
            // 쉼표·가운뎃점·마침표에서 끊는다 (숫자 속 마침표 '0.02'는 빼고).
            let mut ends: Vec<usize> = Vec::new();
            let cut_chars: Vec<char> = cut.chars().collect();
            for (n, c) in cut_chars.iter().enumerate() {
                if *c == ',' || *c == 'ㆍ' {
                    ends.push(n);
                } else if *c == '.' {
                    let next = cut_chars.get(n + 1).copied().unwrap_or(' ');
                    if !next.is_ascii_digit() {
                        ends.push(n);
                    }
                }
            }
            let end = ends.last().copied().unwrap_or(0);
            piece = if end > per_item / 3 {
                cut_chars[..end].iter().collect()
            } else {
                match cut.rfind(' ') {
                    Some(at) => cut[..at].to_string(),
                    None => cut,
                }
            };
            // 괄호 안에서 끊기면 괄호 앞에서 끊는다.
            let open = piece.rfind('(').map(|i| i as i64).unwrap_or(-1);
            let close = piece.rfind(')').map(|i| i as i64).unwrap_or(-1);
            if open > close {
                piece = piece[..open as usize].to_string();
            }
            piece = piece.trim_end_matches([' ', ',', '.']).to_string() + " …";
        }
        if !piece.is_empty() {
            out.push(piece);
        }
    }
    out.join("\n")
}

/// 문장 끝에서 자른다 (숫자가 잘려 다른 숫자처럼 보이지 않도록).
pub fn shorten(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let cut: Vec<char> = text.chars().take(limit).collect();
    // ". "·".\n"·"다."·"\n" 중 가장 뒤에 나온 것의 시작점. '다.'는 '다'까지만 남긴다.
    let mut end: Option<usize> = None;
    for (n, c) in cut.iter().enumerate() {
        if *c == '\n'
            || (*c == '.' && matches!(cut.get(n + 1), Some(' ') | Some('\n')))
            || (*c == '다' && cut.get(n + 1) == Some(&'.'))
        {
            end = Some(n);
        }
    }
    let head: String = match end {
        Some(n) if n > limit / 3 => cut[..=n].iter().collect(),
        _ => match cut.iter().rposition(|c| *c == ' ') {
            Some(at) => cut[..at].iter().collect(),
            None => cut.iter().collect(),
        },
    };
    head.trim_end().to_string() + " …(이하 생략)"
}

/// 질문에 맞는 항목 줄과 실제로 넣은 항목. 물은 항목이 없으면 없다고 적는다
/// (식약처 설명서·우리 약 정보 공통).
pub fn _section_lines(
    section_of: &dyn Fn(&str) -> String,
    question: &str,
) -> (Vec<String>, Vec<String>) {
    let mut lines: Vec<String> = Vec::new();
    let mut shown: Vec<String> = Vec::new();
    let overview = loose_rules() || whole_drug_question(question);
    for section_type in _topics(question) {
        let body = section_of(&section_type);
        if !body.is_empty() {
            let text = if overview {
                let body = if _COMPACT_TOPICS.contains(&section_type.as_str()) {
                    compact_items(&body, _OVERVIEW_ITEM)
                } else {
                    body
                };
                shorten(&body, _overview_limit(&section_type))
            } else {
                shorten(&body, _SECTION_LIMIT)
            };
            lines.push(format!("- {section_type}: {text}"));
            shown.push(section_type);
        } else {
            lines.push(format!(
                "- {section_type}: 이 자료에는 {section_type} 항목이 없습니다."
            ));
        }
    }
    (lines, shown)
}

// 마약류 구분 값(식약처 허가정보) → 사용자가 알아보는 말.
pub const NARCOTIC_MARK: &str = "마약류(";

/// '향정' → '마약류(향정신성의약품)'. 마약류가 아니거나 모르면 빈 글.
pub fn narcotic_label(kind: Option<&str>) -> String {
    let kind = kind.unwrap_or("").trim();
    if kind.is_empty() {
        return String::new();
    }
    let name = match kind {
        "향정" => "향정신성의약품",
        "마약" => "마약",
        "대마" => "대마",
        other => other,
    };
    format!("{NARCOTIC_MARK}{name})")
}

// 함께 찾은 다른 제품 줄의 이름표.
pub const OTHER_PRODUCTS: &str =
    "따로 허가된 다른 제품(같은 약이 아니고, 위 설명서는 이 제품들 것이 아님)";

/// 찾은 약 설명서 중 첫 제품의, 질문에 맞는 항목만 AI에게 넘긴다.
pub fn _label_result(labels: &[DrugLabel], question: &str) -> ToolResult {
    let label = &labels[0];
    let (body_lines, shown) = _section_lines(&|t| label.section(t), question);
    let mut lines = vec![format!(
        "[{}] {} ({})",
        label.source, label.product_name, label.company_name
    )];
    lines.extend(body_lines);
    if !label.narcotic.as_deref().unwrap_or("").is_empty() {
        lines.insert(
            1,
            format!(
                "- 마약류 구분: {} (식약처 허가정보)",
                narcotic_label(label.narcotic.as_deref())
            ),
        );
    }
    if !label.ingredients.is_empty() {
        lines.insert(1, format!("- 성분: {}", label.ingredients.join(", ")));
    }
    if labels.len() > 1 {
        let others: Vec<String> = labels[1..]
            .iter()
            .map(|lb| {
                if lb.cancelled.is_empty() {
                    lb.product_name.clone()
                } else {
                    format!("{} (허가 {})", lb.product_name, lb.cancelled)
                }
            })
            .collect();
        lines.push(format!("- {OTHER_PRODUCTS}: {}", others.join(", ")));
    }
    let sources: Vec<LabelSource> = shown
        .into_iter()
        .map(|section_type| LabelSource {
            product_name: label.product_name.clone(),
            section_type,
            source: label.source.clone(),
            url: label.url.clone(),
            quote: None,
        })
        .collect();
    let notices = if label.cancelled.is_empty() {
        Vec::new()
    } else {
        vec![crate::rules::chat_guard::audience::cancelled_note(
            &label.product_name,
            &label.cancelled,
            label.cancelled_date.as_deref(),
        )]
    };
    ToolResult {
        observation: lines.join("\n"),
        label_sources: sources,
        prescription: label.prescription,
        notices,
        ..Default::default()
    }
}

static _STRIP_PARTICLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(이랑|랑|하고|와|과|은|는|이|가|을|를|도)$").expect("고정 정규식")
});

/// 식약처 약 설명서 (의약품 제품 허가정보 → DUR → e약은요).
/// 부작용·상호작용까지 있는 공식 자료다.
pub fn lookup_drug_label(ctx: &ToolContext) -> ToolResult {
    // 약 이름이 아닌 음식 낱말은 식약처 약 이름 검색에 넣지 않는다.
    let query: String = ctx
        .search_text
        .split_whitespace()
        .filter(|w| {
            let base = _STRIP_PARTICLE.replace(w, "").to_string();
            !FOOD_WORDS.iter().any(|f| *f == base)
        })
        .collect::<Vec<_>>()
        .join(" ");
    let question = if ctx.last_question.is_empty() {
        ctx.asked()
    } else {
        ctx.last_question.clone()
    };
    let (labels, failed) = if query.is_empty() {
        (Vec::new(), false)
    } else {
        let found = ctx.label.lookup(&query, 3, &_needed_topics(&question));
        let kept: Vec<DrugLabel> = found
            .labels
            .into_iter()
            .filter(|lb| !is_other_drug(ctx, &lb.product_name, &lb.ingredients))
            .collect();
        (kept, found.failed)
    };
    ctx.found_labels
        .lock()
        .expect("잠금 오류")
        .extend(labels.clone());
    if labels.is_empty() {
        ToolResult {
            lookup_failed: failed,
            ..Default::default()
        }
    } else {
        _label_result(&labels, &question)
    }
}

// 백과사전 제목이 제품 이름인지 ('알비스톨정 5mg(…) - 네이버 지식백과').
static _PRODUCT_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("^[가-힣A-Za-z\\-]+?(?:정|캡슐|시럽|과립|액)").expect("고정 정규식")
});

fn _product_title_prefix(title: &str) -> Option<String> {
    let m = _PRODUCT_TITLE.find(title)?;
    let after = title[m.end()..].chars().next();
    if after.is_none_or(|c| c.is_whitespace() || c.is_ascii_digit() || c == '(') {
        Some(m.as_str().to_string())
    } else {
        None
    }
}

// 증상 카드·비교 질문 자료가 같이 쓰는 한 항목 길이 (시험값 300).
pub const CARD_WHOLE: usize = 300; // 이 길이 이하면 통째로
pub const CARD_CUT_NOTE: &str = " (뒷부분 줄임 — 전체는 근거 카드)";

/// 한 항목: 짧으면 통째로, 길면 번호 항목마다 앞머리만, 그래도 길면 문장
/// 끝에서 자르고 줄였다고 적는다.
pub fn card_section(body: &str) -> String {
    let body = body.trim();
    if body.chars().count() <= CARD_WHOLE {
        return body.to_string();
    }
    let text = compact_items(body, _OVERVIEW_ITEM);
    let text = if text.chars().count() > CARD_WHOLE {
        shorten(&text, CARD_WHOLE)
            .strip_suffix(" …(이하 생략)")
            .unwrap_or(&text)
            .to_string()
    } else {
        text
    };
    text + CARD_CUT_NOTE
}

// 설명서 주의사항 문장을 끝맺는 말로 가른다: 먹지 말라는 문장 / 먹기 전에 상의하라는 문장.
static _CAUTION_BAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?:복용|사용|투여|투약|섭취)하지\\s*(?:마십시오|마세요|말\\s*것|말\\s*아야)")
        .expect("고정 정규식")
});
static _CAUTION_ASK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("상의(?:하십시오|하세요|할\\s*것|해야)").expect("고정 정규식"));
fn _caution_sentences(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut start = 0;
    // `regex`는 전후방탐색을 못 써서 직접 나눈다: 줄바꿈·'마침표+공백'·'다./요./오. 뒤 글자'.
    let chars: Vec<(usize, char)> = body.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (at, c) = chars[i];
        let boundary = if c == '\n' {
            Some(at + 1)
        } else if (c == '.' || c == '。')
            && matches!(chars.get(i + 1), Some((_, n)) if n.is_whitespace())
        {
            let mut j = i + 1;
            while j < chars.len() && chars[j].1.is_whitespace() {
                j += 1;
            }
            Some(if j < chars.len() {
                chars[j].0
            } else {
                body.len()
            })
        } else if c == '.'
            && i >= 2
            && matches!(chars[i - 1].1, '다' | '요' | '오')
            && matches!(chars.get(i + 1), Some((_, n)) if !n.is_whitespace() && !n.is_ascii_digit())
        {
            Some(at + 1)
        } else {
            None
        };
        if let Some(end) = boundary {
            let piece = body[start..at + c.len_utf8()].trim().to_string();
            if !piece.is_empty() {
                out.push(piece);
            }
            start = end;
            while start < body.len() && !body.is_char_boundary(start) {
                start += 1;
            }
            i = chars
                .iter()
                .position(|(a, _)| *a >= start)
                .unwrap_or(chars.len());
        } else {
            i += 1;
        }
    }
    let tail = body[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

/// 주의사항에서 '먹으면 안 되는 사람' / '먹기 전에 상의할 사람' 문장만 나눠
/// 담는다 (문장은 원문 그대로). 한 덩어리로 넘기면 작은 모델이 '복용하지
/// 마십시오'와 '…는 상의하십시오'를 섞어 잘못 말했음. 그 밖의 주의는 넣지
/// 않음 — 증상 답은 약 여러 개를 견주는 일이라 카드를 옮기다 끊겼음.
pub fn caution_fields(body: &str) -> Vec<(String, String)> {
    let mut ban: Vec<String> = Vec::new();
    let mut ask: Vec<String> = Vec::new();
    for sentence in _caution_sentences(body) {
        if _CAUTION_BAN.is_match(&sentence) {
            ban.push(sentence);
        } else if _CAUTION_ASK.is_match(&sentence) {
            ask.push(sentence);
        }
    }
    [("먹으면 안 되는 사람", ban), ("먹기 전에 상의할 사람", ask)]
        .into_iter()
        .filter(|(_, part)| !part.is_empty())
        .map(|(label, part)| (format!("주의사항({label})"), card_section(&part.join(" "))))
        .collect()
}

/// 백과사전(네이버 지식백과·위키백과) 검색. 확인되지 않은 정보로 취급한다.
pub fn search_encyclopedia(ctx: &ToolContext) -> ToolResult {
    let results = ctx.web.search(&ctx.search_text, ctx.web_max_results);
    let kept: Vec<_> = results
        .into_iter()
        .filter(|r| match _product_title_prefix(&r.title) {
            // 제품 글이면 질문한 약인지 본다.
            Some(prefix) => !is_other_drug(ctx, &prefix, &[]),
            None => true,
        })
        .collect();
    let text = kept
        .iter()
        .map(|r| format!("- {}: {}", r.title, r.snippet))
        .collect::<Vec<_>>()
        .join("\n");
    ToolResult {
        observation: text,
        web_sources: kept
            .into_iter()
            .map(|r| WebSource {
                title: r.title,
                url: r.url,
            })
            .collect(),
        ..Default::default()
    }
}

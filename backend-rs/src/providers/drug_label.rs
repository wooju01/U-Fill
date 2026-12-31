//! 식약처 약 설명서 조회. Python `providers/drug_label/`의 대응이다.
//!
//! 우리 약 데이터에 근거가 없을 때 백과사전보다 먼저 쓴다. 식약처 공식 자료라
//! 부작용·상호작용까지 항목별로 얻을 수 있다.
//! - e약은요(의약품개요정보): 일반의약품 위주. 항목이 나뉘어 있어 깔끔하다.
//! - 의약품 제품 허가정보: 전문의약품까지 허가된 약 전부. 사용상의 주의사항 전문.
//!
//! 질문에서 뽑은 약 이름 후보마다 허가정보 → DUR → e약은요 순서로 찾고,
//! 물어본 항목(`need`)이 모자라면 다음 자료에서 같은 약을 더 찾는다.
//! 키가 없으면 빈 목록 + 실패 표시, 실키는 없어 실행하지 않았다 (mock-only).

use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;

use super::public_data::{
    FetchedDrug,
    dur::{self, DurApiClient},
    e_drug,
};
use crate::config::Settings;

pub const E_DRUG_SOURCE: &str = "식약처 e약은요";
pub const PERMIT_SOURCE: &str = "식약처 의약품 제품 허가정보";
/// 의약품안전나라 약 상세 화면 (품목기준코드).
pub const DETAIL_URL: &str = "https://nedrug.mfds.go.kr/pbp/CCBBB01/getItemDetail?itemSeq={}";

/// 항목 종류 (e약은요 기준). 허가정보도 이 이름으로 맞춘다.
pub const SECTION_TYPES: &[&str] = &["효능", "사용법", "주의사항", "상호작용", "부작용", "보관법"];

#[derive(Debug, Clone)]
pub struct LabelSection {
    pub section_type: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct DrugLabel {
    pub product_name: String,
    pub company_name: String,
    /// `"식약처 e약은요"` / `"식약처 의약품 제품 허가정보"`.
    pub source: String,
    /// 의약품안전나라 상세 화면.
    pub url: String,
    pub sections: Vec<LabelSection>,
    /// 전문의약품인지 (허가정보의 `ETC_OTC_CODE`).
    pub prescription: bool,
    /// DB 저장용 (채팅에서 찾은 약을 우리 약 데이터에 넣을 때). 없으면 저장하지 않는다.
    pub item_code: String,
    pub image_url: Option<String>,
    /// 전문의약품 / 일반의약품 (허가정보).
    pub etc_otc: String,
    /// 마약류 구분. 빈 값이면 마약류 아님, `None`이면 모름 (e약은요·DUR).
    pub narcotic: Option<String>,
    /// 주성분 이름 (허가정보 `MATERIAL_NAME`·DUR 품목정보).
    pub ingredients: Vec<String>,
    /// e약은요 수정일.
    pub updated_at: Option<chrono::NaiveDate>,
    /// 허가가 살아 있지 않으면 그 상태 (`취하`·`취소`·`유효기간만료`, 허가정보만).
    pub cancelled: String,
    /// 그 날짜 `'YYYYMMDD'`.
    pub cancelled_date: Option<String>,
}

impl DrugLabel {
    /// 같은 종류 항목을 이어 붙인 글. 없으면 빈 글.
    pub fn section(&self, section_type: &str) -> String {
        self.sections
            .iter()
            .filter(|s| s.section_type == section_type)
            .map(|s| s.body.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// `lookup` 결과. `failed`면 식약처가 제때 답하지 않아 '없는 약'인지 알 수 없다.
#[derive(Debug, Clone, Default)]
pub struct LabelList {
    pub labels: Vec<DrugLabel>,
    pub failed: bool,
}

#[derive(Debug, Clone)]
pub struct CancelledPermit {
    /// 허가가 살아 있지 않은 약의 제품명.
    pub product_name: String,
    /// `취하` / `취소` / `유효기간만료`.
    pub state: String,
    /// `'YYYYMMDD'`.
    pub date: Option<String>,
}

/// 허가정보를 제품명으로 찾은 결과: 살아 있는 약의 설명서 + 끝난 약의 이름.
#[derive(Debug, Clone, Default)]
pub struct PermitSearch {
    pub labels: Vec<DrugLabel>,
    pub cancelled: Vec<CancelledPermit>,
}

/// 약 봉투 공공 API 조회가 알게 된 허가 상태.
#[derive(Debug, Clone, Default)]
pub struct PermitReport {
    pub cancelled: Vec<CancelledPermit>,
    /// 허가정보가 제때 답한 검색어 (여기 없으면 '없는 약'이라고 말할 수 없다).
    pub answered: HashSet<String>,
    /// 시간이 모자라 다 찾아보지 못함 (이때도 '없는 약'이라고 말할 수 없다).
    pub timed_out: bool,
}

/// HTML/XML 태그·기호를 지우고 줄마다 공백을 정리한다.
pub fn clean_text(value: Option<&str>) -> String {
    static CDATA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"<!\[CDATA\[(.*?)\]\]>").expect("정규식 오류"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("정규식 오류"));
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("정규식 오류"));
    let Some(value) = value else {
        return String::new();
    };
    let text = CDATA.replace_all(value, "$1");
    let text = TAG.replace_all(&text, "\n");
    let text = html_unescape(&text);
    text.split('\n')
        .map(|line| SPACES.replace_all(line, " ").trim().to_string())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 흔한 HTML 기호만 푼다 (새 의존 없이).
fn html_unescape(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}

/// e약은요 필드 → 항목 종류 (같은 종류가 여럿이면 순서대로 이어 붙인다).
const E_DRUG_FIELDS: &[(&str, &str)] = &[
    ("efcyQesitm", "효능"),
    ("useMethodQesitm", "사용법"),
    ("atpnWarnQesitm", "주의사항"),
    ("atpnQesitm", "주의사항"),
    ("intrcQesitm", "상호작용"),
    ("seQesitm", "부작용"),
    ("depositMethodQesitm", "보관법"),
];

/// 공공데이터 응답의 `body.items`를 꺼낸다 (`{"item": {...}}`로 한 번 더 감싼 형식도 처리).
fn items_of(data: &serde_json::Value) -> Vec<serde_json::Value> {
    let mut items = data
        .get("body")
        .and_then(|b| b.get("items"))
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    if let Some(obj) = items.as_object() {
        items = obj.get("item").cloned().unwrap_or(serde_json::Value::Null);
    }
    match items {
        serde_json::Value::Array(arr) => arr
            .into_iter()
            .map(|i| {
                i.get("item")
                    .filter(|inner| inner.is_object())
                    .cloned()
                    .unwrap_or(i)
            })
            .collect(),
        serde_json::Value::Object(_) => vec![items],
        _ => Vec::new(),
    }
}

fn detail_url(item_seq: &str) -> String {
    DETAIL_URL.replacen("{}", item_seq, 1)
}

pub fn parse_e_drug(data: &serde_json::Value) -> Vec<DrugLabel> {
    let mut labels = Vec::new();
    for item in items_of(data) {
        // e약은요는 camelCase (`itemName`). 허가정보(`ITEM_NAME`)와 다르다.
        let name = clean_text(item.get("itemName").and_then(|v| v.as_str()));
        let sections: Vec<LabelSection> = E_DRUG_FIELDS
            .iter()
            .filter_map(|(field, section_type)| {
                let body = clean_text(item.get(field).and_then(|v| v.as_str()));
                if body.is_empty() {
                    None
                } else {
                    Some(LabelSection {
                        section_type: section_type.to_string(),
                        body,
                    })
                }
            })
            .collect();
        if name.is_empty() || sections.is_empty() {
            continue;
        }
        let seq = item
            .get("itemSeq")
            .map(|v| match v {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        labels.push(DrugLabel {
            product_name: name,
            company_name: clean_text(item.get("entpName").and_then(|v| v.as_str())),
            source: E_DRUG_SOURCE.to_string(),
            url: detail_url(&seq),
            sections,
            prescription: false,
            item_code: seq,
            image_url: item
                .get("itemImage")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            etc_otc: String::new(),
            narcotic: None,
            ingredients: Vec::new(),
            updated_at: e_drug::parse_date(item.get("updateDe").and_then(|v| v.as_str()))
                .or_else(|| e_drug::parse_date(item.get("openDe").and_then(|v| v.as_str()))),
            cancelled: String::new(),
            cancelled_date: None,
        });
    }
    labels
}

static ARTICLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<ARTICLE\s+title="([^"]*)"[^>]*?(?:/>|>(.*?)</ARTICLE>)"#).expect("정규식 오류")
});
static ARTICLE_TYPES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            Regex::new(r"이상\s*반응|부작용|즉각\s*중지").expect("정규식 오류"),
            "부작용",
        ),
        (
            Regex::new(r"상호\s*작용|다음의\s*약").expect("정규식 오류"),
            "상호작용",
        ),
        (
            Regex::new(r"보관|취급|저장").expect("정규식 오류"),
            "보관법",
        ),
    ]
});
static TOGETHER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"상호\s*작용|병용|함께\s*(?:복용|투여)|약물을\s*복용|알코올을\s*투여")
        .expect("정규식 오류")
});

/// 허가정보 XML 문서(`EE`/`UD`/`NB`)를 항목으로 나눈다.
/// 조 제목에 내용이 들어 있는 경우가 많아 제목도 본문으로 쓴다.
pub fn parse_permit_doc(doc: Option<&str>, default_type: &str) -> Vec<LabelSection> {
    let Some(doc) = doc else {
        return Vec::new();
    };
    let articles: Vec<(String, String)> = ARTICLE
        .captures_iter(doc)
        .map(|c| {
            (
                clean_text(Some(&c[1])),
                clean_text(c.get(2).map(|m| m.as_str())),
            )
        })
        .collect();
    if articles.is_empty() {
        let body = clean_text(Some(doc));
        return if body.is_empty() {
            Vec::new()
        } else {
            vec![LabelSection {
                section_type: default_type.to_string(),
                body,
            }]
        };
    }
    let mut sections = Vec::new();
    for (title, body) in &articles {
        let text = format!("{title} {body}").trim().to_string();
        if text.is_empty() {
            continue;
        }
        let section_type = if default_type == "주의사항" {
            ARTICLE_TYPES
                .iter()
                .find(|(p, _)| p.is_match(title))
                .map(|(_, t)| *t)
                .unwrap_or("주의사항")
        } else {
            default_type
        };
        sections.push(LabelSection {
            section_type: section_type.to_string(),
            body: text,
        });
    }
    if default_type == "주의사항"
        && !sections.iter().any(|s| s.section_type == "상호작용")
        && let together = together_lines(&articles)
        && !together.is_empty()
    {
        sections.push(LabelSection {
            section_type: "상호작용".to_string(),
            body: together,
        });
    }
    sections
}

/// '상호작용' 조가 없는 설명서에서 같이 먹는 약 이야기가 든 줄을 원문 그대로 모은다.
fn together_lines(articles: &[(String, String)]) -> String {
    static HEAD_NUM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\d+\.\s*").expect("정규식 오류"));
    let mut lines = Vec::new();
    for (title, body) in articles {
        let head = HEAD_NUM.replace(title, "");
        for line in body.split('\n') {
            if TOGETHER.is_match(line) && line.len() > 10 {
                if head.contains("사람") || head.contains("환자") {
                    lines.push(format!("{head}: {line}"));
                } else {
                    lines.push(line.to_string());
                }
            }
        }
    }
    lines.join("\n")
}

/// 허가 상태 (`CANCEL_NAME`). 이 값이 아니면 취소·취하·유효기간만료된 약.
pub const ACTIVE_PERMIT: &str = "정상";

fn cancel_state(item: &serde_json::Value) -> String {
    let state = clean_text(item.get("CANCEL_NAME").and_then(|v| v.as_str()));
    if state == ACTIVE_PERMIT {
        String::new()
    } else {
        state
    }
}

fn cancel_date(item: &serde_json::Value) -> Option<String> {
    static NON_DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\D").expect("정규식 오류"));
    let raw = item.get("CANCEL_DATE").map(|v| match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    });
    let day: String = NON_DIGIT
        .replace_all(&raw.unwrap_or_default(), "")
        .into_owned();
    if day.len() == 8 { Some(day) } else { None }
}

/// 허가정보 응답에서 허가가 끝난 약의 이름·상태·날짜.
pub fn parse_cancelled(data: &serde_json::Value) -> Vec<CancelledPermit> {
    let mut found = Vec::new();
    for item in items_of(data) {
        let name = clean_text(item.get("ITEM_NAME").and_then(|v| v.as_str()));
        let state = cancel_state(&item);
        if !name.is_empty() && !state.is_empty() {
            found.push(CancelledPermit {
                product_name: name,
                state,
                date: cancel_date(&item),
            });
        }
    }
    found
}

/// 허가정보 `MATERIAL_NAME` → 주성분 이름들 (순서 유지, 중복 제거).
pub fn permit_ingredients(material: Option<&str>) -> Vec<String> {
    let mut names = Vec::new();
    for block in material.unwrap_or("").split(';') {
        for cell in block.split('|') {
            if let Some((key, value)) = cell.split_once(':')
                && key.trim() == "성분명"
                && !value.trim().is_empty()
            {
                let name = value.trim().to_string();
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    names
}

/// 허가정보 응답 → 설명서. `active_only`면 허가가 살아 있는 약만.
pub fn parse_permit(data: &serde_json::Value, active_only: bool) -> Vec<DrugLabel> {
    let mut labels = Vec::new();
    for item in items_of(data) {
        let cancelled = cancel_state(&item);
        if active_only && !cancelled.is_empty() {
            continue;
        }
        let name = clean_text(item.get("ITEM_NAME").and_then(|v| v.as_str()));
        let sections: Vec<LabelSection> = [
            parse_permit_doc(item.get("EE_DOC_DATA").and_then(|v| v.as_str()), "효능"),
            parse_permit_doc(item.get("UD_DOC_DATA").and_then(|v| v.as_str()), "사용법"),
            parse_permit_doc(item.get("NB_DOC_DATA").and_then(|v| v.as_str()), "주의사항"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if name.is_empty() || sections.is_empty() {
            continue;
        }
        let seq = item
            .get("ITEM_SEQ")
            .map(|v| match v {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        let date = if cancelled.is_empty() {
            None
        } else {
            cancel_date(&item)
        };
        labels.push(DrugLabel {
            product_name: name,
            company_name: clean_text(item.get("ENTP_NAME").and_then(|v| v.as_str())),
            source: PERMIT_SOURCE.to_string(),
            url: detail_url(&seq),
            sections,
            prescription: clean_text(item.get("ETC_OTC_CODE").and_then(|v| v.as_str()))
                .contains("전문"),
            item_code: seq,
            image_url: None,
            etc_otc: clean_text(item.get("ETC_OTC_CODE").and_then(|v| v.as_str())),
            narcotic: Some(clean_text(
                item.get("NARCOTIC_KIND_CODE").and_then(|v| v.as_str()),
            )),
            ingredients: permit_ingredients(item.get("MATERIAL_NAME").and_then(|v| v.as_str())),
            updated_at: None,
            cancelled,
            cancelled_date: date,
        });
    }
    labels
}

/// 이 글자 수보다 짧은 검색어는 제품명이 그 글자로 시작할 때만 쓴다.
const SHORT_WORD: usize = 3;

/// 약 이름이 검색어로 시작하는 제품을 앞에 둔다.
/// 짧은 검색어(2글자)는 이름 중간에만 든 제품을 버린다.
/// 허가가 끝난 약은 같은 이름의 살아 있는 약이 있으면 뒤로 보낸다.
pub fn rank(mut labels: Vec<DrugLabel>, keyword: &str) -> Vec<DrugLabel> {
    if keyword.chars().count() < SHORT_WORD {
        let compact_keyword: String = keyword.split_whitespace().collect();
        labels.retain(|l| {
            l.product_name
                .replace(" ", "")
                .starts_with(&compact_keyword)
        });
    }
    let alive: HashSet<String> = labels
        .iter()
        .filter(|l| l.cancelled.is_empty())
        .map(|l| plain_name(&l.product_name))
        .collect();
    labels.sort_by_key(|l| {
        (
            !l.product_name.starts_with(keyword),
            !l.cancelled.is_empty()
                && (alive.contains(&plain_name(&l.product_name))
                    || !l.product_name.starts_with(keyword)),
        )
    });
    labels
}

/// 함량·괄호 앞까지의 이름 (`'알비스톨정5밀리그램(…)'` → `'알비스톨정'`).
fn plain_name(name: &str) -> String {
    let compact: String = name.split_whitespace().collect();
    let cut = compact
        .char_indices()
        .find(|(_, c)| c.is_ascii_digit() || *c == '(')
        .map(|(i, _)| i)
        .unwrap_or(compact.len());
    compact[..cut].to_string()
}

/// 자료별 결과 중 물어본 항목을 가장 많이 가진 것 (같으면 앞 자료).
fn fullest(results: Vec<Vec<DrugLabel>>, need: &[String]) -> Vec<DrugLabel> {
    let mut best_idx = 0;
    let mut best_hit = 0usize;
    let mut best_first = true;
    for (i, labels) in results.iter().enumerate() {
        if labels.is_empty() {
            continue;
        }
        let hit = need
            .iter()
            .filter(|t| !labels[0].section(t).is_empty())
            .count();
        if best_first || hit > best_hit {
            best_first = false;
            best_hit = hit;
            best_idx = i;
        }
    }
    let mut results = results;
    let mut best = std::mem::take(&mut results[best_idx]);
    // e약은요에는 전문의약품 표시가 없다. 앞 자료에서 알았으면 이어받는다.
    if results
        .iter()
        .any(|r| r.first().is_some_and(|l| l.prescription))
        && let Some(first) = best.first_mut()
        && !first.prescription
    {
        first.prescription = true;
    }
    best
}

// 약 이름이 아닌 흔한 말. Python `web_search.text.STOPWORDS`와 같다.
const STOPWORDS: &[&str] = &[
    "먹어도",
    "먹으면",
    "먹을",
    "먹고",
    "같이",
    "함께",
    "부작용",
    "효능",
    "주의",
    "주의사항",
    "복용",
    "복용법",
    "하루",
    "얼마나",
    "어떻게",
    "언제",
    "뭐야",
    "뭐예요",
    "무엇",
    "알려줘",
    "알려",
    "주세요",
    "괜찮아",
    "되나요",
    "돼요",
    "있어",
    "있나요",
    "없어",
    "그럼",
    "그리고",
    "오늘",
    "내가",
    "사용법",
    "정보",
    "약은",
    "먹어",
    "먹는",
    "먹은",
    "마셔",
    "마셔도",
    "마시면",
    "마실",
    "드셔도",
    "드시면",
    "얼마",
    "몇",
    "알약",
    "조심",
    "조심할",
    "주의할",
    "피해야",
    "있을까",
    "궁금해",
    "몇개",
    "몇알",
    "몇번",
    "효과",
    "효과좀",
    "좀",
    "상호작용",
    "상호",
    "작용",
    "병용",
    "병용금기",
    "금기",
    "주의점",
    "약물",
    "확인",
    "여부",
    "음식",
    "먹을때",
    "때",
    "주의해야할",
    "주의해야",
    "안되는",
    "안",
    "되는",
    "음료",
    "같이먹으면",
    "관하여",
    "관해서",
    "대하여",
    "대해서",
];

static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[가-힣A-Za-z][가-힣A-Za-z0-9\-]+").expect("정규식 오류"));
static JOINER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"이랑|랑|하고|및").expect("정규식 오류"));
static QUESTION_ENDING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(뭐야|뭐예요|뭔가요|뭐임|알려줘|알려주세요|괜찮아|괜찮나요|어때요|어때|되나요|돼요|돼|먹어도|먹으면|먹고|먹어야해|먹어야돼|먹어야|먹나요|먹어요|마셔도|마시면|같이|함께|있어요|있어|있나요|있니|씩|좀|효과|효능|부작용|주의사항)$",
    )
    .expect("정규식 오류")
});
static PARTICLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(이랑|랑|하고|이나|이는|이가|이야|이에요|예요|은요|는요|에서|은|는|을|를|과|와|의|도|에|가|이|야)$")
        .expect("정규식 오류")
});

/// 질문 끝말과 조사를 뗀다 (`'타이레놀은뭐야'` → `'타이레놀'`).
fn clean_word(word: &str) -> String {
    let mut word = word.to_string();
    for _ in 0..4 {
        let stripped = QUESTION_ENDING.replace(&word, "").to_string();
        if stripped == word || stripped.chars().count() < 2 {
            break;
        }
        word = stripped;
    }
    PARTICLE.replace(&word, "").to_string()
}

/// 검색어로 쓸 약 이름 후보. 최근 말(뒤쪽)부터, 흔한 말은 뺀다 (최대 3개).
pub fn keywords(text: &str, limit: usize) -> Vec<String> {
    let mut seen = Vec::new();
    let mut words: Vec<String> = WORD
        .find_iter(text)
        .flat_map(|m| {
            JOINER
                .split(m.as_str())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect();
    words.reverse();
    for word in words {
        let w = clean_word(&word);
        if w.chars().count() >= 2 && !STOPWORDS.contains(&w.as_str()) && !seen.contains(&w) {
            seen.push(w);
        }
        if seen.len() >= limit {
            break;
        }
    }
    seen
}

/// 검색할 약 이름 후보. 함량이 붙은 이름은 함량을 뺀 이름도 뒤에 넣는다.
pub fn name_candidates(query: &str) -> Vec<String> {
    static DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d").expect("정규식 오류"));
    let mut out = Vec::new();
    for word in keywords(query, 3) {
        out.push(word.clone());
        if DIGIT.is_match(&word) {
            let base: String = word
                .split(|c: char| c.is_ascii_digit())
                .next()
                .unwrap_or("")
                .to_string();
            if base.chars().count() >= 2 && !out.contains(&base) {
                out.push(base);
            }
        }
    }
    out
}

fn dur_label(drug: &FetchedDrug) -> DrugLabel {
    DrugLabel {
        product_name: drug.product_name.clone(),
        company_name: drug.company_name.clone().unwrap_or_default(),
        source: dur::SOURCE.to_string(),
        url: detail_url(&drug.item_code),
        sections: drug
            .sections
            .iter()
            .map(|s| LabelSection {
                section_type: s.section_type.clone(),
                body: s.body.clone(),
            })
            .collect(),
        prescription: drug.etc_otc.as_deref().unwrap_or("").contains("전문"),
        item_code: drug.item_code.clone(),
        image_url: None,
        etc_otc: drug.etc_otc.clone().unwrap_or_default(),
        narcotic: None,
        ingredients: drug.ingredients.clone(),
        updated_at: None,
        cancelled: String::new(),
        cancelled_date: None,
    }
}

/// 허가정보 다시 부르기: 뒤 단계(DUR·e약은요)에 남길 시간과, 이보다 적게 남으면 다시 부르지 않는 시간(초).
const RETRY_RESERVE: f64 = 5.0;
const RETRY_MIN: f64 = 5.0;

pub struct MfdsDrugLabel {
    e_drug_url: String,
    permit_url: String,
    api_key: String,
    timeout: f64,
    /// 없으면 DUR은 건너뛴다.
    dur: Option<DurApiClient>,
}

impl MfdsDrugLabel {
    pub fn new(
        e_drug_url: &str,
        permit_url: &str,
        api_key: &str,
        timeout: f64,
        dur: Option<DurApiClient>,
    ) -> Self {
        Self {
            e_drug_url: e_drug_url.to_string(),
            permit_url: permit_url.to_string(),
            api_key: api_key.to_string(),
            timeout,
            dur,
        }
    }

    /// 약 이름 후보마다 허가정보 → DUR → e약은요 순서로 찾는다.
    /// 앞에서 못 찾았거나 조회가 실패했을 때만 다음을 부른다.
    /// 찾았어도 물어본 항목(`need`)이 그 자료에 없으면 다음 자료에서 같은 약을 찾는다.
    pub async fn lookup(&self, query: &str, max_results: usize, need: &[String]) -> LabelList {
        let mut found = LabelList::default();
        if self.api_key.is_empty() {
            return found;
        }
        // 약 이름 후보가 여러 개여도 채팅이 너무 오래 멈추지 않도록 전체 시간을 제한한다.
        let deadline = Instant::now() + Duration::from_secs_f64(self.timeout * 2.0);
        for word in name_candidates(query) {
            // 약은 찾았지만 물어본 항목이 모자란 자료.
            let mut partial: Vec<Vec<DrugLabel>> = Vec::new();
            let mut steps: Vec<Step> = vec![Step::Permit, Step::Dur, Step::EDrug];
            for step in steps.drain(..) {
                if Instant::now() > deadline {
                    found.failed = true;
                    return if partial.iter().any(|p| !p.is_empty()) {
                        LabelList {
                            labels: fullest(partial, need)
                                .into_iter()
                                .take(max_results)
                                .collect(),
                            failed: true,
                        }
                    } else {
                        found
                    };
                }
                let labels = match step {
                    Step::Permit => self.fetch_permit(&word, Some(deadline)).await,
                    Step::Dur => self.fetch_dur(&word).await,
                    Step::EDrug => self.fetch_e_drug(&word).await,
                };
                let Some(labels) = labels else {
                    // 없는 약인지 확인하지 못함.
                    found.failed = true;
                    continue;
                };
                let labels = if partial.iter().any(|p| !p.is_empty()) {
                    // 앞 자료에서 찾은 바로 그 약만 쓴다.
                    let name = plain_name(&partial[0][0].product_name);
                    labels
                        .into_iter()
                        .filter(|l| plain_name(&l.product_name) == name)
                        .collect()
                } else {
                    labels
                };
                if labels.is_empty() {
                    continue;
                }
                let done = !labels[0].cancelled.is_empty()
                    || need.iter().all(|t| !labels[0].section(t).is_empty());
                partial.push(labels);
                if done {
                    break;
                }
            }
            if partial.iter().any(|p| !p.is_empty()) {
                return LabelList {
                    labels: fullest(partial, need)
                        .into_iter()
                        .take(max_results)
                        .collect(),
                    failed: found.failed,
                };
            }
        }
        found
    }

    /// DUR 품목정보 (약효 분류·성분·DUR 주의사항). 설정이 없으면 빈 목록, 실패하면 `None`.
    async fn fetch_dur(&self, word: &str) -> Option<Vec<DrugLabel>> {
        let dur = self.dur.as_ref()?;
        match dur.search_by_name(word, 5).await {
            Ok(drugs) => Some(rank(drugs.iter().map(dur_label).collect(), word)),
            Err(_) => None,
        }
    }

    /// e약은요(일반의약품)를 효능 문장으로 찾는다.
    pub async fn find_by_efficacy(&self, term: &str, max_results: i64) -> Vec<DrugLabel> {
        if self.api_key.is_empty() || term.is_empty() {
            return Vec::new();
        }
        let params = vec![
            ("serviceKey", self.api_key.clone()),
            ("type", "json".to_string()),
            ("efcyQesitm", term.to_string()),
            ("numOfRows", max_results.to_string()),
        ];
        match super::public_data::http_get_json(&self.e_drug_url, &params, self.timeout).await {
            Ok(data) => parse_e_drug(&data),
            Err(_) => Vec::new(),
        }
    }

    /// 품목기준코드로 허가정보의 마약류 구분 (`'향정'` 등, 마약류가 아니면 빈 값).
    /// 못 찾았거나 실패하면 `None`.
    pub async fn narcotic_kind(&self, item_code: &str) -> Option<String> {
        if self.api_key.is_empty() || item_code.is_empty() {
            return None;
        }
        let params = vec![
            ("serviceKey", self.api_key.clone()),
            ("type", "json".to_string()),
            ("item_seq", item_code.to_string()),
            ("numOfRows", "1".to_string()),
        ];
        let data = super::public_data::http_get_json(&self.permit_url, &params, self.timeout)
            .await
            .ok()?;
        items_of(&data)
            .into_iter()
            .find(|i| {
                i.get("ITEM_SEQ")
                    .map(|v| match v {
                        serde_json::Value::String(s) => s.as_str() == item_code,
                        _ => false,
                    })
                    .unwrap_or(false)
            })
            .map(|item| clean_text(item.get("NARCOTIC_KIND_CODE").and_then(|v| v.as_str())))
    }

    /// 품목기준코드로 주성분 이름들: 허가정보 → 없으면 DUR 품목정보.
    pub async fn ingredients_of(&self, item_code: &str) -> Option<Vec<String>> {
        if self.api_key.is_empty() || item_code.is_empty() {
            return None;
        }
        let params = vec![
            ("serviceKey", self.api_key.clone()),
            ("type", "json".to_string()),
            ("item_seq", item_code.to_string()),
            ("numOfRows", "1".to_string()),
        ];
        let data = super::public_data::http_get_json(&self.permit_url, &params, self.timeout)
            .await
            .ok()?;
        let item = items_of(&data).into_iter().find(|i| {
            i.get("ITEM_SEQ")
                .map(|v| match v {
                    serde_json::Value::String(s) => s.as_str() == item_code,
                    _ => false,
                })
                .unwrap_or(false)
        });
        let mut names = match item {
            Some(item) => permit_ingredients(item.get("MATERIAL_NAME").and_then(|v| v.as_str())),
            None => Vec::new(),
        };
        if names.is_empty()
            && let Some(dur) = self.dur.as_ref()
        {
            names = dur.fetch_ingredients(item_code).await.unwrap_or_default();
        }
        if names.is_empty() { None } else { Some(names) }
    }

    /// 품목기준코드로 전문/일반 구분: 허가정보(ETC_OTC_CODE) → 없으면 DUR 품목정보.
    /// 못 찾았거나 실패하면 `None`. 둘 다에 없으면 짐작해 넣지 않는다.
    pub async fn etc_otc_of(&self, item_code: &str) -> Option<String> {
        if self.api_key.is_empty() || item_code.is_empty() {
            return None;
        }
        let params = vec![
            ("serviceKey", self.api_key.clone()),
            ("type", "json".to_string()),
            ("item_seq", item_code.to_string()),
            ("numOfRows", "1".to_string()),
        ];
        let data = super::public_data::http_get_json(&self.permit_url, &params, self.timeout)
            .await
            .ok()?;
        let item = items_of(&data).into_iter().find(|i| {
            i.get("ITEM_SEQ")
                .map(|v| match v {
                    serde_json::Value::String(s) => s.as_str() == item_code,
                    _ => false,
                })
                .unwrap_or(false)
        });
        let mut value = match item {
            Some(item) => clean_text(item.get("ETC_OTC_CODE").and_then(|v| v.as_str())),
            None => String::new(),
        };
        if value.is_empty()
            && let Some(dur) = self.dur.as_ref()
        {
            value = dur.fetch_etc_otc(item_code).await.unwrap_or_default();
        }
        if value.is_empty() { None } else { Some(value) }
    }

    /// 허가정보에서 제품명에 이 글자가 들어간 약: 살아 있는 약의 설명서 + 끝난 약의 이름.
    /// 실패하면 `None` — '없는 약'과 '확인 못 함'을 나눠 알리려고.
    pub async fn search_permit(&self, name: &str, limit: i64) -> Option<PermitSearch> {
        if self.api_key.is_empty() || name.trim().is_empty() {
            return None;
        }
        let params = vec![
            ("serviceKey", self.api_key.clone()),
            ("type", "json".to_string()),
            ("item_name", name.trim().to_string()),
            ("numOfRows", limit.to_string()),
        ];
        let data = super::public_data::http_get_json(&self.permit_url, &params, self.timeout)
            .await
            .ok()?;
        Some(PermitSearch {
            labels: parse_permit(&data, true),
            cancelled: parse_cancelled(&data),
        })
    }

    /// 실패(시간 초과 등)하면 `None`, 없는 약이면 빈 목록.
    /// `retry_until`을 주면 시간 초과·연결 오류일 때 한 번 더 부른다.
    async fn fetch_permit(
        &self,
        word: &str,
        retry_until: Option<Instant>,
    ) -> Option<Vec<DrugLabel>> {
        if self.permit_url.is_empty() {
            return Some(Vec::new());
        }
        let params = vec![
            ("serviceKey", self.api_key.clone()),
            ("type", "json".to_string()),
            ("numOfRows", "5".to_string()),
            ("item_name", word.to_string()),
        ];
        let data = self
            .get_with_retry(&self.permit_url.clone(), &params, retry_until)
            .await?;
        Some(rank(parse_permit(&data, false), word))
    }

    async fn fetch_e_drug(&self, word: &str) -> Option<Vec<DrugLabel>> {
        if self.e_drug_url.is_empty() {
            return Some(Vec::new());
        }
        let params = vec![
            ("serviceKey", self.api_key.clone()),
            ("type", "json".to_string()),
            ("numOfRows", "5".to_string()),
            ("itemName", word.to_string()),
        ];
        let data = self
            .get_with_retry(&self.e_drug_url.clone(), &params, None)
            .await?;
        Some(rank(parse_e_drug(&data), word))
    }

    /// 실패(키 미등록 403, 시간 초과, 형식 오류)하면 `None` — 다음 단계로 넘어간다.
    /// 시간 초과·연결 오류는 `retry_until`을 받았을 때만 한 번 더 부른다.
    /// 뒤 단계(DUR·e약은요)를 부를 시간을 남기고, 남은 시간이 모자라면 다시 부르지 않는다.
    async fn get_with_retry(
        &self,
        url: &str,
        params: &[(&str, String)],
        retry_until: Option<Instant>,
    ) -> Option<serde_json::Value> {
        if url.is_empty() {
            return None;
        }
        match super::public_data::http_get_json(url, params, self.timeout).await {
            Ok(data) => Some(data),
            Err(f) => {
                // 403·형식 오류는 다시 불러도 같아서 그대로.
                if f.status.is_some() {
                    return None;
                }
                let deadline = retry_until?;
                let left = deadline
                    .checked_duration_since(Instant::now())
                    .map(|d| d.as_secs_f64() - RETRY_RESERVE)
                    .unwrap_or(0.0);
                if left < RETRY_MIN {
                    return None;
                }
                let params = params.to_vec();
                super::public_data::http_get_json(url, &params, left.min(self.timeout))
                    .await
                    .ok()
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Step {
    Permit,
    Dur,
    EDrug,
}

/// 식약처 약 설명서의 mock. '감기약'을 물으면 예시 약 하나를 돌려준다 (실제 약 정보가 아니다).
pub struct MockDrugLabel;

impl MockDrugLabel {
    pub fn lookup(query: &str, max_results: usize, _need: &[String]) -> Vec<DrugLabel> {
        let found = query.contains("감기약") || query.contains("종합감기정");
        if !found {
            return Vec::new();
        }
        vec![DrugLabel {
            product_name: "종합감기정 (예시)".to_string(),
            company_name: "예시제약".to_string(),
            source: "mock 식약처".to_string(),
            url: "https://example.com/mock-drug-label".to_string(),
            sections: vec![
                LabelSection {
                    section_type: "효능".to_string(),
                    body: "감기 증상 완화에 쓰는 예시 약입니다.".to_string(),
                },
                LabelSection {
                    section_type: "부작용".to_string(),
                    body: "졸음, 입마름이 나타날 수 있다는 예시 문장입니다.".to_string(),
                },
                LabelSection {
                    section_type: "주의사항".to_string(),
                    body: "복용 중 운전을 피하라는 예시 문장입니다.".to_string(),
                },
            ],
            prescription: false,
            item_code: String::new(),
            image_url: None,
            etc_otc: String::new(),
            narcotic: None,
            ingredients: Vec::new(),
            updated_at: None,
            cancelled: String::new(),
            cancelled_date: None,
        }]
        .into_iter()
        .take(max_results)
        .collect()
    }

    /// 증상으로 약 찾기 mock (실제 약 정보가 아니다).
    pub fn find_by_efficacy(term: &str, max_results: usize) -> Vec<DrugLabel> {
        let labels = vec![
            DrugLabel {
                product_name: "졸음방지정 (예시)".to_string(),
                company_name: "예시제약".to_string(),
                source: "mock 식약처".to_string(),
                url: "https://example.com/mock-drug-label/1".to_string(),
                sections: vec![
                    LabelSection {
                        section_type: "효능".to_string(),
                        body: "이 약은 졸음, 피로회복에 사용합니다.".to_string(),
                    },
                    LabelSection {
                        section_type: "주의사항".to_string(),
                        body: "음주 후에는 복용 전에 약사와 상의하라는 예시 문장입니다."
                            .to_string(),
                    },
                ],
                prescription: false,
                item_code: String::new(),
                image_url: None,
                etc_otc: String::new(),
                narcotic: None,
                ingredients: Vec::new(),
                updated_at: None,
                cancelled: String::new(),
                cancelled_date: None,
            },
            DrugLabel {
                product_name: "두통진통정 (예시)".to_string(),
                company_name: "예시제약".to_string(),
                source: "mock 식약처".to_string(),
                url: "https://example.com/mock-drug-label/2".to_string(),
                sections: vec![LabelSection {
                    section_type: "효능".to_string(),
                    body: "이 약은 두통, 치통, 생리통, 근육통, 관절통, 신경통, 발열에 사용합니다."
                        .to_string(),
                }],
                prescription: false,
                item_code: String::new(),
                image_url: None,
                etc_otc: String::new(),
                narcotic: None,
                ingredients: Vec::new(),
                updated_at: None,
                cancelled: String::new(),
                cancelled_date: None,
            },
        ];
        labels
            .into_iter()
            .filter(|l| l.section("효능").contains(term))
            .take(max_results)
            .collect()
    }
}

/// 약 설명서 제공자. mock(예시) 또는 실제 식약처 API.
pub enum DrugLabelProvider {
    Mock,
    Live(MfdsDrugLabel),
}

impl DrugLabelProvider {
    /// 질문에서 약 이름을 뽑아 찾는다. 실패하거나 없으면 빈 목록.
    pub async fn lookup(&self, query: &str, max_results: usize, need: &[String]) -> LabelList {
        match self {
            Self::Mock => LabelList {
                labels: MockDrugLabel::lookup(query, max_results, need),
                failed: false,
            },
            Self::Live(client) => client.lookup(query, max_results, need).await,
        }
    }

    /// 효능 문장에 `term`이 들어간 약. 지원하지 않거나 실패하면 빈 목록.
    pub async fn find_by_efficacy(&self, term: &str, max_results: i64) -> Vec<DrugLabel> {
        match self {
            Self::Mock => MockDrugLabel::find_by_efficacy(term, max_results.max(0) as usize),
            Self::Live(client) => client.find_by_efficacy(term, max_results).await,
        }
    }

    pub fn is_mock(&self) -> bool {
        matches!(self, Self::Mock)
    }
}

/// 채팅 보충 검색용. `MOCK_WEB=true`면 예시, 아니면 실제 식약처 API.
/// DUR은 채팅이 오래 멈추지 않게 다시 시도하지 않는다 (`retries=1`).
pub fn make_drug_label(settings: &Settings) -> DrugLabelProvider {
    if settings.is_mock("web") {
        return DrugLabelProvider::Mock;
    }
    let timeout = settings.drug_label_timeout_seconds;
    let dur = match (
        settings.dur_api_url.is_empty(),
        settings.dur_api_key.is_empty(),
    ) {
        (false, false) => {
            dur::DurApiClient::new(&settings.dur_api_url, &settings.dur_api_key, timeout, 1).ok()
        }
        _ => None,
    };
    DrugLabelProvider::Live(MfdsDrugLabel::new(
        &settings.e_drug_api_url,
        &settings.drug_permit_api_url,
        &settings.data_go_kr_api_key,
        timeout,
        dur,
    ))
}

/// 식약처 의약품 제품 허가정보 (약 봉투 분석의 실시간 조회용). mock 여부와 상관없이 실제 API를 부른다.
pub fn make_permit_search(settings: &Settings) -> MfdsDrugLabel {
    MfdsDrugLabel::new(
        &settings.e_drug_api_url,
        &settings.drug_permit_api_url,
        &settings.data_go_kr_api_key,
        settings.drug_label_timeout_seconds,
        None,
    )
}

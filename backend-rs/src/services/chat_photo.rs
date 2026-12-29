//! F07 AI 채팅 사진 첨부: 사진(약 봉투·처방전·약 상자)에서 약 이름을 찾고, 실제 약 이름인지 확인한다.
//!
//! 사진은 약 이름을 찾는 데만 쓴다. 답변은 사용자가 화면에서 이름을 확인한 뒤 글자 질문으로 한다
//! (OCR이 잘못 읽은 이름으로 비슷한 다른 약 정보를 답하지 않도록).
//! OCR 원문은 저장하지도, 로그에 남기지도 않는다 (처방전에는 이름·병원 같은 개인정보가 있다).
//! 사진은 원본이 아니라 보기용으로 줄인 JPEG만 대화와 함께 남긴다 — 다시 열었을 때 어떤 사진으로 물었는지 보이게.
//! 읽기와 찾기는 약 봉투 분석(`services::ocr`)을 그대로 쓴다.
//!
//! Python `services/chat_photo.py`의 Rust 대응이다.
//! 사진 줄이기(`shrink_photo`)는 `services::images` 작업자가 두면 라우터(8단계)에서 쓰고, 여기서는 글자 규칙만 둔다.
//! OCR 원문을 로그에 남기지 않도록 이 파일에서는 어떤 줄 내용도 기록하지 않는다.
//! `/chat/photo` 라우터는 8단계라 만들지 않는다.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::schemas::{
    chat::PhotoDrug,
    ocr::{EnvelopeDrug, OcrEnvelopeResponse},
};

/// 사진 한 장에서 확인할 약 이름 후보 수 (후보마다 식약처를 조회하므로 너무 많으면 느리다).
pub const MAX_CANDIDATES: usize = 6;

/// 확인한 자료.
pub const OUR_DATA_SOURCE: &str = "우리 약 정보";

// 고정 정규식이라 항상 성공한다 (아래 테스트 `photo_regexes_compile`이 보장한다).
static _PAREN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\([^)]*\)|\[[^\]]*\]").expect("정규식 오류"));
// 약 이름 뒤에 오는 용량·횟수·복용 시간 ('해열진통정 500mg 1일 3회' → '해열진통정')
static _DOSE_START: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\s\d|\d+(?:[.,]\d+)*\s*(?:mg|밀리그램|밀리그람|ml|mL|g|그램|mcg|μg|IU|%)|1일|하루|식[전후]|취침|아침|점심|저녁|매일",
    )
    .expect("정규식 오류")
});
// 약 이름의 끝 (제형). 이것으로 끝나는 글자만 약 이름 후보로 본다
static _FORM_END: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:정|캡슐|시럽|액|과립|산|연고|크림|겔|젤|패치|주|환|로션|스프레이|좌제|tab|tablet|cap|capsule)$",
    )
    .expect("정규식 오류")
});
// 약 이름이 아닌 줄 (약국·병원 이름, 안내 문구, 개인정보 칸)
static _NOT_DRUG_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"약국|병원|의원|약사|복약|안내|처방|조제|환자|성명|주소|전화|일수|합계|금액|보험|영수",
    )
    .expect("정규식 오류")
});
static _NO_SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("정규식 오류"));
// Surya가 그림을 보고 지어낸 영어 설명 줄 ('An illustration showing a white tablet') — 약 봉투 분석과 같은 기준
static _PICTURE_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z ,.'()-]{25,}$").expect("정규식 오류"));
// Surya는 표의 칸을 ' | '로 잇는다
static _CELL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\|\s*").expect("정규식 오류"));
// 이름 바로 뒤의 함량 ('타이레놀정 500mg'). 함량까지 같아야 '확인됨'이 되므로 이름에 붙인다
static _STRENGTH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*\d+(?:\.\d+)?\s*(?:mg|㎎|밀리그램|밀리그람)").expect("정규식 오류")
});

/// 글자 한 칸에서 약 이름 부분 (횟수 앞까지, 제형으로 끝날 때만). 바로 뒤에 함량이 있으면 붙인다.
fn head(text: &str) -> Option<String> {
    let no_paren = _PAREN.replace_all(text, " ");
    let mut end = no_paren.len();
    if let Some(m) = _DOSE_START.find(&no_paren) {
        end = m.start();
    }
    let squashed = _NO_SPACE.replace_all(&no_paren[..end], " ");
    let head = squashed.trim_matches(|c: char| " ,.-·:".contains(c));
    if head.chars().count() < 2 || !_FORM_END.is_match(head) {
        return None;
    }
    let strength = text.find(head).and_then(|at| {
        _STRENGTH
            .find(&text[at + head.len()..])
            .filter(|m| m.start() == 0)
            .map(|m| _NO_SPACE.replace_all(m.as_str(), "").into_owned())
    });
    match strength {
        Some(suffix) => Some(format!("{head}{suffix}")),
        None => Some(head.to_string()),
    }
}

/// 이름 비교용: 괄호와 띄어쓰기를 뺀다.
fn plain(name: &str) -> String {
    _NO_SPACE
        .replace_all(&_PAREN.replace_all(name, ""), "")
        .into_owned()
}

/// 함량 전체인지 (`500mg`처럼 이름 뒤에 붙는 꼬리만 참).
fn is_full_strength(text: &str) -> bool {
    _STRENGTH
        .find(text)
        .is_some_and(|m| m.start() == 0 && m.end() == text.len())
}

/// OCR 줄에서 약 이름 후보를 뽑는다.
///
/// ① 약 봉투 분석과 같은 규칙(`extract_envelope_drugs`)으로 찾은 이름 먼저
/// ② 봉투가 아닌 사진(약 상자·처방전)도 찾게 칸마다 줄 앞부분에서 용량·횟수 앞까지, 제형으로 끝나는 것.
pub fn drug_name_candidates(lines: &[String]) -> Vec<String> {
    let mut texts: Vec<String> = crate::services::ocr::extract_envelope_drugs(lines)
        .into_iter()
        .filter_map(|drug| drug.name)
        .collect();
    for line in lines {
        if _NOT_DRUG_LINE.is_match(line) || _PICTURE_TEXT.is_match(line.trim()) {
            continue;
        }
        texts.extend(_CELL.split(line).map(str::to_string));
    }
    let mut found: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for text in texts {
        if let Some(h) = head(&text)
            && seen.insert(plain(&h))
        {
            found.push(h);
        }
    }
    // 약 상자에는 같은 이름이 여러 번 있다: 함량이 붙은 이름이 있으면 함량 없는 같은 이름은 뺀다
    let plains: Vec<String> = found.iter().map(|f| plain(f)).collect();
    let mut keep = vec![true; found.len()];
    for (i, prefix) in plains.iter().enumerate() {
        for (j, whole) in plains.iter().enumerate() {
            if i != j && is_full_strength(whole.strip_prefix(prefix.as_str()).unwrap_or(whole)) {
                keep[i] = false;
                break;
            }
        }
    }
    let mut found: Vec<String> = found
        .into_iter()
        .enumerate()
        .filter(|(i, _)| keep[*i])
        .map(|(_, f)| f)
        .collect();
    // 사진에 나온 순서대로 (①·②로 찾은 이름이 섞여도 위에서 아래로)
    let plain_lines: Vec<String> = lines.iter().map(|l| plain(l)).collect();
    found.sort_by_key(|f| {
        let target = plain(f);
        plain_lines
            .iter()
            .position(|line| line.contains(&target))
            .unwrap_or(lines.len())
    });
    found.truncate(MAX_CANDIDATES);
    found
}

/// 질문에 넣을 이름: 괄호 속 성분명을 뺀다 (성분명으로 검색하면 같은 성분의 다른 제품이 걸린다).
pub fn ask_name(product_name: &str) -> String {
    _NO_SPACE
        .replace_all(&_PAREN.replace_all(product_name, " "), " ")
        .trim()
        .to_string()
}

/// 약 봉투 분석(F05) 결과 하나 → 채팅 확인 카드 한 줄. 우리 약 데이터와 똑같은 이름만 확인됨.
pub fn from_envelope(drug: &EnvelopeDrug) -> PhotoDrug {
    let suggestions: Vec<String> = drug.suggestions.iter().take(3).cloned().collect();
    let suggestion = suggestions.first().cloned();
    let name = drug.name.as_deref().filter(|s| !s.is_empty());
    if drug.unclear || name.is_none() {
        return PhotoDrug {
            text: drug
                .read_text
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "읽을 수 없는 글자".to_string()),
            confirmed: false,
            name: None,
            ask_name: None,
            source: None,
            suggestion,
            suggestions,
            unclear: true,
            truncated: drug.truncated,
            not_found: drug.not_found,
            cancelled: drug.cancelled.clone(),
            cancelled_date: drug.cancelled_date.clone(),
            lookup_failed: drug.lookup_failed,
            amount: drug.amount.clone(),
            unit: drug.unit.clone(),
            times_per_day: drug.times_per_day,
            days: drug.days,
            timing: drug.timing.clone(),
            unclear_fields: drug.unclear_fields.clone(),
            suggestion_units: drug.suggestion_units.clone(),
        };
    }
    // 여기서부터 이름이 있다.
    let name = name.unwrap_or("");
    // 복용방법과 이름 상태(잘림·허가 목록에 없음)도 그대로 넘긴다 (카드가 약 봉투 화면과 같게 보여 준다).
    if drug.verified && !drug.truncated {
        return PhotoDrug {
            text: name.to_string(),
            confirmed: true,
            name: Some(name.to_string()),
            ask_name: Some(ask_name(name)),
            source: Some(OUR_DATA_SOURCE.to_string()),
            suggestion: None,
            suggestions: Vec::new(),
            unclear: drug.unclear,
            truncated: drug.truncated,
            not_found: drug.not_found,
            cancelled: drug.cancelled.clone(),
            cancelled_date: drug.cancelled_date.clone(),
            lookup_failed: drug.lookup_failed,
            amount: drug.amount.clone(),
            unit: drug.unit.clone(),
            times_per_day: drug.times_per_day,
            days: drug.days,
            timing: drug.timing.clone(),
            unclear_fields: drug.unclear_fields.clone(),
            suggestion_units: drug.suggestion_units.clone(),
        };
    }
    PhotoDrug {
        text: if drug.truncated {
            format!("{name}…")
        } else {
            name.to_string()
        },
        confirmed: false,
        name: None,
        ask_name: None,
        source: None,
        suggestion,
        suggestions,
        unclear: drug.unclear,
        truncated: drug.truncated,
        not_found: drug.not_found,
        cancelled: drug.cancelled.clone(),
        cancelled_date: drug.cancelled_date.clone(),
        lookup_failed: drug.lookup_failed,
        amount: drug.amount.clone(),
        unit: drug.unit.clone(),
        times_per_day: drug.times_per_day,
        days: drug.days,
        timing: drug.timing.clone(),
        unclear_fields: drug.unclear_fields.clone(),
        suggestion_units: drug.suggestion_units.clone(),
    }
}

/// 사진에서 찾은 약 → 확인 카드. 찾는 방식은 약 봉투 화면과 똑같다 (사용자 결정).
///
/// `analyze`는 약 봉투 분석(`services::ocr::analyze_envelope`). 봉투가 아닌 사진(약 상자·처방전)은 거기에
/// `drug_name_candidates`를 넘겨 이름만 이 규칙으로 고르고, 흐린 글자 가리기·DB와 공공 API 조회·제안·허가 안내는 봉투와 같은 순서를 탄다.
pub fn find_photo_drugs(
    image: &[u8],
    analyze: impl Fn(&[u8]) -> OcrEnvelopeResponse,
) -> Vec<PhotoDrug> {
    unique(analyze(image).drugs.iter().map(from_envelope).collect())
}

/// 서로 다른 글자가 같은 제품으로 확인되면 하나만 남긴다.
fn unique(drugs: Vec<PhotoDrug>) -> Vec<PhotoDrug> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<PhotoDrug> = Vec::new();
    for drug in drugs {
        let key = drug
            .name
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| drug.text.clone());
        if seen.insert(key) {
            out.push(drug);
        }
    }
    out
}

//! F05 약 봉투 사진 분석. Python `services/ocr.py`의 Rust 대응이다 (텍스트 규칙 전량).
//!
//! OCR로 읽은 줄에서 약 이름과 복용방법(1회 양·하루 횟수·일수)만 골라낸다.
//! 읽은 이름은 바꾸지 않고, 약 데이터에 똑같은 이름이 있으면 '확인됨',
//! 없으면 비슷한 제품명을 '혹시 이 약인가요?'로 같이 돌려준다.
//! 환자 이름·병원 같은 개인정보 줄은 돌려주지 않고, 사진과 읽은 글자는 저장하지 않는다.
//! NDJSON 진행 스트림 줄 순서·형식도 여기서 만든다 (`analyze_envelope_stream`).
//! 라우터 배선은 통합 담당이 하니 `router()`는 두지 않는다.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use regex::Regex;

use crate::errors::AppError;
use crate::providers::drug_label::{CancelledPermit, PermitReport};
use crate::providers::ocr::{OcrProgress, OcrReading};
use crate::repositories::drugs::{has_inserted_letters, letter_similarity, match_name, nfkc_fold};
use crate::repositories::ocr_jobs::{OcrJobRecord, OcrJobsRepository};
use crate::rules::pill_match;
use crate::schemas::common::default_disclaimer;
use crate::schemas::ocr::{
    EnvelopeDrug, EnvelopeNameCheckResponse, OcrEnvelopeEvent, OcrEnvelopeResponse,
};

/// '혹시 이 약인가요?'로 보여 줄 비슷한 이름 수.
pub const SUGGEST_LIMIT: usize = 3;
/// 잘 읽은 부분이 그대로 들어간 약이 이만큼 이하일 때만 제안에 넣는다.
pub const PART_MATCH_LIMIT: usize = 3;
/// 이보다 확신 점수가 낮은 글자가 약 이름에 있으면 '흐려서 읽을 수 없음'으로 본다.
pub const UNCLEAR_CONFIDENCE: f32 = 0.6;
/// 제형을 뗀 이름이 이보다 짧으면 쓰지 않는다.
pub const STEM_MIN: usize = 3;
/// 앞의 또렷한 글자로 찾은 약은 이만큼 닮아야 제안한다.
pub const FRONT_SIMILARITY: f64 = 0.8;
/// 앞글자로 시작하는 약을 약 데이터에서 이만큼까지 견줘 본다.
pub const FRONT_SCAN: i64 = 300;
/// 빈칸 모양을 약 데이터에서 이만큼까지 견줘 본다.
pub const BLANK_SCAN: i64 = 1000;
/// 크게 다시 읽은 이름이 처음 읽은 이름과 이만큼 닮아야 같은 약으로 본다.
pub const REREAD_SIMILARITY: f64 = 0.5;
/// 제형까지 이 글자 수 이하면 짧은 이름.
pub const SHORT_NAME: usize = 3;

// 복용방법: '1정씩3회7일분', '0.5정씩 3회 3일분', OCR이 단위를 틀리게 읽은 '1알술박2회7일분'.
const DOSAGE_SRC: &str = r"(\d+(?:\.\d+)?)([^\d]{0,4}?)(\d{1,2})회(\d{1,3})일분";
// 칸이 나뉜 복용방법: '1정 | 3회 | 5일' → '1정씩3회5일분'으로 붙여서 위 규칙으로 읽는다.
static SPLIT_DOSAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(\d+(?:\.\d+)?\s*[가-힣A-Za-z]{0,3})\s*\|\s*(\d{1,2})\s*회\s*\|\s*(\d{1,3})\s*일분?",
    )
    .expect("정규식 오류")
});
// 문장으로 쓴 복용방법: '트리메부틴정100mg : 1회 1정, 1일 3회 식후 30분' (일수는 있을 때만).
static SENTENCE_DOSAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"1회\s*(\d+(?:\.\d+)?)\s*([가-힣A-Za-z]{0,3})\s*[,，]?\s*(?:1일|하루)\s*(\d{1,2})\s*회",
    )
    .expect("정규식 오류")
});
static SENTENCE_DAYS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{1,3})\s*일\s*분").expect("정규식 오류"));
// 복용 시간 ('식후 30분', '식전 즉시', '취침 전'). 문장 복용방법 줄에서만 읽는다.
static TIMING_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"식[전후]\s*(?:\d+\s*분|즉시)?|식간|취침\s*전|공복\s*시?").expect("정규식 오류")
});
// 표의 칸은 '|'로 나누고 양끝 띄어쓰기를 뗀다 (Python `re.split(r"\s*\|\s*")`과 같은 칸).
// 줄 양끝 띄어쓰기도 함께 뗀다 (금액 칸 판정에 앞 공백이 남지 않게, 동등 분기).
// 약 이름 칸에서 뒤에 붙은 약 종류 ('에디약디에스장용캡슐 [정장제]').
static CATEGORY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\[【].*$").expect("정규식 오류"));
// 괄호 속이 한글 약 종류일 때만 '이름 뒤 약 종류'로 본다 (영수증 고르는 칸 '[ V ]'은 아님).
static CATEGORY_WORD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\[【]\s*[가-힣]{2,}").expect("정규식 오류"));
// 이름 끝의 함량 ('액사딘캡슐150mg' → 제형 확인은 '액사딘캡슐'로).
static STRENGTH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*\d+(?:[.,/]\d+)*\s*(?:mg|[가-힣]{0,2}그[램람]|밀리?|ml|mL|g|mcg|μg|iu)$")
        .expect("정규식 오류")
});
static PAREN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^)]*\)").expect("정규식 오류"));
// 약 이름의 끝(제형). OCR이 '캅셀·칼셀·갑낼'처럼 읽는 경우도 받는다.
static FORM_END_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:정|캡슐|캡슬|캡술|캅셀|셀|슐|슬|낼|시럽|과립|세립|산|액|연고|크림|겔|젤|패치|플라스터|좌제|주|환|tab|cap)$")
        .expect("정규식 오류")
});
static CAPSULE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:캡슐|캡슬|캡술|캅셀|캡셀|셀|슐|슬|낼)$").expect("정규식 오류")
});
// 약 이름이 아닌 칸 (생김새·보관법·표 제목·개인정보 칸).
static NOT_NAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"용기|보관|개월|실온|상온|냉장|백색|흰색|색의|원형|타원|장방형|정제$|필름|코팅|코딩|분말|충진|충전|경질|복약|약품|안내|주의|환자|약사|번호|병원|조제|처방|내방|일분|\d회|금액|총액|충액|부담금|수납|급여|현금|카드|합계|영수|약제비|야간|여간|공휴|전액|환액|증액",
    )
    .expect("정규식 오류")
});
// 영수증 금액 칸 ('6,880 원')과 ①②③ 표시. 이런 칸이 있는 줄에서는 약 이름을 찾지 않는다.
static MONEY_CELL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\(?\d[\d,]*\)?\s*원$|^\d{1,3}(?:,\d{3})+$").expect("정규식 오류")
});
static RECEIPT_MARK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[①②③④⑤⑥⑦⑧⑨]|\[\s*[Vv✓]?\s*\]").expect("정규식 오류"));
// 약제비 영수증 제목 줄 ('약제비 계산서·영수증').
static RECEIPT_TITLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"계산서|약제비.*영수증").expect("정규식 오류"));
// 숫자만 있는 복용방법 표의 제목 줄 ('투약량 | 횟수 | 일수', '1회 | 횟수 | 일수').
static DOSAGE_HEADER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:투약량|1회)\s*\|\s*횟수\s*\|\s*일수|(?:투약량|1회)[\s|]+횟수[\s|]+일\s*수\s*$|\|\s*[^\s|]+\s+[^\s|]+\s+일\s*수\s*$",
    )
    .expect("정규식 오류")
});
// 숫자만 있는 복용방법 칸 ('씨레메드캡슬 100mg | 1 | 2 | 7'). 위 표 제목 아래에서만.
static NUMBER_DOSAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\|\s*(\d+(?:\.\d+)?)(?:\s*\|\s*|\s+)(\d{1,2})(?:\s*\|\s*|\s+)(\d{1,3})\s*$")
        .expect("정규식 오류")
});
// 표 제목 줄. 이 줄 위(영수증·환자 정보)는 약을 찾지 않는다.
static HEADER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"약품명|(?:투약량|1회)\s*\|\s*횟수\s*\|\s*일수|(?:투약량|1회)[\s|]+횟수[\s|]+일\s*수\s*$|\|\s*[^\s|]+\s+[^\s|]+\s+일\s*수\s*$").expect("정규식 오류")
});
// 약 이름 바로 아래 괄호로만 된 약 종류 줄 ('(당뇨병 치료제)').
static CATEGORY_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\(.+[)\]]\s*$").expect("정규식 오류"));
// 표 제목이 여러 줄로 나뉘어 읽힌 나머지 줄. 약 이름 찾기에서 건너뛴다.
static HEADER_REST_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\s|1회일투약여량횟수복용법및]+$").expect("정규식 오류"));
// Surya가 그림을 보고 지어낸 영어 설명 줄.
static PICTURE_TEXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z ,.'()-]{25,}$").expect("정규식 오류"));
// 개인정보 줄 (읽은 글자 전체 보기에서도 뺀다). '약사와 상담하세요' 같은 안내 문장은 남긴다.
// '약사·의사' 뒤에 조사가 오면 안내 문장이라 직접 가린다 (Rust `regex`에 전방탐색이 없어서).
static PRIVATE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"환자|성명|이름|교부번호|사업자|병원|의원|전화|주소|주민|생년|tel|el\.|팩스|fax|만\s*\d+\s*세|\d{2,4}\s*-\s*\d{3,4}\s*-\s*\d{4}|특별시|광역시|특별자치|[가-힣]+(?:시|군|구)\s+[가-힣\d]+(?:로|길|동|읍|면)(?:\s|\d|$)|[가-힣]+(?:로|길)\s*\d+(?:-\d+)?(?:\s|\d|\(|$)|\d+\s*번지",
    )
    .expect("정규식 오류")
});
// 봉투 칸이 좁아 이름 끝을 잘라 인쇄한 표시 ('울트라셋이알세미...', '카두라액스얼셔방정…').
static TRUNCATED_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\.{2,}|…)\s*$").expect("정규식 오류"));
// 이름 앞뒤에 붙은 특수 문자. 괄호는 성분·함량일 수 있어 짝이 맞으면 남긴다.
static EDGE_LEAD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[^가-힣A-Za-z0-9(]+").expect("정규식 오류"));
static EDGE_TAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^가-힣A-Za-z0-9)]+$").expect("정규식 오류"));
// 이름 앞의 한 글자 표시 ('(비)푸링정'의 비급여 표시)와, 닫히지 않고 잘린 끝 괄호.
static LEAD_MARK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\(?[가-힣]\)\s*").expect("정규식 오류"));
static OPEN_TAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\s_]*\([^()]*$").expect("정규식 오류"));
// 괄호 앞 '_'도 뗀다 (실측: '*코푸시럽_(0.2g,3mg)').
static UNDERSCORE_PAREN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"_+\(").expect("정규식 오류"));
// 이름표가 붙은 복용방법 ('1회투약량 1' / '1일투여횟수 3 총투약일수 3').
static LABEL_AMOUNT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"1\s*회\s*투\s*약\s*량\s*[:：]?\s*(\d+(?:\.\d+)?)").expect("정규식 오류")
});
static LABEL_TIMES_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"1\s*일\s*투\s*여\s*횟\s*수\s*[:：]?\s*(\d{1,2})").expect("정규식 오류")
});
static LABEL_DAYS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[총충]\s*투\s*약\s*일\s*수\s*[:：]?\s*(\d{1,3})").expect("정규식 오류")
});
// 복용방법 숫자의 위치를 원래 줄에서 다시 찾는 규칙 (확신 점수 검사용).
static LOOSE_DOSAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d+(?:\.\d+)?)[^\d]{0,8}?(\d{1,2})\s*회\s*(\d{1,3})\s*일\s*분")
        .expect("정규식 오류")
});
static SPLIT_NUMBERS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d+(?:\.\d+)?)\s*[가-힣A-Za-z]{0,3}\s*\|\s*(\d{1,2})\s*회\s*\|\s*(\d{1,3})\s*일")
        .expect("정규식 오류")
});
// 봉투에 읽힌 물약·가루약 단위 글자 ('5mL씩', '1포씩', '1봉씩'). 봉은 포로 쓴다.
static READ_UNIT_WORD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"m[lL]|ML|cc|CC|밀리리터|포|봉").expect("정규식 오류"));
// 약 이름 끝(제형) → 복용 단위.
static POWDER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:산|과립|세립)$").expect("정규식 오류"));
static LIQUID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:시럽|액)$").expect("정규식 오류"));
static PATCH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:패치|플라스터)$").expect("정규식 오류"));
// OCR이 '캡슐'을 틀리게 읽은 글자. '캅셀'은 실제 제품명에도 있어 검색어에서는 그대로 둔다.
static CAPSULE_MISREAD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"캡\s*[술슬셀]").expect("정규식 오류"));
// 모델 답에서 그림 설명(`<img alt="...">`)·태그는 화면 글자가 아니라 건너뛴다.
static IMG_TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<img\b[^>]*>").expect("정규식 오류"));
static SKIP_TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<[^>]*>").expect("정규식 오류"));
// 조제일자 칸 ('조제일 2020.02.07', '조 제 일 자 | 2020.02.13').
static DISPENSE_DATE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"조\s*제\s*일(\s*자)?\s*[:|]?\s*(\d{4})\s*[.\-/년]\s*(\d{1,2})\s*[.\-/월]\s*(\d{1,3})",
    )
    .expect("정규식 오류")
});

/// 줄에서 숫자가 있는 자리 {값 이름: (줄 번호, 시작, 끝)}. 글자 기준 위치다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

/// 약 데이터 조회. Python `DrugsRepository` 중 봉투 분석이 쓰는 네 가지다.
pub trait Catalog {
    fn similar_names(&self, kind: &str, name: &str, limit: i64) -> Vec<String>;
    fn names_containing(&self, kind: &str, part: &str, limit: i64) -> Vec<String>;
    fn names_starting(&self, kind: &str, prefix: &str, limit: i64) -> Vec<String>;
    fn names_by_letters(&self, kind: &str, name: &str, limit: i64) -> Vec<String>;
}

/// 글자 읽기. Python `OCRProvider` 중 봉투 분석이 쓰는 둘이다.
pub trait OcrSource {
    fn read(&self, image: &[u8], progress: Option<OcrProgress<'_>>)
    -> Result<OcrReading, AppError>;
    fn read_larger(
        &self,
        image: &[u8],
        on_start: Option<&dyn Fn()>,
    ) -> Result<Option<OcrReading>, AppError>;
}

/// 빈칸으로 둔 흐린 글자 하나 ('푸밍정'의 '밍' → 앞 '푸', 뒤 '정').
#[derive(Debug, Clone)]
pub struct BlankQuery {
    pub front: String,
    pub back: String,
}

impl BlankQuery {
    /// 견주는 모양 ('푸.정'). 어느 한 글자가 들어가면 맞는다.
    pub fn pattern(&self) -> String {
        format!(
            "{}.{}",
            regex::escape(&self.front),
            regex::escape(&self.back)
        )
    }

    /// 제품명(괄호·함량·띄어쓰기 뺌)이 빈칸 모양과 맞는지.
    pub fn is_match(&self, text: &str) -> bool {
        let body: Vec<char> = text.chars().collect();
        let front: Vec<char> = self.front.chars().collect();
        let back: Vec<char> = self.back.chars().collect();
        body.len() == front.len() + 1 + back.len()
            && body.starts_with(&front)
            && body.ends_with(&back)
    }
}

/// 공공 API 조회를 좁히는 추가 조건.
#[derive(Debug, Clone)]
pub enum NearQuery {
    /// 앞의 또렷한 글자로 찾은 읽은 이름들 (글자 → 이름 목록).
    Names(Vec<String>),
    /// 흐린 글자 하나를 빈칸으로 둔 모양들 (글자 → 빈칸 모양 목록).
    Blanks(Vec<BlankQuery>),
}

/// 공공 API 조회. 검색어를 찾아 약 데이터에 넣고, 무엇을 답했는지 `report`에 남긴다.
///
/// `report`가 없으면(`None`) 허가정보를 모르는 조회 함수로 보고 '확인하지 못했어요'로 표시하지 않는다.
pub trait Lookup {
    fn lookup(&mut self, terms: Vec<String>, near: Option<HashMap<String, NearQuery>>);
    fn report(&self) -> Option<&PermitReport>;
}

/// 봉투가 아닌 사진(약 상자·처방전)에서 약 이름을 고르는 규칙.
pub type OtherNames<'a> = Option<&'a dyn Fn(&[String]) -> Vec<String>>;
/// 지금 찾는 약들을 알린다 (스트림 `search` 줄). Python `TellDrugs`와 같음.
pub type TellDrugs<'a> = Option<&'a dyn Fn(&[EnvelopeDrug])>;
/// 지금 찾는 약 이름들과 읽은 약의 수. Python `on_search`와 같음.
pub type OnSearch<'a> = Option<&'a dyn Fn(&[String], usize)>;

/// 바이트 위치를 글자 위치로 바꾼다 (글자 경계가 아니어도 끊지 않는다).
fn char_idx(text: &str, byte_idx: usize) -> usize {
    let mut count = 0;
    for (b, _) in text.char_indices() {
        if b >= byte_idx {
            break;
        }
        count += 1;
    }
    count
}

// 함량 숫자를 읽는 규칙.
static NUMBER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").expect("정규식 오류"));

/// 점수를 볼 글자: 한글·영문·숫자 (괄호·띄어쓰기는 뺀다).
fn is_scored_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || ('가'..='힣').contains(&c)
}

/// 제형을 보려고 괄호와 끝의 함량을 뺀다 ('해열진통정500mg (예시)' → '해열진통정').
fn base_name(name: &str) -> String {
    STRENGTH_RE
        .replace_all(&PAREN_RE.replace_all(name, ""), "")
        .trim()
        .to_string()
}

/// 제형 확인용: `base_name`에서 띄어쓰기까지 뺀다.
fn form_base(name: &str) -> String {
    base_name(name).split_whitespace().collect()
}

/// 칸의 글자가 '...'으로 잘려 있는지 (뒤에 붙은 [약 종류]는 빼고 본다).
fn truncated(cell: &str) -> bool {
    TRUNCATED_RE.is_match(&CATEGORY_RE.replace_all(cell, ""))
}

/// 이름 앞뒤의 특수 문자와 짝 없는 괄호를 뗀다.
fn trim_edges(text: &str) -> String {
    let mut name = EDGE_TAIL_RE
        .replace_all(&EDGE_LEAD_RE.replace_all(text, ""), "")
        .to_string();
    while name.ends_with(')') && name.matches(')').count() > name.matches('(').count() {
        name = EDGE_TAIL_RE
            .replace_all(&name[..name.len() - 1], "")
            .to_string();
    }
    while name.starts_with('(') && name.matches('(').count() > name.matches(')').count() {
        name = EDGE_LEAD_RE
            .replace_all(&name[name.find('(').map_or(0, |i| i + 1)..], "")
            .to_string();
    }
    name
}

/// 칸 하나가 약 이름이면 이름을 돌려준다.
fn name_from_cell(cell: &str) -> Option<String> {
    // 괄호 앞 '_'도 뗀다 (실측: '*코푸시럽_(0.2g,3mg)').
    let mut name = OPEN_TAIL_RE
        .replace_all(
            &LEAD_MARK_RE.replace_all(&trim_edges(&CATEGORY_RE.replace_all(cell, "")), ""),
            "",
        )
        .to_string();
    name = UNDERSCORE_PAREN_RE.replace_all(&name, "(").to_string();
    if name.chars().count() < 2
        || !name
            .chars()
            .any(|c| c.is_ascii_alphabetic() || ('가'..='힣').contains(&c))
        || NOT_NAME_RE.is_match(&name)
    {
        return None;
    }
    // 숫자로 시작하는 칸은 이름이 아니다 (표의 '1정' 칸이 '정'으로 끝나도).
    if name.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    // 효능 문장은 쉼표·띄어쓰기가 많다. 괄호 속 쉼표는 함량이라 괜찮다.
    if PAREN_RE.replace_all(&name, "").contains(',')
        || base_name(&name).chars().filter(|c| *c == ' ').count() > 1
    {
        return None;
    }
    if FORM_END_RE.is_match(&form_base(&name)) {
        return Some(name);
    }
    // '...'으로 잘린 이름은 끝(제형)이 없어도 이름으로 본다. 설명 문장은 빼고 개수 센다.
    if truncated(cell)
        && !name.contains(' ')
        && name.chars().filter(|c| ('가'..='힣').contains(c)).count() >= 2
    {
        return Some(name);
    }
    // 이름 바로 뒤에 [약 종류]가 붙은 띄어쓰기 없는 낱말은 끝 글자를 틀리게 읽었어도 이름으로 본다.
    if CATEGORY_WORD_RE.is_match(cell) && !name.contains(' ') {
        return Some(name);
    }
    None
}

/// 복용방법 표 안에서만 쓰는 느슨한 이름: 끝 글자(제형)를 틀리게 읽었어도 이름 모양이면 받는다.
fn loose_name(cell: &str) -> Option<String> {
    if cell.trim_start().starts_with(['-', '·', '•']) || HEADER_REST_RE.is_match(cell) {
        return None;
    }
    let name = trim_edges(&CATEGORY_RE.replace_all(cell, ""));
    let base = base_name(&name);
    if base.chars().count() < 2
        || !base
            .chars()
            .any(|c| c.is_ascii_alphabetic() || ('가'..='힣').contains(&c))
        || NOT_NAME_RE.is_match(&name)
        || name.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return None;
    }
    if name.contains(',') || base.split_whitespace().count() - 1 > 1 {
        return None;
    }
    Some(name)
}

/// 1회 양의 끝 0을 뺀다 ('1.00' → '1', '0.50' → '0.5').
fn amount(text: &str) -> String {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text.to_string()
    }
}

/// 칸 하나에서 복용방법을 찾는다: (1회 양, 읽은 단위, 하루 횟수, 일수).
fn dosage_from_cell(cell: &str) -> Option<(String, String, i64, i64)> {
    static DOSAGE_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(DOSAGE_SRC).expect("정규식 오류"));
    let squeezed: String = cell.split_whitespace().collect();
    let m = DOSAGE_RE.captures(&squeezed)?;
    // '1일3회3일분'은 봉투 아래 안내 칸 (1회 양이 아님).
    if m.get(2).is_some_and(|g| g.as_str().starts_with('일')) {
        return None;
    }
    let times: i64 = m.get(3)?.as_str().parse().ok()?;
    let days: i64 = m.get(4)?.as_str().parse().ok()?;
    if !(1..=12).contains(&times) || !(1..=365).contains(&days) {
        return None;
    }
    Some((
        amount(m.get(1)?.as_str()),
        m.get(2).map_or("", |g| g.as_str()).to_string(),
        times,
        days,
    ))
}

/// 약 이름의 제형으로 정한 단위: 정·캡슐·포(가루약)·mL(물약)·매(붙이는 약). 모르면 `None`.
fn name_unit(name: Option<&str>) -> Option<String> {
    let base = form_base(name?);
    if CAPSULE_RE.is_match(&base) {
        return Some("캡슐".to_string());
    }
    if base.ends_with('정') {
        return Some("정".to_string());
    }
    if POWDER_RE.is_match(&base) {
        return Some("포".to_string());
    }
    if LIQUID_RE.is_match(&base) {
        return Some("mL".to_string());
    }
    if PATCH_RE.is_match(&base) {
        return Some("매".to_string());
    }
    None
}

/// 봉투에서 읽은 단위 글자를 단위로 바꾼다 ('mL씩' → 'mL', '봉' → '포'). 모르는 글자면 `None`.
fn read_unit(text: &str) -> Option<String> {
    let bare = text.trim();
    if bare.starts_with("캡슐") {
        return Some("캡슐".to_string());
    }
    if bare.starts_with('정') {
        return Some("정".to_string());
    }
    let m = READ_UNIT_WORD_RE.find(bare)?;
    if m.as_str() == "포" || m.as_str() == "봉" {
        Some("포".to_string())
    } else {
        Some("mL".to_string())
    }
}

/// 복용 단위를 정한다.
///
/// 정·캡슐은 약 이름의 제형을 먼저 쓴다 (OCR이 단위 글자를 자주 틀리게 읽음).
/// 물약·가루약은 이름만으로 mL인지 포인지 확실하지 않아 봉투에 읽힌 mL·포·봉을 먼저 쓰고,
/// 못 읽었으면 이름으로 정한다. 이름으로도 모르면 읽은 단위가 정·캡슐일 때만 쓴다.
pub fn unit_for(name: Option<&str>, read: &str) -> Option<String> {
    let by_name = name_unit(name);
    if by_name.as_deref() == Some("정") || by_name.as_deref() == Some("캡슐") {
        return by_name;
    }
    let seen = read_unit(read);
    if seen.as_deref() == Some("mL") || seen.as_deref() == Some("포") {
        return seen;
    }
    by_name.or(seen)
}

/// 약 봉투·약제비 영수증 사진인지 (약 표 제목이나 영수증 제목이 있음).
pub fn looks_like_envelope(lines: &[String]) -> bool {
    lines.iter().any(|line| {
        HEADER_RE.is_match(line) || RECEIPT_TITLE_RE.is_match(line) || line.contains("영수증")
    })
}

/// 표 제목 줄의 위치. 못 읽었으면 `None`.
fn header_index(lines: &[String]) -> Option<usize> {
    lines.iter().position(|line| HEADER_RE.is_match(line))
}

/// 표 제목 줄 다음부터 약을 찾는다 (여러 줄로 나뉜 제목의 나머지 줄도 건너뜀).
fn body_start(lines: &[String]) -> usize {
    let Some(i) = header_index(lines) else {
        return 0;
    };
    let mut i = i + 1;
    while i < lines.len() && HEADER_REST_RE.is_match(&lines[i]) {
        i += 1;
    }
    i
}

/// 숫자만 있는 복용방법 표('투약량 | 횟수 | 일수')가 있는지.
fn has_dosage_table(lines: &[String]) -> bool {
    if lines.iter().any(|line| DOSAGE_HEADER_RE.is_match(line)) {
        return true;
    }
    let Some(i) = header_index(lines) else {
        return false;
    };
    let mut head = String::new();
    for line in &lines[i..body_start(lines)] {
        head.extend(line.split_whitespace());
    }
    head = head.replace('|', "");
    (head.contains("투약량") || head.contains("1회"))
        && (head.contains("횟수") || head.contains("투여"))
        && head.contains("일수")
}

/// 영수증 금액·고르는 칸이 있는 줄.
fn receipt_line(line: &str) -> bool {
    if RECEIPT_MARK_RE.is_match(line) {
        return true;
    }
    line.split('|').any(|c| {
        let cell = c.trim();
        MONEY_CELL_RE.is_match(cell)
    })
}

/// '약사·의사' 뒤에 조사가 붙지 않은 채로 나오는지 (안내 문장이 아닌 개인정보 줄).
fn has_bare_title(line: &str, title: &str, particles: &[char]) -> bool {
    let body: Vec<char> = line.chars().collect();
    let mark: Vec<char> = title.chars().collect();
    if mark.is_empty() {
        return false;
    }
    body.windows(mark.len())
        .enumerate()
        .filter(|(_, w)| *w == mark.as_slice())
        .any(|(i, _)| {
            let next = body.get(i + mark.len());
            next.is_none_or(|c| !particles.contains(c))
        })
}

/// 개인정보 줄인지. '약사와 상담하세요' 같은 안내 문장은 남긴다.
fn is_private(line: &str) -> bool {
    if PRIVATE_RE.is_match(line) {
        return true;
    }
    has_bare_title(line, "약사", &['와', '과', '에', '나', '·'])
        || has_bare_title(line, "의사", &['항', '와', '과', '에', '나', '·'])
}

/// 화면에 보여 줄 읽은 글자의 줄 번호: 표 제목 줄부터, 개인정보 줄은 뺀다.
pub fn public_line_numbers(lines: &[String]) -> Vec<usize> {
    let start = header_index(lines).unwrap_or(0);
    (start..lines.len())
        .filter(|&i| !is_private(&lines[i]) && !PICTURE_TEXT_RE.is_match(&lines[i]))
        .collect()
}

/// 화면에 보여 줄 읽은 글자.
pub fn public_lines(lines: &[String]) -> Vec<String> {
    public_line_numbers(lines)
        .into_iter()
        .map(|i| lines[i].clone())
        .collect()
}

/// 같은 이름인지 (띄어쓰기를 빼고 견준다). 둘 중 하나라도 비었으면 거짓.
fn same(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => {
            let norm = |s: &str| s.split_whitespace().collect::<String>();
            !x.is_empty() && !y.is_empty() && norm(x) == norm(y)
        }
        _ => false,
    }
}

/// 표·문장에서 읽은 복용방법 값 (이름은 따로). `src`는 숫자 자리다.
#[derive(Debug, Clone, Default)]
struct Partial {
    amount: Option<String>,
    read_unit: Option<String>,
    times: Option<i64>,
    days: Option<i64>,
    timing: Option<String>,
    src: HashMap<String, Span>,
}

/// 추출 중인 약 하나.
#[derive(Debug, Clone)]
struct Work {
    drug: EnvelopeDrug,
    read_unit: String,
    src: HashMap<String, Span>,
}

/// 문장으로 쓴 복용방법 줄을 읽는다: 앞에 약 이름이 있으면 이름도.
fn sentence_dosage(line: &str, index: usize) -> Option<(Option<String>, Partial)> {
    let m = SENTENCE_DOSAGE_RE.captures(line)?;
    let times: i64 = m.get(3)?.as_str().parse().ok()?;
    if !(1..=12).contains(&times) {
        return None;
    }
    let head = line[..m.get(0)?.start()]
        .trim_matches([' ', '·', '•', '-', ':', '：'])
        .to_string();
    let rest = &line[m.get(0)?.end()..];
    let days = SENTENCE_DAYS_RE
        .captures(rest)
        .and_then(|d| d.get(1)?.as_str().parse::<i64>().ok())
        .filter(|d| (1..=365).contains(d));
    let timing = TIMING_RE
        .find(rest)
        .map(|t| t.as_str().split_whitespace().collect::<Vec<_>>().join(" "));
    let mut found = Partial {
        amount: Some(amount(m.get(1)?.as_str())),
        read_unit: Some(m.get(2).map_or("", |g| g.as_str()).to_string()),
        times: Some(times),
        days,
        timing,
        ..Partial::default()
    };
    // 자리는 줄 전체 기준 글자 위치로 잰다.
    found.src.insert(
        "amount".to_string(),
        Span {
            line: index,
            start: char_idx(line, m.get(1)?.start()),
            end: char_idx(line, m.get(1)?.end()),
        },
    );
    found.src.insert(
        "times".to_string(),
        Span {
            line: index,
            start: char_idx(line, m.get(3)?.start()),
            end: char_idx(line, m.get(3)?.end()),
        },
    );
    if m.get(2).is_some_and(|g| !g.as_str().is_empty()) {
        found.src.insert(
            "read_unit".to_string(),
            Span {
                line: index,
                start: char_idx(line, m.get(2)?.start()),
                end: char_idx(line, m.get(2)?.end()),
            },
        );
    }
    if let Some(d) = SENTENCE_DAYS_RE.captures(rest) {
        found.src.insert(
            "days".to_string(),
            Span {
                line: index,
                start: char_idx(line, m.get(0)?.end() + d.get(1)?.start()),
                end: char_idx(line, m.get(0)?.end() + d.get(1)?.end()),
            },
        );
    }
    let name = if head.is_empty() {
        None
    } else {
        name_from_cell(&head)
    };
    Some((name, found))
}

/// '1회투약량 1'로 시작하는 줄과 (필요하면) 다음 줄에서 복용방법을 읽는다. (찾은 값, 쓴 줄 수).
fn labeled_dosage(lines: &[String], index: usize) -> Option<(Partial, usize)> {
    let m = LABEL_AMOUNT_RE.captures(&lines[index])?;
    let mut found = Partial {
        amount: Some(amount(m.get(1)?.as_str())),
        ..Partial::default()
    };
    found.src.insert(
        "amount".to_string(),
        Span {
            line: index,
            start: char_idx(&lines[index], m.get(1)?.start()),
            end: char_idx(&lines[index], m.get(1)?.end()),
        },
    );
    let mut used = 1;
    for (key, pattern, low, high) in [
        ("times", &*LABEL_TIMES_RE, 1, 12),
        ("days", &*LABEL_DAYS_RE, 1, 365),
    ] {
        for i in [index, index + 1] {
            let Some(text) = lines.get(i) else {
                continue;
            };
            let Some(hit) = pattern.captures(text) else {
                continue;
            };
            let Ok(value) = hit.get(1)?.as_str().parse::<i64>() else {
                continue;
            };
            if !(low..=high).contains(&value) {
                continue;
            }
            match key {
                "times" => found.times = Some(value),
                _ => found.days = Some(value),
            }
            found.src.insert(
                key.to_string(),
                Span {
                    line: i,
                    start: char_idx(text, hit.get(1)?.start()),
                    end: char_idx(text, hit.get(1)?.end()),
                },
            );
            used = used.max(i - index + 1);
            break;
        }
    }
    if found.times.is_none() && found.days.is_none() {
        return None;
    }
    Some((found, used))
}

/// 표에서 읽은 값을 먼저 쓰고, 비어 있는 값만 문장에서 읽은 값으로 채운다.
fn fill(target: &mut Work, found: &Partial) {
    if target.drug.amount.is_none()
        && let Some(v) = &found.amount
    {
        target.drug.amount = Some(v.clone());
        if let Some(s) = found.src.get("amount") {
            target.src.insert("amount".to_string(), s.clone());
        }
    }
    if target.read_unit.is_empty()
        && let Some(v) = &found.read_unit
    {
        target.read_unit = v.clone();
        if let Some(s) = found.src.get("read_unit") {
            target.src.insert("read_unit".to_string(), s.clone());
        }
    }
    if target.drug.times_per_day.is_none()
        && let Some(v) = found.times
    {
        target.drug.times_per_day = Some(v);
        if let Some(s) = found.src.get("times") {
            target.src.insert("times".to_string(), s.clone());
        }
    }
    if target.drug.days.is_none()
        && let Some(v) = found.days
    {
        target.drug.days = Some(v);
        if let Some(s) = found.src.get("days") {
            target.src.insert("days".to_string(), s.clone());
        }
    }
    if target.drug.timing.is_none()
        && let Some(v) = &found.timing
    {
        target.drug.timing = Some(v.clone());
    }
}

/// 줄에서 (1회 양, 하루 횟수, 일수) 숫자가 있는 자리. 읽은 값과 다르면 비운다.
fn dosage_spans(
    line: &str,
    index: usize,
    dosage_table: bool,
    values: (&str, i64, i64),
) -> HashMap<String, Span> {
    let try_one = |pattern: &Regex| -> Option<HashMap<String, Span>> {
        let m = pattern.captures(line)?;
        let got_times: Option<i64> = m.get(2)?.as_str().parse().ok();
        let got_days: Option<i64> = m.get(3)?.as_str().parse().ok();
        if (amount(m.get(1)?.as_str()).as_str(), got_times, got_days)
            != (values.0, Some(values.1), Some(values.2))
        {
            return None;
        }
        let mut spans = HashMap::new();
        for (key, g) in [("amount", 1), ("times", 2), ("days", 3)] {
            spans.insert(
                key.to_string(),
                Span {
                    line: index,
                    start: char_idx(line, m.get(g)?.start()),
                    end: char_idx(line, m.get(g)?.end()),
                },
            );
        }
        // 1회 양과 횟수 사이의 단위 글자 ('5mL씩', '1포') 자리.
        let gap = line.get(m.get(1)?.end()..m.get(2)?.start())?;
        if let Some(unit) = READ_UNIT_WORD_RE.find(gap) {
            spans.insert(
                "read_unit".to_string(),
                Span {
                    line: index,
                    start: char_idx(line, m.get(1)?.end() + unit.start()),
                    end: char_idx(line, m.get(1)?.end() + unit.end()),
                },
            );
        }
        Some(spans)
    };
    if dosage_table && let Some(spans) = try_one(&NUMBER_DOSAGE_RE) {
        return spans;
    }
    if let Some(spans) = try_one(&SPLIT_NUMBERS_RE) {
        return spans;
    }
    try_one(&LOOSE_DOSAGE_RE).unwrap_or_default()
}

/// 빈 약 하나.
fn blank_work() -> Work {
    Work {
        drug: EnvelopeDrug {
            name: None,
            amount: None,
            unit: None,
            times_per_day: None,
            days: None,
            timing: None,
            verified: false,
            unclear: false,
            read_text: None,
            truncated: false,
            not_found: false,
            cancelled: None,
            cancelled_date: None,
            lookup_failed: false,
            unclear_fields: Vec::new(),
            suggestions: Vec::new(),
            suggestion_units: HashMap::new(),
        },
        read_unit: String::new(),
        src: HashMap::new(),
    }
}

/// OCR 줄에서 약 이름과 복용방법을 짝지어 뽑는다 (숫자 자리는 함께).
///
/// 약 이름 칸이 나오면 새 약을 시작하고, 그 뒤 처음 나오는 복용방법을 그 약에 붙인다.
/// '1회 1정, 1일 3회' 같은 문장은 앞에 적힌 이름과 같은 약에 붙여 빈 값만 채운다.
/// 이름 없이 복용방법만 읽혔으면 이름을 비워 둔다 (지어내지 않음).
fn extract_works(lines: &[String]) -> Vec<Work> {
    let mut drugs: Vec<Work> = Vec::new();
    // 숫자만 있는 복용방법 표('투약량 | 횟수 | 일수')가 있는지. 약은 표 제목 줄 아래에서만 찾는다.
    let dosage_table = has_dosage_table(lines);
    // 복용방법 표 안에서 끝 글자를 틀리게 읽은 이름 (다음 숫자 칸에 붙인다).
    let mut loose: Option<String> = None;
    let mut in_receipt = false;
    // 복용방법 표에서 '약 이름 → (약 종류)' 줄 다음이면 복용방법 숫자가 나올 때까지 이름을 찾지 않는다.
    let mut in_ingredients = false;
    // 이름표 복용방법('1회투약량 1')이 이름보다 먼저 읽혔을 때 다음 이름에 붙일 값.
    let mut pending: Option<Partial> = None;
    let mut skip_until = 0;
    let start = body_start(lines);
    for (index, line) in lines.iter().enumerate().skip(start) {
        if index < skip_until {
            continue;
        }
        let original = line.clone();
        // 약제비 영수증 칸(제목 줄부터 다음 표 제목 전까지)과 금액·고르는 칸이 있는 줄에서는 찾지 않는다.
        if RECEIPT_TITLE_RE.is_match(line) && !line.contains('|') {
            in_receipt = true;
        } else if HEADER_RE.is_match(line) {
            in_receipt = false;
        }
        if in_receipt || receipt_line(line) {
            continue;
        }
        if let Some((found, used)) = labeled_dosage(lines, index) {
            skip_until = index + used;
            if drugs.last().is_some_and(|d| d.drug.amount.is_none()) {
                // 복용방법을 아직 못 찾은 바로 앞 약의 것.
                if let Some(last) = drugs.last_mut() {
                    fill(last, &found);
                }
            } else {
                if let Some(old) = pending.take() {
                    // 이름을 못 찾은 복용방법은 이름을 비워 둔다 (지어내지 않음).
                    let mut empty = blank_work();
                    fill(&mut empty, &old);
                    drugs.push(empty);
                }
                pending = Some(found);
            }
            continue;
        }
        if let Some((name, found)) = sentence_dosage(line, index) {
            let target = drugs
                .iter_mut()
                .find(|d| same(d.drug.name.as_deref(), name.as_deref()));
            let target = match target {
                Some(t) => Some(t),
                None if name.is_none() => drugs.iter_mut().rev().find(|d| d.drug.amount.is_none()),
                None => None,
            };
            match target {
                Some(t) => fill(t, &found),
                None => {
                    let mut work = blank_work();
                    work.drug.name = name;
                    fill(&mut work, &found);
                    drugs.push(work);
                }
            }
            continue;
        }
        if dosage_table
            && CATEGORY_LINE_RE.is_match(line)
            && (loose.is_some() || drugs.last().is_some_and(|d| d.drug.amount.is_none()))
        {
            in_ingredients = true;
            continue;
        }
        let mut line = SPLIT_DOSAGE_RE
            .replace_all(line, "${1}씩${2}회${3}일분")
            .to_string();
        if dosage_table {
            line = NUMBER_DOSAGE_RE
                .replace_all(&line, |caps: &regex::Captures| {
                    format!("| {}씩{}회{}일분", &caps[1], &caps[2], &caps[3])
                })
                .to_string();
        }
        for cell in line.split('|') {
            let cell = cell.trim();
            if let Some((amount, read, times, days)) = dosage_from_cell(cell) {
                if drugs.last().is_none_or(|d| d.drug.amount.is_some()) {
                    // 이름 칸을 못 알아봤으면 표 안에서 바로 앞에 읽은 이름 모양의 글자를 쓴다.
                    let mut work = blank_work();
                    work.drug.name = loose.clone();
                    drugs.push(work);
                }
                loose = None;
                in_ingredients = false;
                if let Some(last) = drugs.last_mut() {
                    last.drug.amount = Some(amount.clone());
                    last.read_unit = read.clone();
                    last.drug.times_per_day = Some(times);
                    last.drug.days = Some(days);
                    last.src = dosage_spans(&original, index, dosage_table, (&amount, times, days));
                }
                continue;
            }
            if in_ingredients {
                continue;
            }
            if let Some(name) = name_from_cell(cell) {
                // 같은 이름 줄을 연달아 두 번 읽으면 같은 약으로 본다.
                if drugs.last().is_some_and(|d| {
                    d.drug.amount.is_none() && same(d.drug.name.as_deref(), Some(&name))
                }) {
                    continue;
                }
                let mut work = blank_work();
                work.drug.name = Some(name);
                work.drug.truncated = truncated(cell);
                drugs.push(work);
                loose = None;
                if let Some(found) = pending.take()
                    && let Some(last) = drugs.last_mut()
                {
                    fill(last, &found);
                }
            } else if dosage_table && let Some(candidate) = loose_name(cell) {
                loose = Some(candidate);
            }
        }
    }
    if let Some(found) = pending {
        let mut empty = blank_work();
        fill(&mut empty, &found);
        drugs.push(empty);
    }
    if dosage_table {
        // 복용방법 표가 있으면 표의 약만 보여 준다. 표 밖(복약안내 칸)에 이름만 따로 적힌 약은 뺀다.
        drugs.retain(|d| d.drug.amount.is_some());
    }
    drugs
}

/// OCR 줄에서 약 이름과 복용방법을 뽑는다 (숫자 자리는 뺀 것).
pub fn extract_envelope_drugs(lines: &[String]) -> Vec<EnvelopeDrug> {
    extract_detailed(lines)
        .into_iter()
        .map(|(d, _)| d)
        .collect()
}

/// OCR 줄에서 약 이름·복용방법과 숫자 자리까지 뽑는다.
pub fn extract_detailed(lines: &[String]) -> Vec<(EnvelopeDrug, HashMap<String, Span>)> {
    extract_works(lines)
        .into_iter()
        .map(|w| {
            let unit = if w.drug.amount.is_some() {
                unit_for(w.drug.name.as_deref(), &w.read_unit)
            } else {
                None
            };
            let src = w.src.clone();
            let mut drug = w.drug;
            drug.unit = unit;
            (drug, src)
        })
        .collect()
}

/// 이름 비교용: 괄호 속 글자와 띄어쓰기를 뺀다 ('라니스정 (위산과다증약)' → '라니스정').
fn compact(name: &str) -> String {
    PAREN_RE.replace_all(name, "").split_whitespace().collect()
}

/// 같은 약인지 볼 때: NFKC 뒤 `match_name`에서 띄어쓰기까지 뺀다.
/// 한 글자 기호('㎖' 등)는 NFKC에서 풀린다.
fn match_key(name: &str) -> String {
    match_name(&nfkc_fold(name)).split_whitespace().collect()
}

/// 읽은 이름을 약 데이터의 이름으로 고친다. 읽은 이름 뒤의 괄호('(진통제)')는 남긴다.
fn official_name(read: &str, product: &str) -> String {
    static TAIL_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s*\(.*$").expect("정규식 오류"));
    let tail = TAIL_RE.find(read).map_or("", |m| m.as_str());
    format!("{}{}", PAREN_RE.replace_all(product, "").trim(), tail)
}

/// 읽은 이름 하나를 우리 약 데이터와 견준다.
fn check_single_name(drug: EnvelopeDrug, catalog: &dyn Catalog) -> EnvelopeDrug {
    let Some(name) = drug.name.clone() else {
        return drug;
    };
    let query = match_name(&name);
    let found = catalog.similar_names("human", &query, SUGGEST_LIMIT as i64 + 1);
    let same: Vec<String> = found
        .iter()
        .filter(|n| match_key(n) == match_key(&query))
        .cloned()
        .collect();
    if same.is_empty() {
        let mut drug = drug;
        drug.suggestions = found.into_iter().take(SUGGEST_LIMIT).collect();
        return drug;
    }
    let mut drug = drug;
    drug.verified = true;
    // 글자까지 똑같은 약이 있으면 읽은 이름 그대로.
    if !same.iter().any(|n| compact(n) == compact(&name))
        && let Some(first) = same.first()
    {
        drug.name = Some(official_name(&name, first));
    }
    drug
}

/// 읽은 이름을 우리 약 데이터와 견준다: 똑같으면 확인됨, 아니면 비슷한 제품명 제안 (이름은 그대로).
///
/// '캡술·캡셀/캡슐', '그람/그램', 'mg/밀리그램'만 다르면 같은 약으로 보고,
/// 이름도 약 데이터의 이름으로 고쳐 보여 준다.
pub fn check_names(drugs: Vec<EnvelopeDrug>, catalog: &dyn Catalog) -> Vec<EnvelopeDrug> {
    drugs
        .into_iter()
        .map(|d| check_single_name(d, catalog))
        .collect()
}

/// 모델 답 전체 글자와 글자마다의 확신 점수.
fn raw_scores(reading: &OcrReading) -> (String, Vec<f32>) {
    let mut raw = String::new();
    let mut scores = Vec::new();
    for (token, p) in &reading.tokens {
        raw.push_str(token);
        scores.extend(std::iter::repeat_n(*p, token.chars().count()));
    }
    (raw, scores)
}

/// 이름 글자마다 확신 점수 [(글자, 점수)]. 띄어쓰기는 빼고, 점수를 안 보는 글자(괄호 등)는 `None`.
///
/// 같은 이름이 여러 번 있으면 가장 잘 읽힌 곳(가장 낮은 점수가 가장 높은 곳)을 쓴다.
/// 그림 설명(`<img alt>`) 속 글자는 보지 않는다. 점수가 없거나 답에서 이름을 못 찾으면 `None`.
fn name_scores(reading: &OcrReading, bare: &str) -> Option<Vec<(char, Option<f32>)>> {
    if reading.tokens.is_empty() {
        return None;
    }
    let chars: Vec<char> = bare.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.is_empty() {
        return None;
    }
    let (raw, scores) = raw_scores(reading);
    let hidden: Vec<(usize, usize)> = IMG_TAG_RE
        .find_iter(&raw)
        .map(|m| (m.start(), m.end()))
        .collect();
    let escaped: Vec<String> = chars
        .iter()
        .map(|c| regex::escape(&c.to_string()))
        .collect();
    let pattern = Regex::new(&escaped.join(r"\s*")).ok()?;
    // 바이트 위치 → 글자 위치 (이어붙이기 앞의 바이트 수를 센다).
    let mut best: Option<Vec<(char, Option<f32>)>> = None;
    let mut best_low: Option<f32> = None;
    for m in pattern.find_iter(&raw) {
        if hidden.iter().any(|&(a, b)| a <= m.start() && m.start() < b) {
            continue;
        }
        let start_c = char_idx(&raw, m.start());
        let slice: String = raw[m.start()..m.end()]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let slice_chars: Vec<char> = slice.chars().collect();
        if slice_chars.len() != chars.len() {
            continue;
        }
        let mut found = Vec::new();
        let mut k = 0;
        for rc in raw[m.start()..m.end()].chars() {
            if rc.is_whitespace() {
                continue;
            }
            let score = if is_scored_char(rc) {
                Some(scores[start_c + k])
            } else {
                None
            };
            found.push((rc, score));
            k += 1;
        }
        let low = found
            .iter()
            .filter_map(|(_, p)| *p)
            .fold(None, |a: Option<f32>, b| Some(a.map_or(b, |x| x.min(b))));
        if let Some(low) = low
            && best_low.is_none_or(|prev| low > prev)
        {
            best_low = Some(low);
            best = Some(found);
        }
    }
    best
}

/// 약 이름 글자 중 가장 낮은 확신 점수. 점수가 없거나 답에서 이름을 못 찾으면 `None` (검사하지 않음).
///
/// 괄호 속 약 종류('(항불안제)')는 보지 않는다.
pub fn name_confidence(reading: &OcrReading, name: &str) -> Option<f32> {
    let bare = PAREN_RE.replace_all(name, "").trim().to_string();
    let found = name_scores(reading, &bare)?;
    found
        .iter()
        .filter_map(|(_, p)| *p)
        .fold(None, |a: Option<f32>, b| Some(a.map_or(b, |x| x.min(b))))
}

/// 공공 API에서 찾을 검색어: 이름(괄호·함량 뺌)에서 잘 읽은 글자가 이어진 가장 긴 부분.
///
/// 틀린 글자를 빼고 찾는다 ('세브론랩솔' → '세브론'). 2글자보다 짧으면 찾지 않는다.
/// 점수를 못 주는 OCR이면 이름 앞 3글자.
pub fn search_term(reading: &OcrReading, name: &str) -> Option<String> {
    let bare = base_name(name);
    let found = name_scores(reading, &bare);
    let Some(found) = found else {
        let flat: String = bare.split_whitespace().collect();
        return if flat.chars().count() >= 2 {
            Some(flat.chars().take(3).collect())
        } else {
            None
        };
    };
    let mut best = String::new();
    let mut run = String::new();
    for (c, p) in found {
        if p.is_some_and(|v| v >= UNCLEAR_CONFIDENCE) {
            run.push(c);
            if run.chars().count() > best.chars().count() {
                best = run.clone();
            }
        } else {
            run.clear();
        }
    }
    best = CAPSULE_MISREAD_RE.replace_all(&best, "캡슐").to_string();
    if best.chars().count() >= 2 {
        Some(best)
    } else {
        None
    }
}

/// 검색어 끝에서 '캡슐'을 틀리게 읽은 두 글자인지 ('칼셀', '갑낼'). 제대로 읽은 '캡슐·캅셀'은 아니다.
fn is_misread_form(ending: &str) -> bool {
    if ending == "캡슐" || ending == "캅셀" {
        return false;
    }
    let tail: Vec<char> = ending.chars().collect();
    tail.len() == 2
        && ('가'..='힣').contains(&tail[0])
        && ['슐', '슬', '술', '셀', '낼'].contains(&tail[1])
}

/// 끝의 제형('캡슐')을 틀리게 읽은 검색어에서 이름만 ('뮤테란칼셀' → '뮤테란').
/// 제형이 맞거나 3글자보다 짧으면 `None`.
pub fn name_stem(term: Option<&str>) -> Option<String> {
    let term = term?;
    let chars: Vec<char> = term.chars().collect();
    if chars.len() < 2 {
        return None;
    }
    let ending: String = chars[chars.len() - 2..].iter().collect();
    if !is_misread_form(&ending) {
        return None;
    }
    let stem: String = chars[..chars.len() - 2].iter().collect();
    if stem == term || stem.chars().count() < STEM_MIN {
        return None;
    }
    Some(stem)
}

/// 공공 API에서 찾을 검색어: 잘 읽은 부분 + 제형을 뗀 이름 + '캅셀'을 '캡슐'로 바꾼 이름.
fn search_terms(term: &str) -> Vec<String> {
    let mut out = Vec::new();
    for t in [
        term.to_string(),
        name_stem(Some(term)).unwrap_or_default(),
        term.replace("캅셀", "캡슐"),
    ] {
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// 제형을 뗀 이름으로 시작하는 약. 함량 숫자가 같은 것, 글자가 더 닮은 것부터 3개까지.
fn stem_matches(catalog: &dyn Catalog, name: &str, term: Option<&str>) -> Vec<String> {
    let Some(stem) = name_stem(term) else {
        return Vec::new();
    };
    let read = match_key(name);
    let numbers: Vec<String> = NUMBER_RE
        .find_iter(&read)
        .map(|m| m.as_str().to_string())
        .collect();
    let mut found = catalog.names_starting("human", &stem, 30);
    found.sort_by(|a, b| {
        let key_a = match_key(a);
        let key_b = match_key(b);
        let nums_a: Vec<String> = NUMBER_RE
            .find_iter(&key_a)
            .map(|m| m.as_str().to_string())
            .collect();
        let nums_b: Vec<String> = NUMBER_RE
            .find_iter(&key_b)
            .map(|m| m.as_str().to_string())
            .collect();
        let has_a = numbers.iter().all(|n| nums_a.contains(n));
        let has_b = numbers.iter().all(|n| nums_b.contains(n));
        (!has_a)
            .cmp(&!has_b)
            .then_with(|| {
                pill_match::similarity(&read, &key_b)
                    .total_cmp(&pill_match::similarity(&read, &key_a))
            })
            .then_with(|| key_a.chars().count().cmp(&key_b.chars().count()))
    });
    found.truncate(SUGGEST_LIMIT);
    found
}

/// 흐린 글자가 있는 약 이름은 지우고 '읽을 수 없음'으로 표시한다 (지어낸 글자를 보여 주지 않음).
///
/// 약 데이터에 똑같은 이름이 있으면 점수가 낮아도 맞게 읽은 것으로 본다.
/// 제안은 남기고, 흐린 글자를 '?'로 바꾼 읽힌 글자를 같이 준다.
pub fn hide_unclear_names(drugs: Vec<EnvelopeDrug>, reading: &OcrReading) -> Vec<EnvelopeDrug> {
    drugs
        .into_iter()
        .map(|d| {
            let score = if d.name.is_some() && !d.verified && d.cancelled.is_none() {
                d.name.as_deref().and_then(|n| name_confidence(reading, n))
            } else {
                None
            };
            if score.is_some_and(|v| v < UNCLEAR_CONFIDENCE) {
                let read_text = d.name.as_deref().and_then(|n| masked_name(reading, n));
                EnvelopeDrug {
                    name: None,
                    unclear: true,
                    read_text,
                    ..d
                }
            } else {
                d
            }
        })
        .collect()
}

/// 사진에서 읽힌 이름에서 흐린 글자를 '?'로 바꾼다 ('세토?이?서방정').
pub fn masked_name(reading: &OcrReading, name: &str) -> Option<String> {
    let bare = PAREN_RE.replace_all(name, "").trim().to_string();
    let found = name_scores(reading, &bare)?;
    if found.is_empty() {
        return None;
    }
    Some(
        found
            .into_iter()
            .map(|(c, p)| {
                if p.is_some_and(|v| v < UNCLEAR_CONFIDENCE) {
                    '?'
                } else {
                    c
                }
            })
            .collect(),
    )
}

/// 진행 상황에 보여 줄 약 이름. 흐린 글자는 결과 화면처럼 `?`로 가린다 (점수가 없으면 읽은 그대로).
pub fn searching_name(reading: &OcrReading, name: &str) -> String {
    if let Some(masked) = masked_name(reading, name) {
        return masked;
    }
    let bare = PAREN_RE.replace_all(name, "").trim().to_string();
    if bare.is_empty() {
        name.to_string()
    } else {
        bare
    }
}

/// 답의 `from_pos`부터 줄을 찾아 글자마다 점수와 끝난 자리를 돌려준다. 못 찾으면 `None`.
///
/// 줄은 모델 답(HTML)에서 태그를 빼고 만든 것이라, 태그·띄어쓰기·칸 구분을 건너뛰며 맞춘다.
fn align(
    raw: &str,
    scores: &[f32],
    line: &str,
    from_pos: usize,
) -> Option<(Vec<Option<f32>>, usize)> {
    let line_chars: Vec<char> = line.chars().collect();
    let wanted: Vec<(usize, char)> = line_chars
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.is_whitespace() && **c != '|')
        .map(|(i, c)| (i, *c))
        .collect();
    if wanted.is_empty() {
        return None;
    }
    let first = regex::escape(&wanted[0].1.to_string());
    let first_re = Regex::new(&first).ok()?;
    // `from_pos`부터 찾는다 (`regex`에 시작 위치 지정 반복자가 없어 뒤를 잘라 쓴다).
    let tail = raw.get(from_pos.min(raw.len())..).unwrap_or(raw);
    let offset = raw.len() - tail.len();
    for m in first_re.find_iter(tail) {
        let mut found: Vec<Option<f32>> = vec![None; line_chars.len()];
        let mut pos = offset + m.start();
        let mut ok = true;
        for (i, c) in &wanted {
            while let Some(ch) = raw.get(pos..).and_then(|rest| rest.chars().next()) {
                if ch.is_whitespace() || ch == '|' {
                    pos += ch.len_utf8();
                } else if ch == '<' {
                    if let Some(tag) = SKIP_TAG_RE.find_at(raw, pos) {
                        if tag.start() != pos {
                            break;
                        }
                        pos = tag.end();
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            let hit = raw.get(pos..).and_then(|r| r.chars().next()) == Some(*c);
            if !hit {
                ok = false;
                break;
            }
            // 글자 위치의 점수: 답 글자를 순서대로 센다.
            let char_pos = raw[..pos].chars().count();
            found[*i] = scores.get(char_pos).copied();
            pos += c.len_utf8();
        }
        if ok {
            return Some((found, pos));
        }
    }
    None
}

/// 글자 줄 하나의 글자마다 확신 점수 (띄어쓰기·칸 구분 '|'은 `None`).
pub fn line_scores(reading: &OcrReading, line: &str) -> Option<Vec<Option<f32>>> {
    if reading.tokens.is_empty() {
        return None;
    }
    let (raw, scores) = raw_scores(reading);
    align(&raw, &scores, line, 0).map(|(found, _)| found)
}

/// 모든 줄의 글자별 점수. 줄 순서대로 답을 따라가며 찾는다.
pub fn all_line_scores(reading: &OcrReading) -> Vec<Option<Vec<Option<f32>>>> {
    if reading.tokens.is_empty() {
        return vec![None; reading.lines.len()];
    }
    let (raw, scores) = raw_scores(reading);
    let mut result = Vec::new();
    let mut cursor = 0;
    for line in &reading.lines {
        let hit = align(&raw, &scores, line, cursor).or_else(|| align(&raw, &scores, line, 0));
        if let Some((found, end)) = &hit {
            if *end > cursor {
                cursor = *end;
            }
            result.push(Some(found.clone()));
        } else {
            result.push(None);
        }
    }
    result
}

/// 보여 줄 줄마다 흐린 글자의 위치. '읽은 글자 전체 보기'에서 노란 배경으로 칠한다.
///
/// `per_line`이 없으면 줄 점수를 여기서 잰다.
pub fn unclear_marks(
    reading: &OcrReading,
    line_numbers: &[usize],
    per_line: Option<&[Option<Vec<Option<f32>>>]>,
) -> Vec<Vec<i64>> {
    let owned;
    let per_line = match per_line {
        Some(rows) => rows,
        None => {
            owned = all_line_scores(reading);
            &owned
        }
    };
    line_numbers
        .iter()
        .map(|&n| {
            per_line
                .get(n)
                .and_then(|row| row.as_ref())
                .map(|scores| {
                    scores
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| p.is_some_and(|v| v < UNCLEAR_CONFIDENCE))
                        .map(|(i, _)| i as i64)
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect()
}

/// 복용방법 숫자(1회 양·하루 횟수·일수)에 흐린 글자가 있으면 그 값만 지운다.
pub fn hide_unclear_dosage(
    drugs: Vec<EnvelopeDrug>,
    sources: &[HashMap<String, Span>],
    per_line: &[Option<Vec<Option<f32>>>],
) -> Vec<EnvelopeDrug> {
    let fields = [
        ("amount", "amount"),
        ("times", "times_per_day"),
        ("days", "days"),
    ];
    drugs
        .into_iter()
        .zip(sources.iter())
        .map(|(d, src)| {
            let mut drug = d;
            let mut unclear = Vec::new();
            for (key, field) in fields {
                let Some(span) = src.get(key) else {
                    continue;
                };
                let present = match field {
                    "amount" => drug.amount.is_some(),
                    "times_per_day" => drug.times_per_day.is_some(),
                    _ => drug.days.is_some(),
                };
                if !present {
                    continue;
                }
                let scored: Vec<f32> = per_line
                    .get(span.line)
                    .and_then(|row| row.as_ref())
                    .map(|scores| {
                        scores
                            .get(span.start..span.end.min(scores.len()))
                            .unwrap_or(&[])
                            .iter()
                            .filter_map(|p| *p)
                            .collect()
                    })
                    .unwrap_or_default();
                if !scored.is_empty()
                    && scored.iter().fold(f32::INFINITY, |a, b| a.min(*b)) < UNCLEAR_CONFIDENCE
                {
                    match field {
                        "amount" => {
                            drug.amount = None;
                            drug.unit = None;
                        }
                        "times_per_day" => drug.times_per_day = None,
                        _ => drug.days = None,
                    }
                    unclear.push(field.to_string());
                }
            }
            if unclear.is_empty() {
                drug
            } else {
                drug.unclear_fields = unclear;
                drug
            }
        })
        .collect()
}

/// 봉투의 단위 글자가 흐리게 읽혔으면 그 글자는 버리고 이름으로만 단위를 다시 정한다.
pub fn settle_units(
    drugs: Vec<EnvelopeDrug>,
    extracted_names: &[Option<String>],
    sources: &[HashMap<String, Span>],
    per_line: &[Option<Vec<Option<f32>>>],
) -> Vec<EnvelopeDrug> {
    drugs
        .into_iter()
        .zip(extracted_names.iter())
        .zip(sources.iter())
        .map(|((d, original), src)| {
            let mut drug = d;
            if let Some(span) = src.get("read_unit")
                && drug.amount.is_some()
            {
                let scored: Vec<f32> = per_line
                    .get(span.line)
                    .and_then(|row| row.as_ref())
                    .map(|scores| {
                        scores
                            .get(span.start..span.end.min(scores.len()))
                            .unwrap_or(&[])
                            .iter()
                            .filter_map(|p| *p)
                            .collect()
                    })
                    .unwrap_or_default();
                if !scored.is_empty()
                    && scored.iter().fold(f32::INFINITY, |a, b| a.min(*b)) < UNCLEAR_CONFIDENCE
                {
                    drug.unit = unit_for(original.as_deref(), "");
                }
            }
            drug
        })
        .collect()
}

/// '...'으로 잘린 이름은 그 글자로 시작하는 약을 많아도 가장 비슷한 3개까지 맨 앞에 넣는다.
///
/// 잘린 이름은 뒤가 무엇인지 몰라 똑같은 이름이 있어도 '확인됨'으로 보지 않는다.
pub fn add_prefix_matches(drugs: Vec<EnvelopeDrug>, catalog: &dyn Catalog) -> Vec<EnvelopeDrug> {
    drugs
        .into_iter()
        .map(|d| {
            if d.truncated
                && let Some(name) = d.name.clone()
            {
                let found = catalog.names_starting("human", &compact(&name), SUGGEST_LIMIT as i64);
                let mut merged = Vec::new();
                for n in found.into_iter().chain(d.suggestions.clone()) {
                    if !merged.contains(&n) {
                        merged.push(n);
                    }
                    if merged.len() >= SUGGEST_LIMIT {
                        break;
                    }
                }
                return EnvelopeDrug {
                    verified: false,
                    suggestions: merged,
                    ..d
                };
            }
            d
        })
        .collect()
}

/// 잘 읽은 부분(`search_term`)이 제품명에 그대로 들어간 약이 3개 이하면 맨 앞에 넣는다.
pub fn add_part_matches(
    drugs: Vec<EnvelopeDrug>,
    reading: &OcrReading,
    catalog: &dyn Catalog,
) -> Vec<EnvelopeDrug> {
    drugs
        .into_iter()
        .map(|d| {
            let term = if d.name.is_some() && !d.verified {
                d.name.as_deref().and_then(|n| search_term(reading, n))
            } else {
                None
            };
            let Some(term) = term else {
                return d;
            };
            let mut found = catalog.names_containing("human", &term, PART_MATCH_LIMIT as i64 + 1);
            if found.is_empty() {
                // 제형을 틀리게 읽었으면 이름만으로.
                found = stem_matches(catalog, d.name.as_deref().unwrap_or(""), Some(&term));
            }
            if found.is_empty() || found.len() > PART_MATCH_LIMIT {
                return d;
            }
            let both: Vec<String> = d
                .suggestions
                .iter()
                .filter(|n| found.contains(n))
                .cloned()
                .collect();
            let mut merged = Vec::new();
            for n in both.into_iter().chain(found).chain(d.suggestions.clone()) {
                if !merged.contains(&n) {
                    merged.push(n);
                }
                if merged.len() >= SUGGEST_LIMIT {
                    break;
                }
            }
            EnvelopeDrug {
                suggestions: merged,
                ..d
            }
        })
        .collect()
}

/// 흐린 글자도 읽은 그대로 넣은 이름 전체 (괄호·함량·띄어쓰기 뺌).
fn whole_name(name: &str) -> String {
    CAPSULE_MISREAD_RE
        .replace_all(
            &base_name(name).split_whitespace().collect::<String>(),
            "캡슐",
        )
        .to_string()
}

/// 검색어에서 앞·뒤 한 글자를 뺀 검색어 ('액손SR정' → '손SR정', '액손SR').
/// 틀리게 읽었는데 점수가 높아 못 알아챈 이름을 찾으려고. 2글자보다 짧으면 뺀다.
pub fn name_variants(term: &str) -> Vec<String> {
    let chars: Vec<char> = term.chars().collect();
    let mut out = Vec::new();
    let push = |s: String, out: &mut Vec<String>| {
        if s.chars().count() >= 2 && !out.contains(&s) {
            out.push(s);
        }
    };
    if chars.len() >= 2 {
        push(chars[1..].iter().collect(), &mut out);
        push(chars[..chars.len() - 1].iter().collect(), &mut out);
    }
    // 제형까지 틀리게 읽었을 때를 위해 제형을 뗀 이름에서 앞 글자를 뺀 것도.
    if let Some(stem) = name_stem(Some(term)) {
        let stem_chars: Vec<char> = stem.chars().collect();
        if stem_chars.len() >= 2 {
            push(stem_chars[1..].iter().collect(), &mut out);
        }
    }
    out
}

/// 앞·뒤 한 글자를 뺀 검색어로 더 찾아볼지: 확인되지 않고, 잘 읽은 부분이 들어간 제안이 하나도 없을 때.
///
/// 함량·제형만 닮은 엉뚱한 제안이 있다고 멈추지 않게.
fn needs_retry(drug: &EnvelopeDrug, term: &str) -> bool {
    if drug.verified {
        return false;
    }
    let keys: Vec<String> = search_terms(term).iter().map(|t| match_key(t)).collect();
    !drug
        .suggestions
        .iter()
        .any(|n| keys.iter().any(|k| match_key(n).contains(k)))
}

/// 읽은 이름으로 확인되지 않고 맞는 제안도 없는 약은 앞·뒤 한 글자를 뺀 검색어로 한 번 더 찾는다.
///
/// 흐린 글자도 읽은 그대로 넣은 이름 전체에서 뺀다. 이름은 바꾸지 않고 사용자가 고른다.
pub fn retry_with_variants<L: Lookup + ?Sized>(
    drugs: Vec<EnvelopeDrug>,
    reading: &OcrReading,
    catalog: &dyn Catalog,
    lookup: Option<&mut L>,
    tell: TellDrugs<'_>,
) -> Vec<EnvelopeDrug> {
    // 약 순서대로 묻기 위해 `BTreeMap`을 쓴다 (Python 딕셔너리도 넣은 순서대로 돈다).
    let mut variants: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (i, d) in drugs.iter().enumerate() {
        let Some(name) = d.name.as_deref() else {
            continue;
        };
        let whole = whole_name(name);
        let term = search_term(reading, name).unwrap_or_else(|| whole.clone());
        if needs_retry(d, &term) {
            let found = name_variants(&whole);
            if !found.is_empty() {
                variants.insert(i, found);
            }
        }
    }
    if variants.is_empty() {
        return drugs;
    }
    let Some(lookup) = lookup else {
        return drugs;
    };
    if let Some(tell) = tell {
        tell(
            &variants
                .keys()
                .map(|&i| drugs[i].clone())
                .collect::<Vec<_>>(),
        );
    }
    let mut asked = Vec::new();
    for terms in variants.values() {
        for t in terms {
            if !asked.contains(t) {
                asked.push(t.clone());
            }
        }
    }
    lookup.lookup(asked, None);
    let mut result = drugs;
    for (i, terms) in variants {
        let mut d = check_single_name(result[i].clone(), catalog);
        if !d.verified {
            let mut parts = Vec::new();
            for term in &terms {
                let found = catalog.names_containing("human", term, PART_MATCH_LIMIT as i64 + 1);
                if !found.is_empty() && found.len() <= PART_MATCH_LIMIT {
                    parts.extend(found);
                }
            }
            let both: Vec<String> = d
                .suggestions
                .iter()
                .filter(|n| parts.contains(n))
                .cloned()
                .collect();
            let mut merged = Vec::new();
            for n in both.into_iter().chain(parts).chain(d.suggestions.clone()) {
                if !merged.contains(&n) {
                    merged.push(n);
                }
                if merged.len() >= SUGGEST_LIMIT {
                    break;
                }
            }
            d.suggestions = merged;
        }
        result[i] = d;
    }
    result
}

/// 이름에서 첫 흐린 글자 앞의 또렷한 글자. 흐린 글자가 없거나 2글자보다 짧으면 `None`.
pub fn front_part(reading: &OcrReading, name: &str) -> Option<String> {
    let mut run = String::new();
    for (c, p) in name_scores(reading, &base_name(name)).unwrap_or_default() {
        if p.is_none_or(|v| v < UNCLEAR_CONFIDENCE) {
            return if run.chars().count() >= 2 {
                Some(run)
            } else {
                None
            };
        }
        run.push(c);
    }
    None
}

/// 또렷하게 읽은 앞글자로 시작하고 이름 전체도 많이 닮은 약인지.
pub fn is_front_match(name: &str, front: &str, product: &str) -> bool {
    product.starts_with(front)
        && letter_similarity(&base_or_full(name), product) >= FRONT_SIMILARITY
}

/// 앞의 또렷한 글자로 시작하는 닮은 약을 제안하고, 그런 약이 있으면 앞글자가 다른 약은 뺀다.
pub fn add_front_matches(
    drugs: Vec<EnvelopeDrug>,
    reading: &OcrReading,
    catalog: &dyn Catalog,
) -> Vec<EnvelopeDrug> {
    drugs
        .into_iter()
        .map(|d| {
            let front = if d.name.is_some() && !d.verified && !d.truncated {
                d.name.as_deref().and_then(|n| front_part(reading, n))
            } else {
                None
            };
            let Some(front) = front else {
                return d;
            };
            let mut found: Vec<String> = catalog
                .names_starting("human", &front, FRONT_SCAN)
                .into_iter()
                .filter(|n| is_front_match(d.name.as_deref().unwrap_or(""), &front, n))
                .collect();
            if found.is_empty() {
                return d;
            }
            found.sort_by(|a, b| {
                letter_similarity(&base_or_full(d.name.as_deref().unwrap_or("")), b).total_cmp(
                    &letter_similarity(&base_or_full(d.name.as_deref().unwrap_or("")), a),
                )
            });
            let same_front: Vec<String> = d
                .suggestions
                .iter()
                .filter(|n| n.starts_with(&front))
                .cloned()
                .collect();
            let mut merged = Vec::new();
            for n in found.into_iter().chain(same_front) {
                if !merged.contains(&n) {
                    merged.push(n);
                }
                if merged.len() >= SUGGEST_LIMIT {
                    break;
                }
            }
            EnvelopeDrug {
                suggestions: merged,
                ..d
            }
        })
        .collect()
}

/// 확인되지 않은 이름은 자음·모음으로 쪼개 견줘 닮은 약을 '혹시 이 약인가요?'에 넣는다.
///
/// 두 글자가 틀려도 찾는다. 이미 닮은 약이 제안에 있으면 그대로 둔다.
pub fn add_letter_matches(drugs: Vec<EnvelopeDrug>, catalog: &dyn Catalog) -> Vec<EnvelopeDrug> {
    drugs
        .into_iter()
        .map(|d| {
            // '...'으로 잘린 이름은 뒤를 몰라 제형을 견줄 수 없다.
            if d.name.is_some() && !d.verified && !d.truncated {
                let name = d.name.clone().unwrap_or_default();
                let found =
                    catalog.names_by_letters("human", &base_or_full(&name), SUGGEST_LIMIT as i64);
                let mut drug = d;
                if !found.is_empty()
                    && !found.iter().any(|n| drug.suggestions.contains(n))
                    && !stem_in(&drug)
                {
                    let mut merged = Vec::new();
                    for n in found.into_iter().chain(drug.suggestions.clone()) {
                        if !merged.contains(&n) {
                            merged.push(n);
                        }
                        if merged.len() >= SUGGEST_LIMIT {
                            break;
                        }
                    }
                    drug.suggestions = merged;
                }
                // 제형·함량까지 닮은 약을 맨 앞에.
                let base = base_or_full(&name);
                drug.suggestions.sort_by(|a, b| {
                    letter_similarity(&base, b).total_cmp(&letter_similarity(&base, a))
                });
                drug
            } else {
                d
            }
        })
        .collect()
}

/// 괄호를 뺀 이름 전체.
fn base_or_full(name: &str) -> String {
    PAREN_RE.replace_all(name, "").trim().to_string()
}

/// 이름 전체로 찾는 검색어: 괄호·함량을 뺀 이름 + 제형까지 뗀 이름(3글자 이상).
fn whole_terms(name: &str) -> Vec<String> {
    let whole = whole_name(name);
    let stem = FORM_END_RE.replace(&whole, "").to_string();
    let stem = if stem.chars().count() >= STEM_MIN {
        stem
    } else {
        String::new()
    };
    let alt = name_stem(Some(&whole)).unwrap_or(stem);
    let mut out = Vec::new();
    for t in [whole, alt] {
        if t.chars().count() >= STEM_MIN && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// 한글 한 글자를 자음·모음으로 푼다 (Python `NFD`의 한글 범위 대응, 그 외 글자는 그대로).
fn decompose(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        let code = ch as u32;
        if (0xAC00..=0xD7A3).contains(&code) {
            let s = code - 0xAC00;
            for part in [0x1100 + s / 588, 0x1161 + (s % 588) / 28] {
                if let Some(jamo) = char::from_u32(part) {
                    out.push(jamo);
                }
            }
            let tail = s % 28;
            if tail > 0
                && let Some(jamo) = char::from_u32(0x11A7 + tail)
            {
                out.push(jamo);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// 처음 읽은 이름과 크게 다시 읽은 이름이 같은 약인지 볼 때의 비슷함.
fn reread_similarity(a: &str, b: &str) -> f64 {
    let score = letter_similarity(&base_or_full(a), &base_or_full(b));
    if score != 0.0 {
        return score;
    }
    // 짧은 이름은 이름 전체를 자음·모음으로 견준다.
    let (x, y) = (form_base(a), form_base(b));
    if x.chars().count().min(y.chars().count()) > SHORT_NAME {
        return 0.0;
    }
    pill_match::similarity(&decompose(&x), &decompose(&y))
}

/// 흐린 글자가 딱 하나인 이름에서 그 글자를 빈칸으로 둔 모양과, 찾을 또렷한 글자.
pub fn blank_pattern(reading: &OcrReading, name: &str) -> Option<(String, BlankQuery)> {
    let scored = name_scores(reading, &base_name(name)).unwrap_or_default();
    let mut blank = Vec::new();
    for (i, (_, p)) in scored.iter().enumerate() {
        if p.is_some_and(|v| v < UNCLEAR_CONFIDENCE) {
            blank.push(i);
        }
    }
    if blank.len() != 1 {
        return None;
    }
    let text: String = scored.iter().map(|(c, _)| *c).collect();
    let chars: Vec<char> = text.chars().collect();
    let at = blank[0];
    let front: String = chars[..at].iter().collect();
    let back: String = chars[at + 1..].iter().collect();
    let mut parts: Vec<(usize, String)> = Vec::new();
    for (len, part) in [
        (front.chars().count(), front.clone()),
        (back.chars().count(), back.clone()),
    ] {
        if !part.is_empty() && !FORM_END_RE.replace_all(&part, "").is_empty() {
            parts.push((len, part));
        }
    }
    // 더 긴 또렷한 부분으로 찾는다 (같으면 앞).
    parts.sort_by_key(|a| std::cmp::Reverse(a.0));
    let (_, term) = parts.into_iter().next()?;
    Some((term, BlankQuery { front, back }))
}

/// 빈칸 모양과 맞는 약이 3개 이하일 때만 (많으면 어느 약인지 알 수 없음). 함량 숫자를 읽었으면 함량도 같은 약만.
fn blank_matches(catalog: &dyn Catalog, name: &str, blank: &BlankQuery) -> Vec<String> {
    let numbers: Vec<String> = NUMBER_RE
        .find_iter(&PAREN_RE.replace_all(name, ""))
        .map(|m| m.as_str().to_string())
        .collect();
    let found: Vec<String> = catalog
        .names_containing("human", &blank_query_term(blank), BLANK_SCAN)
        .into_iter()
        .filter(|n| {
            blank.is_match(&form_base(n))
                && (numbers.is_empty()
                    || NUMBER_RE
                        .find_iter(&PAREN_RE.replace_all(&match_name(n), ""))
                        .map(|m| m.as_str().to_string())
                        .collect::<Vec<_>>()
                        == numbers)
        })
        .collect();
    if found.len() <= PART_MATCH_LIMIT {
        found
    } else {
        Vec::new()
    }
}

/// 빈칸에 쓴 또렷한 글자 (앞·뒤 중 긴 쪽).
fn blank_query_term(blank: &BlankQuery) -> String {
    if blank.front.chars().count() >= blank.back.chars().count() {
        blank.front.clone()
    } else {
        blank.back.clone()
    }
}

/// 확인도 제안도 없는 약이 있으면 사진을 크게 키워 한 번 더 읽고, 그 이름을 DB → 공공 API에서 찾는다.
///
/// 다시 읽은 이름도 틀릴 수 있어 이름은 바꾸지 않고, 실제로 있는 약만 제안한다.
/// 다시 읽기가 실패하면 처음 결과를 그대로 쓴다.
#[allow(clippy::too_many_arguments)]
pub fn reread_missing<L: Lookup + ?Sized>(
    drugs: Vec<EnvelopeDrug>,
    ocr: &dyn OcrSource,
    image: &[u8],
    catalog: &dyn Catalog,
    mut lookup: Option<&mut L>,
    progress: Option<OcrProgress<'_>>,
    other_names: OtherNames<'_>,
    tell: TellDrugs<'_>,
) -> Vec<EnvelopeDrug> {
    let missing: Vec<usize> = drugs
        .iter()
        .enumerate()
        .filter(|(_, d)| d.name.is_some() && !d.verified && d.suggestions.is_empty())
        .map(|(i, _)| i)
        .collect();
    if missing.is_empty() {
        return drugs;
    }
    let on_start = || {
        if let Some(notify) = progress {
            notify("reread", None);
        }
        if let Some(tell) = tell {
            tell(
                &missing
                    .iter()
                    .map(|&i| drugs[i].clone())
                    .collect::<Vec<_>>(),
            );
        }
    };
    let reading = match ocr.read_larger(
        image,
        if progress.is_some() {
            Some(&on_start as &dyn Fn())
        } else {
            None
        },
    ) {
        Ok(r) => r,
        Err(_) => return drugs,
    };
    let Some(reading) = reading else {
        return drugs;
    };
    let names: Vec<String> = extract_any(&reading.lines, other_names)
        .into_iter()
        .filter_map(|(d, _)| d.name)
        .collect::<Vec<_>>()
        .into_iter()
        .fold(Vec::new(), |mut acc: Vec<String>, n| {
            if !acc.contains(&n) {
                acc.push(n);
            }
            acc
        });
    let mut pairs: HashMap<usize, String> = HashMap::new();
    for &i in &missing {
        let name = drugs[i].name.clone().unwrap_or_default();
        let mut best = (0.0, String::new());
        for n in &names {
            let score = reread_similarity(&name, n);
            if score > best.0 {
                best = (score, n.clone());
            }
        }
        if best.0 >= REREAD_SIMILARITY {
            pairs.insert(i, best.1);
        }
    }
    if pairs.is_empty() {
        return drugs;
    }
    let mut blanks: HashMap<usize, (String, BlankQuery)> = HashMap::new();
    for (i, n) in &pairs {
        if let Some(found) = blank_pattern(&reading, n) {
            blanks.insert(*i, found);
        }
    }
    let mut result = drugs;
    for attempt in 0..2 {
        // 처음엔 DB만, 못 찾은 약이 남았으면 공공 API에서 찾아 넣고 한 번 더.
        let left: Vec<usize> = pairs
            .keys()
            .filter(|i| result[**i].suggestions.is_empty())
            .copied()
            .collect();
        if attempt == 1 {
            let Some(lookup) = lookup.as_deref_mut() else {
                break;
            };
            let mut terms = Vec::new();
            for i in &left {
                for t in whole_terms(&pairs[i]) {
                    if !terms.contains(&t) {
                        terms.push(t);
                    }
                }
            }
            if terms.is_empty() {
                break;
            }
            let mut near: HashMap<String, NearQuery> = HashMap::new();
            for i in &left {
                if let Some((term, query)) = blanks.get(i)
                    && !terms.contains(term)
                {
                    near.entry(term.clone())
                        .or_insert_with(|| NearQuery::Blanks(Vec::new()));
                    if let Some(NearQuery::Blanks(queries)) = near.get_mut(term) {
                        queries.push(query.clone());
                    }
                }
            }
            // 다시 읽은 글자는 맞아도 점수가 낮을 수 있어 이름 전체와 제형을 뗀 이름으로 찾는다.
            if near.is_empty() {
                lookup.lookup(terms, None);
            } else {
                let mut with_keys = terms;
                for key in near.keys() {
                    if !with_keys.contains(key) {
                        with_keys.push(key.clone());
                    }
                }
                lookup.lookup(with_keys, Some(near));
            }
        }
        for i in left {
            let mut found =
                catalog.names_by_letters("human", &base_or_full(&pairs[&i]), SUGGEST_LIMIT as i64);
            found.retain(|n| !has_inserted_letters(&pairs[&i], n));
            // 흐린 글자를 빈칸으로 둔 이름은 식약처까지 찾은 뒤에만 견준다.
            if found.is_empty()
                && let Some((_, query)) = blanks.get(&i)
                && (attempt == 1 || lookup.is_none())
            {
                found = blank_matches(catalog, &pairs[&i], query);
            }
            if !found.is_empty() {
                result[i].suggestions = found;
            }
        }
    }
    result
}

/// 읽은 이름이 식약처 허가가 끝난 약과 똑같으면 그 사실을 적고 다른 약은 제안하지 않는다.
///
/// 같은 이름으로 허가가 살아 있는 약이 있으면 약 데이터에 들어가 확인됨이 되므로 여기 오지 않는다.
pub fn mark_cancelled(
    drugs: Vec<EnvelopeDrug>,
    report: Option<&PermitReport>,
) -> Vec<EnvelopeDrug> {
    let Some(report) = report else {
        return drugs;
    };
    if report.cancelled.is_empty() {
        return drugs;
    }
    drugs
        .into_iter()
        .map(|d| {
            if d.name.is_some() && !d.verified && !d.truncated {
                let name = d.name.clone().unwrap_or_default();
                let key = match_key(&name);
                let same: Vec<&CancelledPermit> = report
                    .cancelled
                    .iter()
                    .filter(|c| match_key(&c.product_name) == key)
                    .collect();
                if !same.is_empty() {
                    let last = same.iter().max_by(|a, b| {
                        a.date
                            .as_deref()
                            .unwrap_or("")
                            .cmp(b.date.as_deref().unwrap_or(""))
                    });
                    if let Some(last) = last {
                        return EnvelopeDrug {
                            cancelled: Some(last.state.clone()),
                            cancelled_date: last.date.clone(),
                            suggestions: Vec::new(),
                            ..d
                        };
                    }
                }
            }
            d
        })
        .collect()
}

/// 읽은 이름에 없던 글자가 끼어든 다른 약은 제안에서 뺀다. 잘려 인쇄된 이름은 뒤가 더 있어 그대로 둔다.
pub fn drop_inserted(drugs: Vec<EnvelopeDrug>) -> Vec<EnvelopeDrug> {
    drugs
        .into_iter()
        .map(|d| {
            if d.name.is_some() && !d.suggestions.is_empty() && !d.truncated {
                let name = d.name.clone().unwrap_or_default();
                EnvelopeDrug {
                    suggestions: d
                        .suggestions
                        .iter()
                        .filter(|n| !has_inserted_letters(&name, n))
                        .cloned()
                        .collect(),
                    ..d
                }
            } else {
                d
            }
        })
        .collect()
}

/// 허가정보가 제때 답하지 않았거나 시간이 모자라 다 찾아보지 못한 약은 '없는 약'이라고 하지 않는다.
pub fn mark_lookup_failed(
    drugs: Vec<EnvelopeDrug>,
    terms: &[Option<String>],
    report: Option<&PermitReport>,
) -> Vec<EnvelopeDrug> {
    let Some(report) = report else {
        return drugs;
    };
    drugs
        .into_iter()
        .zip(terms.iter())
        .map(|(d, t)| {
            if d.not_found
                && (report.timed_out
                    || t.as_deref()
                        .is_none_or(|term| !report.answered.contains(term)))
            {
                EnvelopeDrug {
                    not_found: false,
                    lookup_failed: true,
                    ..d
                }
            } else {
                d
            }
        })
        .collect()
}

/// 또렷하게 읽었는데 약 데이터에 똑같은 약도 비슷한 약도 없으면 '약 데이터에서 찾지 못했어요'.
///
/// 흐린 글자가 있는 약은 '읽을 수 없어요'(`unclear`)로 따로 보여 준다.
pub fn mark_not_found(drugs: Vec<EnvelopeDrug>) -> Vec<EnvelopeDrug> {
    drugs
        .into_iter()
        .map(|d| {
            if d.name.is_some() && !d.verified && d.suggestions.is_empty() && d.cancelled.is_none()
            {
                EnvelopeDrug {
                    not_found: true,
                    ..d
                }
            } else {
                d
            }
        })
        .collect()
}

/// 검색어가 제품명에 그대로 들어간 약이 검색어마다 3개 이하일 때만 모은다.
fn part_matches(catalog: &dyn Catalog, terms: &[String]) -> Vec<String> {
    let mut parts = Vec::new();
    for term in terms {
        let found = catalog.names_containing("human", term, PART_MATCH_LIMIT as i64 + 1);
        if !found.is_empty() && found.len() <= PART_MATCH_LIMIT {
            parts.extend(found);
        }
    }
    parts
}

/// 분석 결과에서 사용자가 직접 고친 이름을 사진 분석과 같은 기준으로 다시 찾는다.
///
/// 똑같은 약이 있으면 확인됨, 없으면 비슷한 약을 제안한다.
/// 직접 친 이름은 흐린 글자가 없으니 이름 전체를 잘 읽은 부분으로 본다.
pub fn check_edited_name<L: Lookup + ?Sized>(
    catalog: &dyn Catalog,
    name: &str,
    mut lookup: Option<&mut L>,
) -> EnvelopeNameCheckResponse {
    let name = name.trim();
    let mut drugs = vec![blank_work().drug];
    if let Some(first) = drugs.first_mut() {
        first.name = Some(name.to_string());
    }
    drugs = check_names(drugs, catalog);
    let whole = whole_name(name);
    let term = if whole.chars().count() >= 2 {
        Some(whole.clone())
    } else {
        None
    };
    // 공공 API에서 찾아 넣고 다시 견준다.
    let mut report = lookup.as_deref().and_then(|l| l.report().cloned());
    if let Some(lookup) = lookup.as_mut()
        && let Some(term) = term.clone()
        && drugs.first().is_none_or(|d| !d.verified)
    {
        lookup.lookup(search_terms(&term), None);
        report = lookup.report().cloned();
        if let Some(first) = drugs.first_mut() {
            first.suggestions = Vec::new();
        }
        drugs = mark_cancelled(drugs, report.as_ref());
    }
    let not_verified = |drugs: &[EnvelopeDrug]| {
        drugs
            .first()
            .is_some_and(|d| !d.verified && d.cancelled.is_none())
    };
    if let Some(term) = term.clone()
        && not_verified(&drugs)
        && let Some(first) = drugs.first_mut()
    {
        let partial = part_matches(catalog, std::slice::from_ref(&term));
        let parts = if partial.is_empty() {
            stem_matches(catalog, name, Some(&term))
        } else {
            partial
        };
        let both: Vec<String> = first
            .suggestions
            .iter()
            .filter(|n| parts.contains(n))
            .cloned()
            .collect();
        let mut merged = Vec::new();
        for n in both
            .into_iter()
            .chain(parts)
            .chain(first.suggestions.clone())
        {
            if !merged.contains(&n) {
                merged.push(n);
            }
            if merged.len() >= SUGGEST_LIMIT {
                break;
            }
        }
        first.suggestions = merged;
    }
    // 그래도 없으면 앞·뒤 한 글자를 뺀 검색어로 한 번 더.
    if let Some(lookup) = lookup.as_mut()
        && let Some(term) = term.clone()
    {
        let variants = name_variants(&term);
        let should_retry = drugs
            .first()
            .is_some_and(|d| d.cancelled.is_none() && needs_retry(d, &term));
        if should_retry && !variants.is_empty() {
            lookup.lookup(variants.clone(), None);
            drugs = check_names(drugs, catalog);
            if drugs.first().is_some_and(|d| !d.verified)
                && let Some(first) = drugs.first_mut()
            {
                let parts = part_matches(catalog, &variants);
                let mut merged = Vec::new();
                for n in parts.into_iter().chain(first.suggestions.clone()) {
                    if !merged.contains(&n) {
                        merged.push(n);
                    }
                    if merged.len() >= SUGGEST_LIMIT {
                        break;
                    }
                }
                first.suggestions = merged;
            }
            report = lookup.report().cloned();
        }
    }
    if drugs.first().is_some_and(|d| d.cancelled.is_none()) {
        drugs = add_letter_matches(drugs, catalog);
        drugs = drop_inserted(drugs);
        drugs = mark_cancelled(drugs, report.as_ref());
    }
    drugs = mark_not_found(drugs);
    drugs = mark_lookup_failed(drugs, &[term], report.as_ref());
    let marked = drugs.first();
    EnvelopeNameCheckResponse {
        disclaimer: default_disclaimer(),
        name: name.to_string(),
        verified: marked.is_some_and(|d| d.verified),
        suggestions: marked.map(|d| d.suggestions.clone()).unwrap_or_default(),
        suggestion_units: marked
            .map(|d| {
                d.suggestions
                    .iter()
                    .filter_map(|n| unit_for(Some(n), "").map(|u| (n.clone(), u)))
                    .collect()
            })
            .unwrap_or_default(),
        not_found: marked.is_some_and(|d| d.not_found),
        cancelled: marked.and_then(|d| d.cancelled.clone()),
        cancelled_date: marked.and_then(|d| d.cancelled_date.clone()),
        lookup_failed: marked.is_some_and(|d| d.lookup_failed),
    }
}

/// 사진에서 조제일자를 읽는다 ('YYYYMMDD'). 못 읽었으면 `None`.
///
/// 날짜가 여러 개면 약제비 영수증 칸(영수증 제목 줄 아래)의 날짜를 먼저 쓴다.
/// 숫자에 흐린 글자가 있거나 없는 날짜면 쓰지 않는다.
pub fn find_dispense_date(reading: &OcrReading) -> Option<String> {
    let per_line = all_line_scores(reading);
    let mut found: Vec<(bool, String)> = Vec::new();
    let mut in_receipt = false;
    for (i, line) in reading.lines.iter().enumerate() {
        // 영수증 제목은 앞 글자를 틀리게 읽기도 해서 '영수증'만 있어도 영수증 칸으로 본다.
        if RECEIPT_TITLE_RE.is_match(line) || line.contains("영수증") {
            in_receipt = true;
        }
        let Some(m) = DISPENSE_DATE_RE.captures(line) else {
            continue;
        };
        let span = (
            char_idx(line, m.get(2)?.start()),
            char_idx(line, m.get(4)?.end()),
        );
        let digits: Vec<f32> = per_line
            .get(i)
            .and_then(|row| row.as_ref())
            .map(|scores| {
                scores
                    .get(span.0..span.1.min(scores.len()))
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|p| *p)
                    .collect()
            })
            .unwrap_or_default();
        if !digits.is_empty()
            && digits.iter().fold(f32::INFINITY, |a, b| a.min(*b)) < UNCLEAR_CONFIDENCE
        {
            continue;
        }
        let (y, mo, d): (i32, u32, u32) = (
            m.get(2)?.as_str().parse().ok()?,
            m.get(3)?.as_str().parse().ok()?,
            m.get(4)?.as_str().parse().ok()?,
        );
        // Python `date(y, mo, d)`는 연도 1~9999만 받는다 (`NaiveDate`는 0년도 되므로 따로 막는다).
        if y < 1 || chrono::NaiveDate::from_ymd_opt(y, mo, d).is_none() {
            continue;
        }
        found.push((in_receipt, format!("{y:04}{mo:02}{d:02}")));
    }
    let receipt: Vec<String> = found
        .iter()
        .filter(|(r, _)| *r)
        .map(|(_, v)| v.clone())
        .collect();
    if !receipt.is_empty() {
        return receipt.into_iter().next();
    }
    found.into_iter().map(|(_, v)| v).next()
}

/// 확인되지 않은 약의 '혹시 이 약인가요?' 제안을 채운다 (잘 읽은 부분 → 다시 조회 → 잘린 이름 → 자음·모음 → 크게 다시 읽기).
#[allow(clippy::too_many_arguments)]
fn suggest<L: Lookup + ?Sized>(
    drugs: Vec<EnvelopeDrug>,
    ocr: &dyn OcrSource,
    image: &[u8],
    reading: &OcrReading,
    catalog: &dyn Catalog,
    mut lookup: Option<&mut L>,
    progress: Option<OcrProgress<'_>>,
    other_names: OtherNames<'_>,
    tell: TellDrugs<'_>,
) -> Vec<EnvelopeDrug> {
    // 잘린 이름은 그 글자로 시작하는 약을 맨 앞에 (잘 읽은 부분 제안 뒤에 해서 순서가 밀리지 않게).
    let drugs = add_part_matches(drugs, reading, catalog);
    let drugs = retry_with_variants(drugs, reading, catalog, lookup.as_deref_mut(), tell);
    let drugs = add_prefix_matches(drugs, catalog);
    let drugs = drop_inserted(add_front_matches(
        add_letter_matches(drugs, catalog),
        reading,
        catalog,
    ));
    reread_missing(
        drugs,
        ocr,
        image,
        catalog,
        lookup,
        progress,
        other_names,
        tell,
    )
}

/// 봉투 규칙으로 약을 찾고, 하나도 없으면(약 상자·처방전) `other_names`가 고른 이름을 쓴다.
///
/// 봉투·영수증인데 못 찾았으면 쓰지 않는다.
fn extract_any(
    lines: &[String],
    other_names: OtherNames<'_>,
) -> Vec<(EnvelopeDrug, HashMap<String, Span>)> {
    let found = extract_detailed(lines);
    let Some(other_names) = other_names else {
        return found;
    };
    if !found.is_empty() || looks_like_envelope(lines) {
        return found;
    }
    let names = other_names(&public_lines(lines));
    names
        .into_iter()
        .map(|n| {
            let mut drug = blank_work().drug;
            drug.name = Some(n);
            (drug, HashMap::new())
        })
        .collect()
}

/// 사진 → 약 이름·복용방법. 우리 약 데이터에 없는 이름은 공공 API에서 찾아 넣은 뒤 다시 견준다.
///
/// 원본 사진과 읽은 글자는 저장하지 않고, 찾은 약 이름만 기록한다.
/// `progress`가 있으면 단계를 알린다: "prepare" 사진 준비 → "read" 글자 읽기 →
/// "lines" 읽은 줄 수 → "match" 약 데이터 찾기 → ("reread" 못 찾은 약이 있으면 크게 다시 읽기) → "finish" 정리.
/// 읽은 글자 내용은 알리지 않는다.
#[allow(clippy::too_many_arguments)]
/// 지금 찾는 약 이름들과 읽은 약의 수를 알린다 (스트림 `search` 줄).
/// `reread` 단계에서는 크게 다시 읽는 약이다.
pub fn analyze_envelope<L: Lookup + ?Sized>(
    ocr: &dyn OcrSource,
    jobs: &dyn OcrJobsRepository,
    catalog: &dyn Catalog,
    image: &[u8],
    mut lookup: Option<&mut L>,
    progress: Option<OcrProgress<'_>>,
    other_names: OtherNames<'_>,
    on_search: OnSearch<'_>,
) -> Result<OcrEnvelopeResponse, AppError> {
    // 사진 크기 맞추기는 `read`·`read_larger` 안쪽에서 한다 (Python과 같음). 여기는 원본을 넘긴다.
    if let Some(notify) = progress {
        notify("prepare", None);
    }
    let reading = ocr.read(image, progress)?;
    if let Some(notify) = progress {
        notify("match", None);
    }
    let extracted = extract_any(&reading.lines, other_names);
    let mut drugs = check_names(extracted.iter().map(|(d, _)| d.clone()).collect(), catalog);
    // 지금 식약처에서 찾거나 크게 다시 읽는 약을 알린다 (찾는 약 이름을 보여 줌).
    let total = {
        let mut seen = std::collections::HashSet::new();
        for d in drugs.iter().filter_map(|d| d.name.as_deref()) {
            seen.insert(searching_name(&reading, d));
        }
        seen.len()
    };
    let tell = |targets: &[EnvelopeDrug]| {
        let Some(notify) = on_search else {
            return;
        };
        let mut shown = Vec::new();
        for d in targets.iter().filter_map(|d| d.name.as_deref()) {
            let name = searching_name(&reading, d);
            if !shown.contains(&name) {
                shown.push(name);
            }
        }
        if !shown.is_empty() {
            notify(&shown, total);
        }
    };
    // 약 순서대로 묻기 위해 `BTreeMap`을 쓴다 (Python 딕셔너리도 넣은 순서대로 돈다).
    let mut terms: BTreeMap<usize, String> = BTreeMap::new();
    if let Some(lookup) = lookup.as_mut() {
        let missing: Vec<usize> = drugs
            .iter()
            .enumerate()
            .filter(|(_, d)| d.name.is_some() && (!d.verified || d.truncated))
            .map(|(i, _)| i)
            .collect();
        for &i in &missing {
            if let Some(name) = drugs[i].name.as_deref()
                && let Some(term) = search_term(&reading, name)
            {
                terms.insert(i, term);
            }
        }
        if !terms.is_empty() {
            tell(&terms.keys().map(|&i| drugs[i].clone()).collect::<Vec<_>>());
            let mut asked = Vec::new();
            for term in terms.values() {
                for t in search_terms(term) {
                    if !asked.contains(&t) {
                        asked.push(t);
                    }
                }
            }
            // 앞의 또렷한 글자로도 찾는다. 흔한 말이라 많이 나오므로 읽은 이름과 닮은 약만 저장하게 한다.
            let mut near: HashMap<String, NearQuery> = HashMap::new();
            for &i in &missing {
                if let Some(name) = drugs[i].name.as_deref()
                    && let Some(front) = front_part(&reading, name)
                    && !asked.contains(&front)
                {
                    match near.get_mut(&front) {
                        Some(NearQuery::Names(names)) => {
                            if !names.contains(&name.to_string()) {
                                names.push(name.to_string());
                            }
                        }
                        _ => {
                            near.insert(front, NearQuery::Names(vec![name.to_string()]));
                        }
                    }
                }
            }
            if near.is_empty() {
                lookup.lookup(asked, None);
            } else {
                let mut with_keys = asked;
                for key in near.keys() {
                    if !with_keys.contains(key) {
                        with_keys.push(key.clone());
                    }
                }
                lookup.lookup(with_keys, Some(near));
            }
            let order: Vec<usize> = terms.keys().copied().collect();
            let rechecked = check_names(
                order
                    .iter()
                    .map(|&i| {
                        let mut d = drugs[i].clone();
                        d.suggestions = Vec::new();
                        d
                    })
                    .collect(),
                catalog,
            );
            for (&i, d) in order.iter().zip(rechecked) {
                drugs[i] = d;
            }
        }
    }
    // 허가가 끝난 약으로 확인된 약은 여기서 끝 — 비슷한 이름도, 크게 다시 읽기도 필요 없다.
    let report = lookup.as_deref().and_then(|l| l.report().cloned());
    let mut drugs = mark_cancelled(drugs, report.as_ref());
    {
        let rest: Vec<usize> = drugs
            .iter()
            .enumerate()
            .filter(|(_, d)| d.cancelled.is_none())
            .map(|(i, _)| i)
            .collect();
        let suggested = suggest(
            rest.iter().map(|&i| drugs[i].clone()).collect(),
            ocr,
            image,
            &reading,
            catalog,
            lookup.as_deref_mut(),
            progress,
            other_names,
            Some(&tell as &dyn Fn(&[EnvelopeDrug])),
        );
        for (&i, d) in rest.iter().zip(suggested) {
            drugs[i] = d;
        }
    }
    let report = lookup.as_deref().and_then(|l| l.report().cloned());
    let drugs = mark_not_found(hide_unclear_names(
        mark_cancelled(drugs, report.as_ref()),
        &reading,
    ));
    let aligned: Vec<Option<String>> = (0..drugs.len()).map(|i| terms.get(&i).cloned()).collect();
    let drugs = mark_lookup_failed(drugs, &aligned, report.as_ref());
    let per_line = all_line_scores(&reading);
    let sources: Vec<HashMap<String, Span>> = extracted.iter().map(|(_, s)| s.clone()).collect();
    let originals: Vec<Option<String>> = extracted.iter().map(|(d, _)| d.name.clone()).collect();
    let drugs = settle_units(drugs, &originals, &sources, &per_line);
    let drugs = add_suggestion_units(hide_unclear_dosage(drugs, &sources, &per_line));
    if let Some(notify) = progress {
        notify("finish", None);
    }
    // 약 데이터에서 확인된 이름만 찾은 약으로 기록한다.
    let names: Vec<String> = drugs
        .iter()
        .filter_map(|d| {
            if d.name.is_some() && (d.verified || d.cancelled.is_some()) {
                d.name.clone()
            } else {
                None
            }
        })
        .collect();
    // 약 이름을 하나도 못 읽었어도 사진 전체를 오류로 내지 않고, 약마다 '읽을 수 없어요'로 보여 준다.
    let job_id = uuid::Uuid::new_v4().simple().to_string();
    jobs.save(OcrJobRecord {
        job_id: job_id.clone(),
        status: "done".to_string(),
        extracted_names: names.clone(),
        error: None,
    });
    let shown = public_line_numbers(&reading.lines);
    Ok(OcrEnvelopeResponse {
        disclaimer: default_disclaimer(),
        job_id,
        status: "done".to_string(),
        extracted_names: names,
        drugs,
        lines: shown.iter().map(|&i| reading.lines[i].clone()).collect(),
        line_marks: unclear_marks(&reading, &shown, Some(&per_line)),
        dispense_date: find_dispense_date(&reading),
    })
}

/// NDJSON 진행 스트림의 한 줄을 만든다: 단계 바뀜.
pub fn step_event(step: &str) -> OcrEnvelopeEvent {
    OcrEnvelopeEvent {
        event_type: "step".to_string(),
        step: Some(step.to_string()),
        count: None,
        names: None,
        result: None,
        error: None,
    }
}

/// NDJSON 진행 스트림의 한 줄을 만든다: 지금까지 읽은 줄 수 (글자 내용은 보내지 않는다).
pub fn lines_event(count: usize) -> OcrEnvelopeEvent {
    OcrEnvelopeEvent {
        event_type: "lines".to_string(),
        step: None,
        count: Some(count as i64),
        names: None,
        result: None,
        error: None,
    }
}

/// NDJSON 진행 스트림의 한 줄을 만든다: 지금 찾는 약 이름들 + 읽은 약의 수.
pub fn search_event(names: Vec<String>, total: usize) -> OcrEnvelopeEvent {
    OcrEnvelopeEvent {
        event_type: "search".to_string(),
        step: None,
        count: Some(total as i64),
        names: Some(names),
        result: None,
        error: None,
    }
}

/// NDJSON 진행 스트림의 마지막 줄을 만든다: 결과.
pub fn done_event(result: OcrEnvelopeResponse) -> OcrEnvelopeEvent {
    OcrEnvelopeEvent {
        event_type: "done".to_string(),
        step: None,
        count: None,
        names: None,
        result: Some(result),
        error: None,
    }
}

/// NDJSON 진행 스트림의 마지막 줄을 만든다: 오류.
pub fn error_event(err: &AppError, request_id: &str) -> OcrEnvelopeEvent {
    OcrEnvelopeEvent {
        event_type: "error".to_string(),
        step: None,
        count: None,
        names: None,
        result: None,
        error: Some(crate::schemas::common::ErrorResponse {
            code: err.code.to_string(),
            message: err.message.clone(),
            status: err.status as i64,
            request_id: request_id.to_string(),
            details: err.details.clone(),
        }),
    }
}

/// 사진 → NDJSON 진행 상황 줄. `analyze_envelope`을 돌리며 단계를 순서대로 내보낸다.
///
/// "prepare" 사진 준비 → "read" 글자 읽기 → "lines" 읽은 줄 수 → "match" 약 데이터 찾기 →
/// ("reread" 못 찾은 약이 있으면 크게 다시 읽기) → "finish" 정리 → "done" 결과.
/// 읽은 글자 내용은 중간 줄에 넣지 않는다 (개인정보).
/// 라우터 배선은 통합 담당이 하니 `router()`는 두지 않는다.
#[allow(clippy::too_many_arguments)]
pub fn analyze_envelope_stream<L: Lookup + ?Sized>(
    ocr: &dyn OcrSource,
    jobs: &dyn OcrJobsRepository,
    catalog: &dyn Catalog,
    image: &[u8],
    lookup: Option<&mut L>,
    other_names: OtherNames<'_>,
    emit: &mut dyn FnMut(OcrEnvelopeEvent),
) -> Result<OcrEnvelopeResponse, AppError> {
    // 진행 알림은 빌려 쓰는 목록에 모아 둔다 (`Fn`으로 넘겨야 해서 안쪽에서 바꿀 수 있게).
    let events = std::cell::RefCell::new(Vec::new());
    let progress = |kind: &str, count: Option<usize>| {
        if kind == "lines" {
            events.borrow_mut().push(lines_event(count.unwrap_or(0)));
        } else {
            events.borrow_mut().push(step_event(kind));
        }
    };
    let on_search = |names: &[String], total: usize| {
        events
            .borrow_mut()
            .push(search_event(names.to_vec(), total));
    };
    let result = analyze_envelope(
        ocr,
        jobs,
        catalog,
        image,
        lookup,
        Some(&progress),
        other_names,
        Some(&on_search),
    );
    for event in events.into_inner() {
        emit(event);
    }
    match result {
        Ok(done) => {
            emit(done_event(done.clone()));
            Ok(done)
        }
        Err(err) => {
            // `request_id`는 라우터가 채운다 (여기서는 빈 값).
            emit(error_event(&err, ""));
            Err(err)
        }
    }
}

/// 읽은 이름(괄호·함량·틀린 제형 뺌)이 제안에 그대로 들어 있는지.
fn stem_in(drug: &EnvelopeDrug) -> bool {
    let Some(name) = drug.name.as_deref() else {
        return false;
    };
    let term: String = base_name(name).split_whitespace().collect();
    search_terms(&term).iter().any(|t| {
        drug.suggestions
            .iter()
            .any(|n| match_key(n).contains(&match_key(t)))
    })
}

/// 1회 양은 있는데 단위를 모르는 약에, 제안 이름마다 제형으로 정한 단위를 붙인다.
pub fn add_suggestion_units(drugs: Vec<EnvelopeDrug>) -> Vec<EnvelopeDrug> {
    drugs
        .into_iter()
        .map(|d| {
            if d.amount.is_some() && d.unit.is_none() && !d.suggestions.is_empty() {
                let mut units = HashMap::new();
                for name in &d.suggestions {
                    if let Some(u) = unit_for(Some(name), "") {
                        units.insert(name.clone(), u);
                    }
                }
                if !units.is_empty() {
                    return EnvelopeDrug {
                        suggestion_units: units,
                        ..d
                    };
                }
            }
            d
        })
        .collect()
}

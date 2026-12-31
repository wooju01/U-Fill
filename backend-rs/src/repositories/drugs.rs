//! 약 정보 저장소 (`drugs` · `drug_sections` · `drug_chunks`).
//! Python `repositories/drugs.py`의 Rust 대응이다.
//!
//! pg_trgm(`similarity`, `word_similarity`)과 자음·모음 비교(`closest_by_letters`)는
//! 원본 SQL·원본 로직을 그대로 옮겼다. 적재 입력(`FetchedDrug`·`ChunkVector`)은
//! providers가 아직 포팅 전이라 여기서 정의한다.
//!
//! `DrugsRepository`(Python Protocol 그대로) + `InMemoryDrugsRepository` +
//! `SqlDrugsRepository`를 둔다. Sql은 async라 트레이트 대신 같은 이름의
//! 고유 메서드를 두며, 못 찾음은 `Ok(None)`으로 돌린다.
//! 오류 변환은 `crate::db::RepoError: From<sqlx::Error>`를 가정한다.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use chrono::{DateTime, NaiveDate, Utc};
use regex::Regex;

use crate::db::RepoError;
use crate::rules::pill_match;
use crate::schemas::drugs::{ComboTaboo, DrugDetail, DrugSection, DrugSummary, SECTION_TYPES};
use crate::schemas::foods::FoodCaution;

/// 목록 조회 최대 건수 (검색어 없이 전체를 부를 때 너무 많지 않게).
pub const LIST_LIMIT: i64 = 300;
/// 병용금기 다시 조회 주기 (일). 식약처 자료가 바뀔 수 있어서.
pub const COMBO_TABOO_REFRESH_DAYS: i64 = 30;
/// 비슷한 이름 기준 (pg_trgm, 0~1).
pub const NAME_SIMILARITY: f64 = 0.3;
/// 앞부분 일치 기준 (pg_trgm, 0~1).
pub const NAME_WORD_SIMILARITY: f64 = 0.6;
/// 자음·모음으로 쪼개 견줄 때 닮은 이름 기준.
pub const LETTER_SIMILARITY: f64 = 0.7;
/// 기본 출처 (e약은요). 이름·업체·수정일은 새 약이거나 이 출처일 때만 덮어쓴다.
pub const PRIMARY_SOURCE: &str = "식약처 e약은요";
/// 보조 출처 (DUR). 기본 정보가 있는 약에는 '주의사항'만 보탠다.
pub const DUR_SOURCE: &str = "식약처 DUR";
/// 허가정보 출처 (채팅이 식약처에서 찾은 설명서).
pub const PERMIT_SOURCE: &str = "식약처 의약품 제품 허가정보";

// 같은 말인데 다르게 적히는 글자 (약 봉투 이름 비교용).
static CAPSULE_SPELLING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"캡\s*[술슬셀]|캅\s*셀").expect("정규식 오류"));
static GRAM_SPELLING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([0-9][가-힣\s]{0,5})그람").expect("정규식 오류"));
static MG_SPELLING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([0-9])\s*(?:㎎|[mM][gG]|밀리그램)").expect("정규식 오류"));
static PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^)]*\)").expect("정규식 오류"));
static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("정규식 오류"));
static FORM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(정|캡슐|시럽|과립|세립|산|액|크림|겔|연고|패치)$").expect("정규식 오류")
});
static FIRST_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d+(?:\.\d+)?").expect("정규식 오류"));
// '칼셀·갑낼·랩슐·캠솔·캠슐'은 OCR이 '캡슐'을 틀리게 읽은 것.
static CAPSULE_MISREAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"칼셀|갑낼|랩슐|캠솔|캠슐").expect("정규식 오류"));

/// 이름 비교용: 괄호 속 글자와 띄어쓰기를 뺀다.
pub fn compact_name(name: &str) -> String {
    SPACE
        .replace_all(&PAREN.replace_all(name, ""), "")
        .to_string()
}

/// Python `unicodedata.normalize("NFKC", ...)`의 약 이름 범위 대응.
/// 전각 ASCII·U+3000에 더해 동그라미 숫자·괄호 문자·합자·로마 숫자·
/// 분수·사각 단위·호환 자모를 푼다. 반각 가타카나·그 밖은 그대로 둔다.
/// 매핑 2447개는 venv Python NFKC 출력으로 뽑아 고정했다.
/// 글자마다 푼 뒤 마지막에 NFC로 합친다 (Python NFKC가 호환 분해 뒤
/// 정준 합성을 하므로: 'ﾷㅝ' → 'ᄋ'+'ᅯ' → '워').
/// 합성은 `unicode-normalization` 크레이트에 맡긴다.
pub fn nfkc_fold(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '　' => out.push(' '),
            '！'..='～' => out.push(char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch)),
'\u{A0}' => out.push(' '),
'\u{AA}' => out.push('a'),
'\u{B2}' => out.push('2'),
'\u{B3}' => out.push('3'),
'\u{B5}' => out.push('\u{3BC}'),
'\u{B9}' => out.push('1'),
'\u{BA}' => out.push('o'),
'\u{2000}' => out.push(' '),
'\u{2001}' => out.push(' '),
'\u{2002}' => out.push(' '),
'\u{2003}' => out.push(' '),
'\u{2004}' => out.push(' '),
'\u{2005}' => out.push(' '),
'\u{2006}' => out.push(' '),
'\u{2007}' => out.push(' '),
'\u{2008}' => out.push(' '),
'\u{2009}' => out.push(' '),
'\u{200A}' => out.push(' '),
'\u{2011}' => out.push('\u{2010}'),
'\u{2024}' => out.push('.'),
'\u{202F}' => out.push(' '),
'\u{205F}' => out.push(' '),
'\u{2070}' => out.push('0'),
'\u{2071}' => out.push('i'),
'\u{2074}' => out.push('4'),
'\u{2075}' => out.push('5'),
'\u{2076}' => out.push('6'),
'\u{2077}' => out.push('7'),
'\u{2078}' => out.push('8'),
'\u{2079}' => out.push('9'),
'\u{207A}' => out.push('+'),
'\u{207B}' => out.push('\u{2212}'),
'\u{207C}' => out.push('='),
'\u{207D}' => out.push('('),
'\u{207E}' => out.push(')'),
'\u{207F}' => out.push('n'),
'\u{2080}' => out.push('0'),
'\u{2081}' => out.push('1'),
'\u{2082}' => out.push('2'),
'\u{2083}' => out.push('3'),
'\u{2084}' => out.push('4'),
'\u{2085}' => out.push('5'),
'\u{2086}' => out.push('6'),
'\u{2087}' => out.push('7'),
'\u{2088}' => out.push('8'),
'\u{2089}' => out.push('9'),
'\u{208A}' => out.push('+'),
'\u{208B}' => out.push('\u{2212}'),
'\u{208C}' => out.push('='),
'\u{208D}' => out.push('('),
'\u{208E}' => out.push(')'),
'\u{2090}' => out.push('a'),
'\u{2091}' => out.push('e'),
'\u{2092}' => out.push('o'),
'\u{2093}' => out.push('x'),
'\u{2094}' => out.push('\u{259}'),
'\u{2095}' => out.push('h'),
'\u{2096}' => out.push('k'),
'\u{2097}' => out.push('l'),
'\u{2098}' => out.push('m'),
'\u{2099}' => out.push('n'),
'\u{209A}' => out.push('p'),
'\u{209B}' => out.push('s'),
'\u{209C}' => out.push('t'),
'\u{2102}' => out.push('C'),
'\u{2107}' => out.push('\u{190}'),
'\u{210A}' => out.push('g'),
'\u{210B}' => out.push('H'),
'\u{210C}' => out.push('H'),
'\u{210D}' => out.push('H'),
'\u{210E}' => out.push('h'),
'\u{210F}' => out.push('\u{127}'),
'\u{2110}' => out.push('I'),
'\u{2111}' => out.push('I'),
'\u{2112}' => out.push('L'),
'\u{2113}' => out.push('l'),
'\u{2115}' => out.push('N'),
'\u{2119}' => out.push('P'),
'\u{211A}' => out.push('Q'),
'\u{211B}' => out.push('R'),
'\u{211C}' => out.push('R'),
'\u{211D}' => out.push('R'),
'\u{2124}' => out.push('Z'),
'\u{2126}' => out.push('\u{3A9}'),
'\u{2128}' => out.push('Z'),
'\u{212A}' => out.push('K'),
'\u{212B}' => out.push('\u{C5}'),
'\u{212C}' => out.push('B'),
'\u{212D}' => out.push('C'),
'\u{212F}' => out.push('e'),
'\u{2130}' => out.push('E'),
'\u{2131}' => out.push('F'),
'\u{2133}' => out.push('M'),
'\u{2134}' => out.push('o'),
'\u{2135}' => out.push('\u{5D0}'),
'\u{2136}' => out.push('\u{5D1}'),
'\u{2137}' => out.push('\u{5D2}'),
'\u{2138}' => out.push('\u{5D3}'),
'\u{2139}' => out.push('i'),
'\u{213C}' => out.push('\u{3C0}'),
'\u{213D}' => out.push('\u{3B3}'),
'\u{213E}' => out.push('\u{393}'),
'\u{213F}' => out.push('\u{3A0}'),
'\u{2140}' => out.push('\u{2211}'),
'\u{2145}' => out.push('D'),
'\u{2146}' => out.push('d'),
'\u{2147}' => out.push('e'),
'\u{2148}' => out.push('i'),
'\u{2149}' => out.push('j'),
'\u{2160}' => out.push('I'),
'\u{2164}' => out.push('V'),
'\u{2169}' => out.push('X'),
'\u{216C}' => out.push('L'),
'\u{216D}' => out.push('C'),
'\u{216E}' => out.push('D'),
'\u{216F}' => out.push('M'),
'\u{2170}' => out.push('i'),
'\u{2174}' => out.push('v'),
'\u{2179}' => out.push('x'),
'\u{217C}' => out.push('l'),
'\u{217D}' => out.push('c'),
'\u{217E}' => out.push('d'),
'\u{217F}' => out.push('m'),
'\u{2329}' => out.push('\u{3008}'),
'\u{232A}' => out.push('\u{3009}'),
'\u{2460}' => out.push('1'),
'\u{2461}' => out.push('2'),
'\u{2462}' => out.push('3'),
'\u{2463}' => out.push('4'),
'\u{2464}' => out.push('5'),
'\u{2465}' => out.push('6'),
'\u{2466}' => out.push('7'),
'\u{2467}' => out.push('8'),
'\u{2468}' => out.push('9'),
'\u{24B6}' => out.push('A'),
'\u{24B7}' => out.push('B'),
'\u{24B8}' => out.push('C'),
'\u{24B9}' => out.push('D'),
'\u{24BA}' => out.push('E'),
'\u{24BB}' => out.push('F'),
'\u{24BC}' => out.push('G'),
'\u{24BD}' => out.push('H'),
'\u{24BE}' => out.push('I'),
'\u{24BF}' => out.push('J'),
'\u{24C0}' => out.push('K'),
'\u{24C1}' => out.push('L'),
'\u{24C2}' => out.push('M'),
'\u{24C3}' => out.push('N'),
'\u{24C4}' => out.push('O'),
'\u{24C5}' => out.push('P'),
'\u{24C6}' => out.push('Q'),
'\u{24C7}' => out.push('R'),
'\u{24C8}' => out.push('S'),
'\u{24C9}' => out.push('T'),
'\u{24CA}' => out.push('U'),
'\u{24CB}' => out.push('V'),
'\u{24CC}' => out.push('W'),
'\u{24CD}' => out.push('X'),
'\u{24CE}' => out.push('Y'),
'\u{24CF}' => out.push('Z'),
'\u{24D0}' => out.push('a'),
'\u{24D1}' => out.push('b'),
'\u{24D2}' => out.push('c'),
'\u{24D3}' => out.push('d'),
'\u{24D4}' => out.push('e'),
'\u{24D5}' => out.push('f'),
'\u{24D6}' => out.push('g'),
'\u{24D7}' => out.push('h'),
'\u{24D8}' => out.push('i'),
'\u{24D9}' => out.push('j'),
'\u{24DA}' => out.push('k'),
'\u{24DB}' => out.push('l'),
'\u{24DC}' => out.push('m'),
'\u{24DD}' => out.push('n'),
'\u{24DE}' => out.push('o'),
'\u{24DF}' => out.push('p'),
'\u{24E0}' => out.push('q'),
'\u{24E1}' => out.push('r'),
'\u{24E2}' => out.push('s'),
'\u{24E3}' => out.push('t'),
'\u{24E4}' => out.push('u'),
'\u{24E5}' => out.push('v'),
'\u{24E6}' => out.push('w'),
'\u{24E7}' => out.push('x'),
'\u{24E8}' => out.push('y'),
'\u{24E9}' => out.push('z'),
'\u{24EA}' => out.push('0'),
'\u{2C7C}' => out.push('j'),
'\u{2C7D}' => out.push('V'),
'\u{2D6F}' => out.push('\u{2D61}'),
'\u{2E9F}' => out.push('\u{6BCD}'),
'\u{2EF3}' => out.push('\u{9F9F}'),
'\u{2F00}' => out.push('\u{4E00}'),
'\u{2F01}' => out.push('\u{4E28}'),
'\u{2F02}' => out.push('\u{4E36}'),
'\u{2F03}' => out.push('\u{4E3F}'),
'\u{2F04}' => out.push('\u{4E59}'),
'\u{2F05}' => out.push('\u{4E85}'),
'\u{2F06}' => out.push('\u{4E8C}'),
'\u{2F07}' => out.push('\u{4EA0}'),
'\u{2F08}' => out.push('\u{4EBA}'),
'\u{2F09}' => out.push('\u{513F}'),
'\u{2F0A}' => out.push('\u{5165}'),
'\u{2F0B}' => out.push('\u{516B}'),
'\u{2F0C}' => out.push('\u{5182}'),
'\u{2F0D}' => out.push('\u{5196}'),
'\u{2F0E}' => out.push('\u{51AB}'),
'\u{2F0F}' => out.push('\u{51E0}'),
'\u{2F10}' => out.push('\u{51F5}'),
'\u{2F11}' => out.push('\u{5200}'),
'\u{2F12}' => out.push('\u{529B}'),
'\u{2F13}' => out.push('\u{52F9}'),
'\u{2F14}' => out.push('\u{5315}'),
'\u{2F15}' => out.push('\u{531A}'),
'\u{2F16}' => out.push('\u{5338}'),
'\u{2F17}' => out.push('\u{5341}'),
'\u{2F18}' => out.push('\u{535C}'),
'\u{2F19}' => out.push('\u{5369}'),
'\u{2F1A}' => out.push('\u{5382}'),
'\u{2F1B}' => out.push('\u{53B6}'),
'\u{2F1C}' => out.push('\u{53C8}'),
'\u{2F1D}' => out.push('\u{53E3}'),
'\u{2F1E}' => out.push('\u{56D7}'),
'\u{2F1F}' => out.push('\u{571F}'),
'\u{2F20}' => out.push('\u{58EB}'),
'\u{2F21}' => out.push('\u{5902}'),
'\u{2F22}' => out.push('\u{590A}'),
'\u{2F23}' => out.push('\u{5915}'),
'\u{2F24}' => out.push('\u{5927}'),
'\u{2F25}' => out.push('\u{5973}'),
'\u{2F26}' => out.push('\u{5B50}'),
'\u{2F27}' => out.push('\u{5B80}'),
'\u{2F28}' => out.push('\u{5BF8}'),
'\u{2F29}' => out.push('\u{5C0F}'),
'\u{2F2A}' => out.push('\u{5C22}'),
'\u{2F2B}' => out.push('\u{5C38}'),
'\u{2F2C}' => out.push('\u{5C6E}'),
'\u{2F2D}' => out.push('\u{5C71}'),
'\u{2F2E}' => out.push('\u{5DDB}'),
'\u{2F2F}' => out.push('\u{5DE5}'),
'\u{2F30}' => out.push('\u{5DF1}'),
'\u{2F31}' => out.push('\u{5DFE}'),
'\u{2F32}' => out.push('\u{5E72}'),
'\u{2F33}' => out.push('\u{5E7A}'),
'\u{2F34}' => out.push('\u{5E7F}'),
'\u{2F35}' => out.push('\u{5EF4}'),
'\u{2F36}' => out.push('\u{5EFE}'),
'\u{2F37}' => out.push('\u{5F0B}'),
'\u{2F38}' => out.push('\u{5F13}'),
'\u{2F39}' => out.push('\u{5F50}'),
'\u{2F3A}' => out.push('\u{5F61}'),
'\u{2F3B}' => out.push('\u{5F73}'),
'\u{2F3C}' => out.push('\u{5FC3}'),
'\u{2F3D}' => out.push('\u{6208}'),
'\u{2F3E}' => out.push('\u{6236}'),
'\u{2F3F}' => out.push('\u{624B}'),
'\u{2F40}' => out.push('\u{652F}'),
'\u{2F41}' => out.push('\u{6534}'),
'\u{2F42}' => out.push('\u{6587}'),
'\u{2F43}' => out.push('\u{6597}'),
'\u{2F44}' => out.push('\u{65A4}'),
'\u{2F45}' => out.push('\u{65B9}'),
'\u{2F46}' => out.push('\u{65E0}'),
'\u{2F47}' => out.push('\u{65E5}'),
'\u{2F48}' => out.push('\u{66F0}'),
'\u{2F49}' => out.push('\u{6708}'),
'\u{2F4A}' => out.push('\u{6728}'),
'\u{2F4B}' => out.push('\u{6B20}'),
'\u{2F4C}' => out.push('\u{6B62}'),
'\u{2F4D}' => out.push('\u{6B79}'),
'\u{2F4E}' => out.push('\u{6BB3}'),
'\u{2F4F}' => out.push('\u{6BCB}'),
'\u{2F50}' => out.push('\u{6BD4}'),
'\u{2F51}' => out.push('\u{6BDB}'),
'\u{2F52}' => out.push('\u{6C0F}'),
'\u{2F53}' => out.push('\u{6C14}'),
'\u{2F54}' => out.push('\u{6C34}'),
'\u{2F55}' => out.push('\u{706B}'),
'\u{2F56}' => out.push('\u{722A}'),
'\u{2F57}' => out.push('\u{7236}'),
'\u{2F58}' => out.push('\u{723B}'),
'\u{2F59}' => out.push('\u{723F}'),
'\u{2F5A}' => out.push('\u{7247}'),
'\u{2F5B}' => out.push('\u{7259}'),
'\u{2F5C}' => out.push('\u{725B}'),
'\u{2F5D}' => out.push('\u{72AC}'),
'\u{2F5E}' => out.push('\u{7384}'),
'\u{2F5F}' => out.push('\u{7389}'),
'\u{2F60}' => out.push('\u{74DC}'),
'\u{2F61}' => out.push('\u{74E6}'),
'\u{2F62}' => out.push('\u{7518}'),
'\u{2F63}' => out.push('\u{751F}'),
'\u{2F64}' => out.push('\u{7528}'),
'\u{2F65}' => out.push('\u{7530}'),
'\u{2F66}' => out.push('\u{758B}'),
'\u{2F67}' => out.push('\u{7592}'),
'\u{2F68}' => out.push('\u{7676}'),
'\u{2F69}' => out.push('\u{767D}'),
'\u{2F6A}' => out.push('\u{76AE}'),
'\u{2F6B}' => out.push('\u{76BF}'),
'\u{2F6C}' => out.push('\u{76EE}'),
'\u{2F6D}' => out.push('\u{77DB}'),
'\u{2F6E}' => out.push('\u{77E2}'),
'\u{2F6F}' => out.push('\u{77F3}'),
'\u{2F70}' => out.push('\u{793A}'),
'\u{2F71}' => out.push('\u{79B8}'),
'\u{2F72}' => out.push('\u{79BE}'),
'\u{2F73}' => out.push('\u{7A74}'),
'\u{2F74}' => out.push('\u{7ACB}'),
'\u{2F75}' => out.push('\u{7AF9}'),
'\u{2F76}' => out.push('\u{7C73}'),
'\u{2F77}' => out.push('\u{7CF8}'),
'\u{2F78}' => out.push('\u{7F36}'),
'\u{2F79}' => out.push('\u{7F51}'),
'\u{2F7A}' => out.push('\u{7F8A}'),
'\u{2F7B}' => out.push('\u{7FBD}'),
'\u{2F7C}' => out.push('\u{8001}'),
'\u{2F7D}' => out.push('\u{800C}'),
'\u{2F7E}' => out.push('\u{8012}'),
'\u{2F7F}' => out.push('\u{8033}'),
'\u{2F80}' => out.push('\u{807F}'),
'\u{2F81}' => out.push('\u{8089}'),
'\u{2F82}' => out.push('\u{81E3}'),
'\u{2F83}' => out.push('\u{81EA}'),
'\u{2F84}' => out.push('\u{81F3}'),
'\u{2F85}' => out.push('\u{81FC}'),
'\u{2F86}' => out.push('\u{820C}'),
'\u{2F87}' => out.push('\u{821B}'),
'\u{2F88}' => out.push('\u{821F}'),
'\u{2F89}' => out.push('\u{826E}'),
'\u{2F8A}' => out.push('\u{8272}'),
'\u{2F8B}' => out.push('\u{8278}'),
'\u{2F8C}' => out.push('\u{864D}'),
'\u{2F8D}' => out.push('\u{866B}'),
'\u{2F8E}' => out.push('\u{8840}'),
'\u{2F8F}' => out.push('\u{884C}'),
'\u{2F90}' => out.push('\u{8863}'),
'\u{2F91}' => out.push('\u{897E}'),
'\u{2F92}' => out.push('\u{898B}'),
'\u{2F93}' => out.push('\u{89D2}'),
'\u{2F94}' => out.push('\u{8A00}'),
'\u{2F95}' => out.push('\u{8C37}'),
'\u{2F96}' => out.push('\u{8C46}'),
'\u{2F97}' => out.push('\u{8C55}'),
'\u{2F98}' => out.push('\u{8C78}'),
'\u{2F99}' => out.push('\u{8C9D}'),
'\u{2F9A}' => out.push('\u{8D64}'),
'\u{2F9B}' => out.push('\u{8D70}'),
'\u{2F9C}' => out.push('\u{8DB3}'),
'\u{2F9D}' => out.push('\u{8EAB}'),
'\u{2F9E}' => out.push('\u{8ECA}'),
'\u{2F9F}' => out.push('\u{8F9B}'),
'\u{2FA0}' => out.push('\u{8FB0}'),
'\u{2FA1}' => out.push('\u{8FB5}'),
'\u{2FA2}' => out.push('\u{9091}'),
'\u{2FA3}' => out.push('\u{9149}'),
'\u{2FA4}' => out.push('\u{91C6}'),
'\u{2FA5}' => out.push('\u{91CC}'),
'\u{2FA6}' => out.push('\u{91D1}'),
'\u{2FA7}' => out.push('\u{9577}'),
'\u{2FA8}' => out.push('\u{9580}'),
'\u{2FA9}' => out.push('\u{961C}'),
'\u{2FAA}' => out.push('\u{96B6}'),
'\u{2FAB}' => out.push('\u{96B9}'),
'\u{2FAC}' => out.push('\u{96E8}'),
'\u{2FAD}' => out.push('\u{9751}'),
'\u{2FAE}' => out.push('\u{975E}'),
'\u{2FAF}' => out.push('\u{9762}'),
'\u{2FB0}' => out.push('\u{9769}'),
'\u{2FB1}' => out.push('\u{97CB}'),
'\u{2FB2}' => out.push('\u{97ED}'),
'\u{2FB3}' => out.push('\u{97F3}'),
'\u{2FB4}' => out.push('\u{9801}'),
'\u{2FB5}' => out.push('\u{98A8}'),
'\u{2FB6}' => out.push('\u{98DB}'),
'\u{2FB7}' => out.push('\u{98DF}'),
'\u{2FB8}' => out.push('\u{9996}'),
'\u{2FB9}' => out.push('\u{9999}'),
'\u{2FBA}' => out.push('\u{99AC}'),
'\u{2FBB}' => out.push('\u{9AA8}'),
'\u{2FBC}' => out.push('\u{9AD8}'),
'\u{2FBD}' => out.push('\u{9ADF}'),
'\u{2FBE}' => out.push('\u{9B25}'),
'\u{2FBF}' => out.push('\u{9B2F}'),
'\u{2FC0}' => out.push('\u{9B32}'),
'\u{2FC1}' => out.push('\u{9B3C}'),
'\u{2FC2}' => out.push('\u{9B5A}'),
'\u{2FC3}' => out.push('\u{9CE5}'),
'\u{2FC4}' => out.push('\u{9E75}'),
'\u{2FC5}' => out.push('\u{9E7F}'),
'\u{2FC6}' => out.push('\u{9EA5}'),
'\u{2FC7}' => out.push('\u{9EBB}'),
'\u{2FC8}' => out.push('\u{9EC3}'),
'\u{2FC9}' => out.push('\u{9ECD}'),
'\u{2FCA}' => out.push('\u{9ED1}'),
'\u{2FCB}' => out.push('\u{9EF9}'),
'\u{2FCC}' => out.push('\u{9EFD}'),
'\u{2FCD}' => out.push('\u{9F0E}'),
'\u{2FCE}' => out.push('\u{9F13}'),
'\u{2FCF}' => out.push('\u{9F20}'),
'\u{2FD0}' => out.push('\u{9F3B}'),
'\u{2FD1}' => out.push('\u{9F4A}'),
'\u{2FD2}' => out.push('\u{9F52}'),
'\u{2FD3}' => out.push('\u{9F8D}'),
'\u{2FD4}' => out.push('\u{9F9C}'),
'\u{2FD5}' => out.push('\u{9FA0}'),
'\u{3036}' => out.push('\u{3012}'),
'\u{3038}' => out.push('\u{5341}'),
'\u{3039}' => out.push('\u{5344}'),
'\u{303A}' => out.push('\u{5345}'),
'\u{3131}' => out.push('\u{1100}'),
'\u{3132}' => out.push('\u{1101}'),
'\u{3133}' => out.push('\u{11AA}'),
'\u{3134}' => out.push('\u{1102}'),
'\u{3135}' => out.push('\u{11AC}'),
'\u{3136}' => out.push('\u{11AD}'),
'\u{3137}' => out.push('\u{1103}'),
'\u{3138}' => out.push('\u{1104}'),
'\u{3139}' => out.push('\u{1105}'),
'\u{313A}' => out.push('\u{11B0}'),
'\u{313B}' => out.push('\u{11B1}'),
'\u{313C}' => out.push('\u{11B2}'),
'\u{313D}' => out.push('\u{11B3}'),
'\u{313E}' => out.push('\u{11B4}'),
'\u{313F}' => out.push('\u{11B5}'),
'\u{3140}' => out.push('\u{111A}'),
'\u{3141}' => out.push('\u{1106}'),
'\u{3142}' => out.push('\u{1107}'),
'\u{3143}' => out.push('\u{1108}'),
'\u{3144}' => out.push('\u{1121}'),
'\u{3145}' => out.push('\u{1109}'),
'\u{3146}' => out.push('\u{110A}'),
'\u{3147}' => out.push('\u{110B}'),
'\u{3148}' => out.push('\u{110C}'),
'\u{3149}' => out.push('\u{110D}'),
'\u{314A}' => out.push('\u{110E}'),
'\u{314B}' => out.push('\u{110F}'),
'\u{314C}' => out.push('\u{1110}'),
'\u{314D}' => out.push('\u{1111}'),
'\u{314E}' => out.push('\u{1112}'),
'\u{314F}' => out.push('\u{1161}'),
'\u{3150}' => out.push('\u{1162}'),
'\u{3151}' => out.push('\u{1163}'),
'\u{3152}' => out.push('\u{1164}'),
'\u{3153}' => out.push('\u{1165}'),
'\u{3154}' => out.push('\u{1166}'),
'\u{3155}' => out.push('\u{1167}'),
'\u{3156}' => out.push('\u{1168}'),
'\u{3157}' => out.push('\u{1169}'),
'\u{3158}' => out.push('\u{116A}'),
'\u{3159}' => out.push('\u{116B}'),
'\u{315A}' => out.push('\u{116C}'),
'\u{315B}' => out.push('\u{116D}'),
'\u{315C}' => out.push('\u{116E}'),
'\u{315D}' => out.push('\u{116F}'),
'\u{315E}' => out.push('\u{1170}'),
'\u{315F}' => out.push('\u{1171}'),
'\u{3160}' => out.push('\u{1172}'),
'\u{3161}' => out.push('\u{1173}'),
'\u{3162}' => out.push('\u{1174}'),
'\u{3163}' => out.push('\u{1175}'),
'\u{3164}' => out.push('\u{1160}'),
'\u{3165}' => out.push('\u{1114}'),
'\u{3166}' => out.push('\u{1115}'),
'\u{3167}' => out.push('\u{11C7}'),
'\u{3168}' => out.push('\u{11C8}'),
'\u{3169}' => out.push('\u{11CC}'),
'\u{316A}' => out.push('\u{11CE}'),
'\u{316B}' => out.push('\u{11D3}'),
'\u{316C}' => out.push('\u{11D7}'),
'\u{316D}' => out.push('\u{11D9}'),
'\u{316E}' => out.push('\u{111C}'),
'\u{316F}' => out.push('\u{11DD}'),
'\u{3170}' => out.push('\u{11DF}'),
'\u{3171}' => out.push('\u{111D}'),
'\u{3172}' => out.push('\u{111E}'),
'\u{3173}' => out.push('\u{1120}'),
'\u{3174}' => out.push('\u{1122}'),
'\u{3175}' => out.push('\u{1123}'),
'\u{3176}' => out.push('\u{1127}'),
'\u{3177}' => out.push('\u{1129}'),
'\u{3178}' => out.push('\u{112B}'),
'\u{3179}' => out.push('\u{112C}'),
'\u{317A}' => out.push('\u{112D}'),
'\u{317B}' => out.push('\u{112E}'),
'\u{317C}' => out.push('\u{112F}'),
'\u{317D}' => out.push('\u{1132}'),
'\u{317E}' => out.push('\u{1136}'),
'\u{317F}' => out.push('\u{1140}'),
'\u{3180}' => out.push('\u{1147}'),
'\u{3181}' => out.push('\u{114C}'),
'\u{3182}' => out.push('\u{11F1}'),
'\u{3183}' => out.push('\u{11F2}'),
'\u{3184}' => out.push('\u{1157}'),
'\u{3185}' => out.push('\u{1158}'),
'\u{3186}' => out.push('\u{1159}'),
'\u{3187}' => out.push('\u{1184}'),
'\u{3188}' => out.push('\u{1185}'),
'\u{3189}' => out.push('\u{1188}'),
'\u{318A}' => out.push('\u{1191}'),
'\u{318B}' => out.push('\u{1192}'),
'\u{318C}' => out.push('\u{1194}'),
'\u{318D}' => out.push('\u{119E}'),
'\u{318E}' => out.push('\u{11A1}'),
'\u{3192}' => out.push('\u{4E00}'),
'\u{3193}' => out.push('\u{4E8C}'),
'\u{3194}' => out.push('\u{4E09}'),
'\u{3195}' => out.push('\u{56DB}'),
'\u{3196}' => out.push('\u{4E0A}'),
'\u{3197}' => out.push('\u{4E2D}'),
'\u{3198}' => out.push('\u{4E0B}'),
'\u{3199}' => out.push('\u{7532}'),
'\u{319A}' => out.push('\u{4E59}'),
'\u{319B}' => out.push('\u{4E19}'),
'\u{319C}' => out.push('\u{4E01}'),
'\u{319D}' => out.push('\u{5929}'),
'\u{319E}' => out.push('\u{5730}'),
'\u{319F}' => out.push('\u{4EBA}'),
'\u{3244}' => out.push('\u{554F}'),
'\u{3245}' => out.push('\u{5E7C}'),
'\u{3246}' => out.push('\u{6587}'),
'\u{3247}' => out.push('\u{7B8F}'),
'\u{3260}' => out.push('\u{1100}'),
'\u{3261}' => out.push('\u{1102}'),
'\u{3262}' => out.push('\u{1103}'),
'\u{3263}' => out.push('\u{1105}'),
'\u{3264}' => out.push('\u{1106}'),
'\u{3265}' => out.push('\u{1107}'),
'\u{3266}' => out.push('\u{1109}'),
'\u{3267}' => out.push('\u{110B}'),
'\u{3268}' => out.push('\u{110C}'),
'\u{3269}' => out.push('\u{110E}'),
'\u{326A}' => out.push('\u{110F}'),
'\u{326B}' => out.push('\u{1110}'),
'\u{326C}' => out.push('\u{1111}'),
'\u{326D}' => out.push('\u{1112}'),
'\u{326E}' => out.push('\u{AC00}'),
'\u{326F}' => out.push('\u{B098}'),
'\u{3270}' => out.push('\u{B2E4}'),
'\u{3271}' => out.push('\u{B77C}'),
'\u{3272}' => out.push('\u{B9C8}'),
'\u{3273}' => out.push('\u{BC14}'),
'\u{3274}' => out.push('\u{C0AC}'),
'\u{3275}' => out.push('\u{C544}'),
'\u{3276}' => out.push('\u{C790}'),
'\u{3277}' => out.push('\u{CC28}'),
'\u{3278}' => out.push('\u{CE74}'),
'\u{3279}' => out.push('\u{D0C0}'),
'\u{327A}' => out.push('\u{D30C}'),
'\u{327B}' => out.push('\u{D558}'),
'\u{327E}' => out.push('\u{C6B0}'),
'\u{3280}' => out.push('\u{4E00}'),
'\u{3281}' => out.push('\u{4E8C}'),
'\u{3282}' => out.push('\u{4E09}'),
'\u{3283}' => out.push('\u{56DB}'),
'\u{3284}' => out.push('\u{4E94}'),
'\u{3285}' => out.push('\u{516D}'),
'\u{3286}' => out.push('\u{4E03}'),
'\u{3287}' => out.push('\u{516B}'),
'\u{3288}' => out.push('\u{4E5D}'),
'\u{3289}' => out.push('\u{5341}'),
'\u{328A}' => out.push('\u{6708}'),
'\u{328B}' => out.push('\u{706B}'),
'\u{328C}' => out.push('\u{6C34}'),
'\u{328D}' => out.push('\u{6728}'),
'\u{328E}' => out.push('\u{91D1}'),
'\u{328F}' => out.push('\u{571F}'),
'\u{3290}' => out.push('\u{65E5}'),
'\u{3291}' => out.push('\u{682A}'),
'\u{3292}' => out.push('\u{6709}'),
'\u{3293}' => out.push('\u{793E}'),
'\u{3294}' => out.push('\u{540D}'),
'\u{3295}' => out.push('\u{7279}'),
'\u{3296}' => out.push('\u{8CA1}'),
'\u{3297}' => out.push('\u{795D}'),
'\u{3298}' => out.push('\u{52B4}'),
'\u{3299}' => out.push('\u{79D8}'),
'\u{329A}' => out.push('\u{7537}'),
'\u{329B}' => out.push('\u{5973}'),
'\u{329C}' => out.push('\u{9069}'),
'\u{329D}' => out.push('\u{512A}'),
'\u{329E}' => out.push('\u{5370}'),
'\u{329F}' => out.push('\u{6CE8}'),
'\u{32A0}' => out.push('\u{9805}'),
'\u{32A1}' => out.push('\u{4F11}'),
'\u{32A2}' => out.push('\u{5199}'),
'\u{32A3}' => out.push('\u{6B63}'),
'\u{32A4}' => out.push('\u{4E0A}'),
'\u{32A5}' => out.push('\u{4E2D}'),
'\u{32A6}' => out.push('\u{4E0B}'),
'\u{32A7}' => out.push('\u{5DE6}'),
'\u{32A8}' => out.push('\u{53F3}'),
'\u{32A9}' => out.push('\u{533B}'),
'\u{32AA}' => out.push('\u{5B97}'),
'\u{32AB}' => out.push('\u{5B66}'),
'\u{32AC}' => out.push('\u{76E3}'),
'\u{32AD}' => out.push('\u{4F01}'),
'\u{32AE}' => out.push('\u{8CC7}'),
'\u{32AF}' => out.push('\u{5354}'),
'\u{32B0}' => out.push('\u{591C}'),
'\u{32D0}' => out.push('\u{30A2}'),
'\u{32D1}' => out.push('\u{30A4}'),
'\u{32D2}' => out.push('\u{30A6}'),
'\u{32D3}' => out.push('\u{30A8}'),
'\u{32D4}' => out.push('\u{30AA}'),
'\u{32D5}' => out.push('\u{30AB}'),
'\u{32D6}' => out.push('\u{30AD}'),
'\u{32D7}' => out.push('\u{30AF}'),
'\u{32D8}' => out.push('\u{30B1}'),
'\u{32D9}' => out.push('\u{30B3}'),
'\u{32DA}' => out.push('\u{30B5}'),
'\u{32DB}' => out.push('\u{30B7}'),
'\u{32DC}' => out.push('\u{30B9}'),
'\u{32DD}' => out.push('\u{30BB}'),
'\u{32DE}' => out.push('\u{30BD}'),
'\u{32DF}' => out.push('\u{30BF}'),
'\u{32E0}' => out.push('\u{30C1}'),
'\u{32E1}' => out.push('\u{30C4}'),
'\u{32E2}' => out.push('\u{30C6}'),
'\u{32E3}' => out.push('\u{30C8}'),
'\u{32E4}' => out.push('\u{30CA}'),
'\u{32E5}' => out.push('\u{30CB}'),
'\u{32E6}' => out.push('\u{30CC}'),
'\u{32E7}' => out.push('\u{30CD}'),
'\u{32E8}' => out.push('\u{30CE}'),
'\u{32E9}' => out.push('\u{30CF}'),
'\u{32EA}' => out.push('\u{30D2}'),
'\u{32EB}' => out.push('\u{30D5}'),
'\u{32EC}' => out.push('\u{30D8}'),
'\u{32ED}' => out.push('\u{30DB}'),
'\u{32EE}' => out.push('\u{30DE}'),
'\u{32EF}' => out.push('\u{30DF}'),
'\u{32F0}' => out.push('\u{30E0}'),
'\u{32F1}' => out.push('\u{30E1}'),
'\u{32F2}' => out.push('\u{30E2}'),
'\u{32F3}' => out.push('\u{30E4}'),
'\u{32F4}' => out.push('\u{30E6}'),
'\u{32F5}' => out.push('\u{30E8}'),
'\u{32F6}' => out.push('\u{30E9}'),
'\u{32F7}' => out.push('\u{30EA}'),
'\u{32F8}' => out.push('\u{30EB}'),
'\u{32F9}' => out.push('\u{30EC}'),
'\u{32FA}' => out.push('\u{30ED}'),
'\u{32FB}' => out.push('\u{30EF}'),
'\u{32FC}' => out.push('\u{30F0}'),
'\u{32FD}' => out.push('\u{30F1}'),
'\u{32FE}' => out.push('\u{30F2}'),
'\u{F900}' => out.push('\u{8C48}'),
'\u{F901}' => out.push('\u{66F4}'),
'\u{F902}' => out.push('\u{8ECA}'),
'\u{F903}' => out.push('\u{8CC8}'),
'\u{F904}' => out.push('\u{6ED1}'),
'\u{F905}' => out.push('\u{4E32}'),
'\u{F906}' => out.push('\u{53E5}'),
'\u{F907}' => out.push('\u{9F9C}'),
'\u{F908}' => out.push('\u{9F9C}'),
'\u{F909}' => out.push('\u{5951}'),
'\u{F90A}' => out.push('\u{91D1}'),
'\u{F90B}' => out.push('\u{5587}'),
'\u{F90C}' => out.push('\u{5948}'),
'\u{F90D}' => out.push('\u{61F6}'),
'\u{F90E}' => out.push('\u{7669}'),
'\u{F90F}' => out.push('\u{7F85}'),
'\u{F910}' => out.push('\u{863F}'),
'\u{F911}' => out.push('\u{87BA}'),
'\u{F912}' => out.push('\u{88F8}'),
'\u{F913}' => out.push('\u{908F}'),
'\u{F914}' => out.push('\u{6A02}'),
'\u{F915}' => out.push('\u{6D1B}'),
'\u{F916}' => out.push('\u{70D9}'),
'\u{F917}' => out.push('\u{73DE}'),
'\u{F918}' => out.push('\u{843D}'),
'\u{F919}' => out.push('\u{916A}'),
'\u{F91A}' => out.push('\u{99F1}'),
'\u{F91B}' => out.push('\u{4E82}'),
'\u{F91C}' => out.push('\u{5375}'),
'\u{F91D}' => out.push('\u{6B04}'),
'\u{F91E}' => out.push('\u{721B}'),
'\u{F91F}' => out.push('\u{862D}'),
'\u{F920}' => out.push('\u{9E1E}'),
'\u{F921}' => out.push('\u{5D50}'),
'\u{F922}' => out.push('\u{6FEB}'),
'\u{F923}' => out.push('\u{85CD}'),
'\u{F924}' => out.push('\u{8964}'),
'\u{F925}' => out.push('\u{62C9}'),
'\u{F926}' => out.push('\u{81D8}'),
'\u{F927}' => out.push('\u{881F}'),
'\u{F928}' => out.push('\u{5ECA}'),
'\u{F929}' => out.push('\u{6717}'),
'\u{F92A}' => out.push('\u{6D6A}'),
'\u{F92B}' => out.push('\u{72FC}'),
'\u{F92C}' => out.push('\u{90CE}'),
'\u{F92D}' => out.push('\u{4F86}'),
'\u{F92E}' => out.push('\u{51B7}'),
'\u{F92F}' => out.push('\u{52DE}'),
'\u{F930}' => out.push('\u{64C4}'),
'\u{F931}' => out.push('\u{6AD3}'),
'\u{F932}' => out.push('\u{7210}'),
'\u{F933}' => out.push('\u{76E7}'),
'\u{F934}' => out.push('\u{8001}'),
'\u{F935}' => out.push('\u{8606}'),
'\u{F936}' => out.push('\u{865C}'),
'\u{F937}' => out.push('\u{8DEF}'),
'\u{F938}' => out.push('\u{9732}'),
'\u{F939}' => out.push('\u{9B6F}'),
'\u{F93A}' => out.push('\u{9DFA}'),
'\u{F93B}' => out.push('\u{788C}'),
'\u{F93C}' => out.push('\u{797F}'),
'\u{F93D}' => out.push('\u{7DA0}'),
'\u{F93E}' => out.push('\u{83C9}'),
'\u{F93F}' => out.push('\u{9304}'),
'\u{F940}' => out.push('\u{9E7F}'),
'\u{F941}' => out.push('\u{8AD6}'),
'\u{F942}' => out.push('\u{58DF}'),
'\u{F943}' => out.push('\u{5F04}'),
'\u{F944}' => out.push('\u{7C60}'),
'\u{F945}' => out.push('\u{807E}'),
'\u{F946}' => out.push('\u{7262}'),
'\u{F947}' => out.push('\u{78CA}'),
'\u{F948}' => out.push('\u{8CC2}'),
'\u{F949}' => out.push('\u{96F7}'),
'\u{F94A}' => out.push('\u{58D8}'),
'\u{F94B}' => out.push('\u{5C62}'),
'\u{F94C}' => out.push('\u{6A13}'),
'\u{F94D}' => out.push('\u{6DDA}'),
'\u{F94E}' => out.push('\u{6F0F}'),
'\u{F94F}' => out.push('\u{7D2F}'),
'\u{F950}' => out.push('\u{7E37}'),
'\u{F951}' => out.push('\u{964B}'),
'\u{F952}' => out.push('\u{52D2}'),
'\u{F953}' => out.push('\u{808B}'),
'\u{F954}' => out.push('\u{51DC}'),
'\u{F955}' => out.push('\u{51CC}'),
'\u{F956}' => out.push('\u{7A1C}'),
'\u{F957}' => out.push('\u{7DBE}'),
'\u{F958}' => out.push('\u{83F1}'),
'\u{F959}' => out.push('\u{9675}'),
'\u{F95A}' => out.push('\u{8B80}'),
'\u{F95B}' => out.push('\u{62CF}'),
'\u{F95C}' => out.push('\u{6A02}'),
'\u{F95D}' => out.push('\u{8AFE}'),
'\u{F95E}' => out.push('\u{4E39}'),
'\u{F95F}' => out.push('\u{5BE7}'),
'\u{F960}' => out.push('\u{6012}'),
'\u{F961}' => out.push('\u{7387}'),
'\u{F962}' => out.push('\u{7570}'),
'\u{F963}' => out.push('\u{5317}'),
'\u{F964}' => out.push('\u{78FB}'),
'\u{F965}' => out.push('\u{4FBF}'),
'\u{F966}' => out.push('\u{5FA9}'),
'\u{F967}' => out.push('\u{4E0D}'),
'\u{F968}' => out.push('\u{6CCC}'),
'\u{F969}' => out.push('\u{6578}'),
'\u{F96A}' => out.push('\u{7D22}'),
'\u{F96B}' => out.push('\u{53C3}'),
'\u{F96C}' => out.push('\u{585E}'),
'\u{F96D}' => out.push('\u{7701}'),
'\u{F96E}' => out.push('\u{8449}'),
'\u{F96F}' => out.push('\u{8AAA}'),
'\u{F970}' => out.push('\u{6BBA}'),
'\u{F971}' => out.push('\u{8FB0}'),
'\u{F972}' => out.push('\u{6C88}'),
'\u{F973}' => out.push('\u{62FE}'),
'\u{F974}' => out.push('\u{82E5}'),
'\u{F975}' => out.push('\u{63A0}'),
'\u{F976}' => out.push('\u{7565}'),
'\u{F977}' => out.push('\u{4EAE}'),
'\u{F978}' => out.push('\u{5169}'),
'\u{F979}' => out.push('\u{51C9}'),
'\u{F97A}' => out.push('\u{6881}'),
'\u{F97B}' => out.push('\u{7CE7}'),
'\u{F97C}' => out.push('\u{826F}'),
'\u{F97D}' => out.push('\u{8AD2}'),
'\u{F97E}' => out.push('\u{91CF}'),
'\u{F97F}' => out.push('\u{52F5}'),
'\u{F980}' => out.push('\u{5442}'),
'\u{F981}' => out.push('\u{5973}'),
'\u{F982}' => out.push('\u{5EEC}'),
'\u{F983}' => out.push('\u{65C5}'),
'\u{F984}' => out.push('\u{6FFE}'),
'\u{F985}' => out.push('\u{792A}'),
'\u{F986}' => out.push('\u{95AD}'),
'\u{F987}' => out.push('\u{9A6A}'),
'\u{F988}' => out.push('\u{9E97}'),
'\u{F989}' => out.push('\u{9ECE}'),
'\u{F98A}' => out.push('\u{529B}'),
'\u{F98B}' => out.push('\u{66C6}'),
'\u{F98C}' => out.push('\u{6B77}'),
'\u{F98D}' => out.push('\u{8F62}'),
'\u{F98E}' => out.push('\u{5E74}'),
'\u{F98F}' => out.push('\u{6190}'),
'\u{F990}' => out.push('\u{6200}'),
'\u{F991}' => out.push('\u{649A}'),
'\u{F992}' => out.push('\u{6F23}'),
'\u{F993}' => out.push('\u{7149}'),
'\u{F994}' => out.push('\u{7489}'),
'\u{F995}' => out.push('\u{79CA}'),
'\u{F996}' => out.push('\u{7DF4}'),
'\u{F997}' => out.push('\u{806F}'),
'\u{F998}' => out.push('\u{8F26}'),
'\u{F999}' => out.push('\u{84EE}'),
'\u{F99A}' => out.push('\u{9023}'),
'\u{F99B}' => out.push('\u{934A}'),
'\u{F99C}' => out.push('\u{5217}'),
'\u{F99D}' => out.push('\u{52A3}'),
'\u{F99E}' => out.push('\u{54BD}'),
'\u{F99F}' => out.push('\u{70C8}'),
'\u{F9A0}' => out.push('\u{88C2}'),
'\u{F9A1}' => out.push('\u{8AAA}'),
'\u{F9A2}' => out.push('\u{5EC9}'),
'\u{F9A3}' => out.push('\u{5FF5}'),
'\u{F9A4}' => out.push('\u{637B}'),
'\u{F9A5}' => out.push('\u{6BAE}'),
'\u{F9A6}' => out.push('\u{7C3E}'),
'\u{F9A7}' => out.push('\u{7375}'),
'\u{F9A8}' => out.push('\u{4EE4}'),
'\u{F9A9}' => out.push('\u{56F9}'),
'\u{F9AA}' => out.push('\u{5BE7}'),
'\u{F9AB}' => out.push('\u{5DBA}'),
'\u{F9AC}' => out.push('\u{601C}'),
'\u{F9AD}' => out.push('\u{73B2}'),
'\u{F9AE}' => out.push('\u{7469}'),
'\u{F9AF}' => out.push('\u{7F9A}'),
'\u{F9B0}' => out.push('\u{8046}'),
'\u{F9B1}' => out.push('\u{9234}'),
'\u{F9B2}' => out.push('\u{96F6}'),
'\u{F9B3}' => out.push('\u{9748}'),
'\u{F9B4}' => out.push('\u{9818}'),
'\u{F9B5}' => out.push('\u{4F8B}'),
'\u{F9B6}' => out.push('\u{79AE}'),
'\u{F9B7}' => out.push('\u{91B4}'),
'\u{F9B8}' => out.push('\u{96B8}'),
'\u{F9B9}' => out.push('\u{60E1}'),
'\u{F9BA}' => out.push('\u{4E86}'),
'\u{F9BB}' => out.push('\u{50DA}'),
'\u{F9BC}' => out.push('\u{5BEE}'),
'\u{F9BD}' => out.push('\u{5C3F}'),
'\u{F9BE}' => out.push('\u{6599}'),
'\u{F9BF}' => out.push('\u{6A02}'),
'\u{F9C0}' => out.push('\u{71CE}'),
'\u{F9C1}' => out.push('\u{7642}'),
'\u{F9C2}' => out.push('\u{84FC}'),
'\u{F9C3}' => out.push('\u{907C}'),
'\u{F9C4}' => out.push('\u{9F8D}'),
'\u{F9C5}' => out.push('\u{6688}'),
'\u{F9C6}' => out.push('\u{962E}'),
'\u{F9C7}' => out.push('\u{5289}'),
'\u{F9C8}' => out.push('\u{677B}'),
'\u{F9C9}' => out.push('\u{67F3}'),
'\u{F9CA}' => out.push('\u{6D41}'),
'\u{F9CB}' => out.push('\u{6E9C}'),
'\u{F9CC}' => out.push('\u{7409}'),
'\u{F9CD}' => out.push('\u{7559}'),
'\u{F9CE}' => out.push('\u{786B}'),
'\u{F9CF}' => out.push('\u{7D10}'),
'\u{F9D0}' => out.push('\u{985E}'),
'\u{F9D1}' => out.push('\u{516D}'),
'\u{F9D2}' => out.push('\u{622E}'),
'\u{F9D3}' => out.push('\u{9678}'),
'\u{F9D4}' => out.push('\u{502B}'),
'\u{F9D5}' => out.push('\u{5D19}'),
'\u{F9D6}' => out.push('\u{6DEA}'),
'\u{F9D7}' => out.push('\u{8F2A}'),
'\u{F9D8}' => out.push('\u{5F8B}'),
'\u{F9D9}' => out.push('\u{6144}'),
'\u{F9DA}' => out.push('\u{6817}'),
'\u{F9DB}' => out.push('\u{7387}'),
'\u{F9DC}' => out.push('\u{9686}'),
'\u{F9DD}' => out.push('\u{5229}'),
'\u{F9DE}' => out.push('\u{540F}'),
'\u{F9DF}' => out.push('\u{5C65}'),
'\u{F9E0}' => out.push('\u{6613}'),
'\u{F9E1}' => out.push('\u{674E}'),
'\u{F9E2}' => out.push('\u{68A8}'),
'\u{F9E3}' => out.push('\u{6CE5}'),
'\u{F9E4}' => out.push('\u{7406}'),
'\u{F9E5}' => out.push('\u{75E2}'),
'\u{F9E6}' => out.push('\u{7F79}'),
'\u{F9E7}' => out.push('\u{88CF}'),
'\u{F9E8}' => out.push('\u{88E1}'),
'\u{F9E9}' => out.push('\u{91CC}'),
'\u{F9EA}' => out.push('\u{96E2}'),
'\u{F9EB}' => out.push('\u{533F}'),
'\u{F9EC}' => out.push('\u{6EBA}'),
'\u{F9ED}' => out.push('\u{541D}'),
'\u{F9EE}' => out.push('\u{71D0}'),
'\u{F9EF}' => out.push('\u{7498}'),
'\u{F9F0}' => out.push('\u{85FA}'),
'\u{F9F1}' => out.push('\u{96A3}'),
'\u{F9F2}' => out.push('\u{9C57}'),
'\u{F9F3}' => out.push('\u{9E9F}'),
'\u{F9F4}' => out.push('\u{6797}'),
'\u{F9F5}' => out.push('\u{6DCB}'),
'\u{F9F6}' => out.push('\u{81E8}'),
'\u{F9F7}' => out.push('\u{7ACB}'),
'\u{F9F8}' => out.push('\u{7B20}'),
'\u{F9F9}' => out.push('\u{7C92}'),
'\u{F9FA}' => out.push('\u{72C0}'),
'\u{F9FB}' => out.push('\u{7099}'),
'\u{F9FC}' => out.push('\u{8B58}'),
'\u{F9FD}' => out.push('\u{4EC0}'),
'\u{F9FE}' => out.push('\u{8336}'),
'\u{F9FF}' => out.push('\u{523A}'),
'\u{FA00}' => out.push('\u{5207}'),
'\u{FA01}' => out.push('\u{5EA6}'),
'\u{FA02}' => out.push('\u{62D3}'),
'\u{FA03}' => out.push('\u{7CD6}'),
'\u{FA04}' => out.push('\u{5B85}'),
'\u{FA05}' => out.push('\u{6D1E}'),
'\u{FA06}' => out.push('\u{66B4}'),
'\u{FA07}' => out.push('\u{8F3B}'),
'\u{FA08}' => out.push('\u{884C}'),
'\u{FA09}' => out.push('\u{964D}'),
'\u{FA0A}' => out.push('\u{898B}'),
'\u{FA0B}' => out.push('\u{5ED3}'),
'\u{FA0C}' => out.push('\u{5140}'),
'\u{FA0D}' => out.push('\u{55C0}'),
'\u{FA10}' => out.push('\u{585A}'),
'\u{FA12}' => out.push('\u{6674}'),
'\u{FA15}' => out.push('\u{51DE}'),
'\u{FA16}' => out.push('\u{732A}'),
'\u{FA17}' => out.push('\u{76CA}'),
'\u{FA18}' => out.push('\u{793C}'),
'\u{FA19}' => out.push('\u{795E}'),
'\u{FA1A}' => out.push('\u{7965}'),
'\u{FA1B}' => out.push('\u{798F}'),
'\u{FA1C}' => out.push('\u{9756}'),
'\u{FA1D}' => out.push('\u{7CBE}'),
'\u{FA1E}' => out.push('\u{7FBD}'),
'\u{FA20}' => out.push('\u{8612}'),
'\u{FA22}' => out.push('\u{8AF8}'),
'\u{FA25}' => out.push('\u{9038}'),
'\u{FA26}' => out.push('\u{90FD}'),
'\u{FA2A}' => out.push('\u{98EF}'),
'\u{FA2B}' => out.push('\u{98FC}'),
'\u{FA2C}' => out.push('\u{9928}'),
'\u{FA2D}' => out.push('\u{9DB4}'),
'\u{FA2E}' => out.push('\u{90DE}'),
'\u{FA2F}' => out.push('\u{96B7}'),
'\u{FA30}' => out.push('\u{4FAE}'),
'\u{FA31}' => out.push('\u{50E7}'),
'\u{FA32}' => out.push('\u{514D}'),
'\u{FA33}' => out.push('\u{52C9}'),
'\u{FA34}' => out.push('\u{52E4}'),
'\u{FA35}' => out.push('\u{5351}'),
'\u{FA36}' => out.push('\u{559D}'),
'\u{FA37}' => out.push('\u{5606}'),
'\u{FA38}' => out.push('\u{5668}'),
'\u{FA39}' => out.push('\u{5840}'),
'\u{FA3A}' => out.push('\u{58A8}'),
'\u{FA3B}' => out.push('\u{5C64}'),
'\u{FA3C}' => out.push('\u{5C6E}'),
'\u{FA3D}' => out.push('\u{6094}'),
'\u{FA3E}' => out.push('\u{6168}'),
'\u{FA3F}' => out.push('\u{618E}'),
'\u{FA40}' => out.push('\u{61F2}'),
'\u{FA41}' => out.push('\u{654F}'),
'\u{FA42}' => out.push('\u{65E2}'),
'\u{FA43}' => out.push('\u{6691}'),
'\u{FA44}' => out.push('\u{6885}'),
'\u{FA45}' => out.push('\u{6D77}'),
'\u{FA46}' => out.push('\u{6E1A}'),
'\u{FA47}' => out.push('\u{6F22}'),
'\u{FA48}' => out.push('\u{716E}'),
'\u{FA49}' => out.push('\u{722B}'),
'\u{FA4A}' => out.push('\u{7422}'),
'\u{FA4B}' => out.push('\u{7891}'),
'\u{FA4C}' => out.push('\u{793E}'),
'\u{FA4D}' => out.push('\u{7949}'),
'\u{FA4E}' => out.push('\u{7948}'),
'\u{FA4F}' => out.push('\u{7950}'),
'\u{FA50}' => out.push('\u{7956}'),
'\u{FA51}' => out.push('\u{795D}'),
'\u{FA52}' => out.push('\u{798D}'),
'\u{FA53}' => out.push('\u{798E}'),
'\u{FA54}' => out.push('\u{7A40}'),
'\u{FA55}' => out.push('\u{7A81}'),
'\u{FA56}' => out.push('\u{7BC0}'),
'\u{FA57}' => out.push('\u{7DF4}'),
'\u{FA58}' => out.push('\u{7E09}'),
'\u{FA59}' => out.push('\u{7E41}'),
'\u{FA5A}' => out.push('\u{7F72}'),
'\u{FA5B}' => out.push('\u{8005}'),
'\u{FA5C}' => out.push('\u{81ED}'),
'\u{FA5D}' => out.push('\u{8279}'),
'\u{FA5E}' => out.push('\u{8279}'),
'\u{FA5F}' => out.push('\u{8457}'),
'\u{FA60}' => out.push('\u{8910}'),
'\u{FA61}' => out.push('\u{8996}'),
'\u{FA62}' => out.push('\u{8B01}'),
'\u{FA63}' => out.push('\u{8B39}'),
'\u{FA64}' => out.push('\u{8CD3}'),
'\u{FA65}' => out.push('\u{8D08}'),
'\u{FA66}' => out.push('\u{8FB6}'),
'\u{FA67}' => out.push('\u{9038}'),
'\u{FA68}' => out.push('\u{96E3}'),
'\u{FA69}' => out.push('\u{97FF}'),
'\u{FA6A}' => out.push('\u{983B}'),
'\u{FA6B}' => out.push('\u{6075}'),
'\u{FA6C}' => out.push('\u{242EE}'),
'\u{FA6D}' => out.push('\u{8218}'),
'\u{FA70}' => out.push('\u{4E26}'),
'\u{FA71}' => out.push('\u{51B5}'),
'\u{FA72}' => out.push('\u{5168}'),
'\u{FA73}' => out.push('\u{4F80}'),
'\u{FA74}' => out.push('\u{5145}'),
'\u{FA75}' => out.push('\u{5180}'),
'\u{FA76}' => out.push('\u{52C7}'),
'\u{FA77}' => out.push('\u{52FA}'),
'\u{FA78}' => out.push('\u{559D}'),
'\u{FA79}' => out.push('\u{5555}'),
'\u{FA7A}' => out.push('\u{5599}'),
'\u{FA7B}' => out.push('\u{55E2}'),
'\u{FA7C}' => out.push('\u{585A}'),
'\u{FA7D}' => out.push('\u{58B3}'),
'\u{FA7E}' => out.push('\u{5944}'),
'\u{FA7F}' => out.push('\u{5954}'),
'\u{FA80}' => out.push('\u{5A62}'),
'\u{FA81}' => out.push('\u{5B28}'),
'\u{FA82}' => out.push('\u{5ED2}'),
'\u{FA83}' => out.push('\u{5ED9}'),
'\u{FA84}' => out.push('\u{5F69}'),
'\u{FA85}' => out.push('\u{5FAD}'),
'\u{FA86}' => out.push('\u{60D8}'),
'\u{FA87}' => out.push('\u{614E}'),
'\u{FA88}' => out.push('\u{6108}'),
'\u{FA89}' => out.push('\u{618E}'),
'\u{FA8A}' => out.push('\u{6160}'),
'\u{FA8B}' => out.push('\u{61F2}'),
'\u{FA8C}' => out.push('\u{6234}'),
'\u{FA8D}' => out.push('\u{63C4}'),
'\u{FA8E}' => out.push('\u{641C}'),
'\u{FA8F}' => out.push('\u{6452}'),
'\u{FA90}' => out.push('\u{6556}'),
'\u{FA91}' => out.push('\u{6674}'),
'\u{FA92}' => out.push('\u{6717}'),
'\u{FA93}' => out.push('\u{671B}'),
'\u{FA94}' => out.push('\u{6756}'),
'\u{FA95}' => out.push('\u{6B79}'),
'\u{FA96}' => out.push('\u{6BBA}'),
'\u{FA97}' => out.push('\u{6D41}'),
'\u{FA98}' => out.push('\u{6EDB}'),
'\u{FA99}' => out.push('\u{6ECB}'),
'\u{FA9A}' => out.push('\u{6F22}'),
'\u{FA9B}' => out.push('\u{701E}'),
'\u{FA9C}' => out.push('\u{716E}'),
'\u{FA9D}' => out.push('\u{77A7}'),
'\u{FA9E}' => out.push('\u{7235}'),
'\u{FA9F}' => out.push('\u{72AF}'),
'\u{FAA0}' => out.push('\u{732A}'),
'\u{FAA1}' => out.push('\u{7471}'),
'\u{FAA2}' => out.push('\u{7506}'),
'\u{FAA3}' => out.push('\u{753B}'),
'\u{FAA4}' => out.push('\u{761D}'),
'\u{FAA5}' => out.push('\u{761F}'),
'\u{FAA6}' => out.push('\u{76CA}'),
'\u{FAA7}' => out.push('\u{76DB}'),
'\u{FAA8}' => out.push('\u{76F4}'),
'\u{FAA9}' => out.push('\u{774A}'),
'\u{FAAA}' => out.push('\u{7740}'),
'\u{FAAB}' => out.push('\u{78CC}'),
'\u{FAAC}' => out.push('\u{7AB1}'),
'\u{FAAD}' => out.push('\u{7BC0}'),
'\u{FAAE}' => out.push('\u{7C7B}'),
'\u{FAAF}' => out.push('\u{7D5B}'),
'\u{FAB0}' => out.push('\u{7DF4}'),
'\u{FAB1}' => out.push('\u{7F3E}'),
'\u{FAB2}' => out.push('\u{8005}'),
'\u{FAB3}' => out.push('\u{8352}'),
'\u{FAB4}' => out.push('\u{83EF}'),
'\u{FAB5}' => out.push('\u{8779}'),
'\u{FAB6}' => out.push('\u{8941}'),
'\u{FAB7}' => out.push('\u{8986}'),
'\u{FAB8}' => out.push('\u{8996}'),
'\u{FAB9}' => out.push('\u{8ABF}'),
'\u{FABA}' => out.push('\u{8AF8}'),
'\u{FABB}' => out.push('\u{8ACB}'),
'\u{FABC}' => out.push('\u{8B01}'),
'\u{FABD}' => out.push('\u{8AFE}'),
'\u{FABE}' => out.push('\u{8AED}'),
'\u{FABF}' => out.push('\u{8B39}'),
'\u{FAC0}' => out.push('\u{8B8A}'),
'\u{FAC1}' => out.push('\u{8D08}'),
'\u{FAC2}' => out.push('\u{8F38}'),
'\u{FAC3}' => out.push('\u{9072}'),
'\u{FAC4}' => out.push('\u{9199}'),
'\u{FAC5}' => out.push('\u{9276}'),
'\u{FAC6}' => out.push('\u{967C}'),
'\u{FAC7}' => out.push('\u{96E3}'),
'\u{FAC8}' => out.push('\u{9756}'),
'\u{FAC9}' => out.push('\u{97DB}'),
'\u{FACA}' => out.push('\u{97FF}'),
'\u{FACB}' => out.push('\u{980B}'),
'\u{FACC}' => out.push('\u{983B}'),
'\u{FACD}' => out.push('\u{9B12}'),
'\u{FACE}' => out.push('\u{9F9C}'),
'\u{FACF}' => out.push('\u{2284A}'),
'\u{FAD0}' => out.push('\u{22844}'),
'\u{FAD1}' => out.push('\u{233D5}'),
'\u{FAD2}' => out.push('\u{3B9D}'),
'\u{FAD3}' => out.push('\u{4018}'),
'\u{FAD4}' => out.push('\u{4039}'),
'\u{FAD5}' => out.push('\u{25249}'),
'\u{FAD6}' => out.push('\u{25CD0}'),
'\u{FAD7}' => out.push('\u{27ED3}'),
'\u{FAD8}' => out.push('\u{9F43}'),
'\u{FAD9}' => out.push('\u{9F8E}'),
'\u{FB20}' => out.push('\u{5E2}'),
'\u{FB21}' => out.push('\u{5D0}'),
'\u{FB22}' => out.push('\u{5D3}'),
'\u{FB23}' => out.push('\u{5D4}'),
'\u{FB24}' => out.push('\u{5DB}'),
'\u{FB25}' => out.push('\u{5DC}'),
'\u{FB26}' => out.push('\u{5DD}'),
'\u{FB27}' => out.push('\u{5E8}'),
'\u{FB28}' => out.push('\u{5EA}'),
'\u{FB29}' => out.push('+'),
'\u{FB50}' => out.push('\u{671}'),
'\u{FB51}' => out.push('\u{671}'),
'\u{FB52}' => out.push('\u{67B}'),
'\u{FB53}' => out.push('\u{67B}'),
'\u{FB54}' => out.push('\u{67B}'),
'\u{FB55}' => out.push('\u{67B}'),
'\u{FB56}' => out.push('\u{67E}'),
'\u{FB57}' => out.push('\u{67E}'),
'\u{FB58}' => out.push('\u{67E}'),
'\u{FB59}' => out.push('\u{67E}'),
'\u{FB5A}' => out.push('\u{680}'),
'\u{FB5B}' => out.push('\u{680}'),
'\u{FB5C}' => out.push('\u{680}'),
'\u{FB5D}' => out.push('\u{680}'),
'\u{FB5E}' => out.push('\u{67A}'),
'\u{FB5F}' => out.push('\u{67A}'),
'\u{FB60}' => out.push('\u{67A}'),
'\u{FB61}' => out.push('\u{67A}'),
'\u{FB62}' => out.push('\u{67F}'),
'\u{FB63}' => out.push('\u{67F}'),
'\u{FB64}' => out.push('\u{67F}'),
'\u{FB65}' => out.push('\u{67F}'),
'\u{FB66}' => out.push('\u{679}'),
'\u{FB67}' => out.push('\u{679}'),
'\u{FB68}' => out.push('\u{679}'),
'\u{FB69}' => out.push('\u{679}'),
'\u{FB6A}' => out.push('\u{6A4}'),
'\u{FB6B}' => out.push('\u{6A4}'),
'\u{FB6C}' => out.push('\u{6A4}'),
'\u{FB6D}' => out.push('\u{6A4}'),
'\u{FB6E}' => out.push('\u{6A6}'),
'\u{FB6F}' => out.push('\u{6A6}'),
'\u{FB70}' => out.push('\u{6A6}'),
'\u{FB71}' => out.push('\u{6A6}'),
'\u{FB72}' => out.push('\u{684}'),
'\u{FB73}' => out.push('\u{684}'),
'\u{FB74}' => out.push('\u{684}'),
'\u{FB75}' => out.push('\u{684}'),
'\u{FB76}' => out.push('\u{683}'),
'\u{FB77}' => out.push('\u{683}'),
'\u{FB78}' => out.push('\u{683}'),
'\u{FB79}' => out.push('\u{683}'),
'\u{FB7A}' => out.push('\u{686}'),
'\u{FB7B}' => out.push('\u{686}'),
'\u{FB7C}' => out.push('\u{686}'),
'\u{FB7D}' => out.push('\u{686}'),
'\u{FB7E}' => out.push('\u{687}'),
'\u{FB7F}' => out.push('\u{687}'),
'\u{FB80}' => out.push('\u{687}'),
'\u{FB81}' => out.push('\u{687}'),
'\u{FB82}' => out.push('\u{68D}'),
'\u{FB83}' => out.push('\u{68D}'),
'\u{FB84}' => out.push('\u{68C}'),
'\u{FB85}' => out.push('\u{68C}'),
'\u{FB86}' => out.push('\u{68E}'),
'\u{FB87}' => out.push('\u{68E}'),
'\u{FB88}' => out.push('\u{688}'),
'\u{FB89}' => out.push('\u{688}'),
'\u{FB8A}' => out.push('\u{698}'),
'\u{FB8B}' => out.push('\u{698}'),
'\u{FB8C}' => out.push('\u{691}'),
'\u{FB8D}' => out.push('\u{691}'),
'\u{FB8E}' => out.push('\u{6A9}'),
'\u{FB8F}' => out.push('\u{6A9}'),
'\u{FB90}' => out.push('\u{6A9}'),
'\u{FB91}' => out.push('\u{6A9}'),
'\u{FB92}' => out.push('\u{6AF}'),
'\u{FB93}' => out.push('\u{6AF}'),
'\u{FB94}' => out.push('\u{6AF}'),
'\u{FB95}' => out.push('\u{6AF}'),
'\u{FB96}' => out.push('\u{6B3}'),
'\u{FB97}' => out.push('\u{6B3}'),
'\u{FB98}' => out.push('\u{6B3}'),
'\u{FB99}' => out.push('\u{6B3}'),
'\u{FB9A}' => out.push('\u{6B1}'),
'\u{FB9B}' => out.push('\u{6B1}'),
'\u{FB9C}' => out.push('\u{6B1}'),
'\u{FB9D}' => out.push('\u{6B1}'),
'\u{FB9E}' => out.push('\u{6BA}'),
'\u{FB9F}' => out.push('\u{6BA}'),
'\u{FBA0}' => out.push('\u{6BB}'),
'\u{FBA1}' => out.push('\u{6BB}'),
'\u{FBA2}' => out.push('\u{6BB}'),
'\u{FBA3}' => out.push('\u{6BB}'),
'\u{FBA4}' => out.push('\u{6C0}'),
'\u{FBA5}' => out.push('\u{6C0}'),
'\u{FBA6}' => out.push('\u{6C1}'),
'\u{FBA7}' => out.push('\u{6C1}'),
'\u{FBA8}' => out.push('\u{6C1}'),
'\u{FBA9}' => out.push('\u{6C1}'),
'\u{FBAA}' => out.push('\u{6BE}'),
'\u{FBAB}' => out.push('\u{6BE}'),
'\u{FBAC}' => out.push('\u{6BE}'),
'\u{FBAD}' => out.push('\u{6BE}'),
'\u{FBAE}' => out.push('\u{6D2}'),
'\u{FBAF}' => out.push('\u{6D2}'),
'\u{FBB0}' => out.push('\u{6D3}'),
'\u{FBB1}' => out.push('\u{6D3}'),
'\u{FBD3}' => out.push('\u{6AD}'),
'\u{FBD4}' => out.push('\u{6AD}'),
'\u{FBD5}' => out.push('\u{6AD}'),
'\u{FBD6}' => out.push('\u{6AD}'),
'\u{FBD7}' => out.push('\u{6C7}'),
'\u{FBD8}' => out.push('\u{6C7}'),
'\u{FBD9}' => out.push('\u{6C6}'),
'\u{FBDA}' => out.push('\u{6C6}'),
'\u{FBDB}' => out.push('\u{6C8}'),
'\u{FBDC}' => out.push('\u{6C8}'),
'\u{FBDE}' => out.push('\u{6CB}'),
'\u{FBDF}' => out.push('\u{6CB}'),
'\u{FBE0}' => out.push('\u{6C5}'),
'\u{FBE1}' => out.push('\u{6C5}'),
'\u{FBE2}' => out.push('\u{6C9}'),
'\u{FBE3}' => out.push('\u{6C9}'),
'\u{FBE4}' => out.push('\u{6D0}'),
'\u{FBE5}' => out.push('\u{6D0}'),
'\u{FBE6}' => out.push('\u{6D0}'),
'\u{FBE7}' => out.push('\u{6D0}'),
'\u{FBE8}' => out.push('\u{649}'),
'\u{FBE9}' => out.push('\u{649}'),
'\u{FBFC}' => out.push('\u{6CC}'),
'\u{FBFD}' => out.push('\u{6CC}'),
'\u{FBFE}' => out.push('\u{6CC}'),
'\u{FBFF}' => out.push('\u{6CC}'),
'\u{FE31}' => out.push('\u{2014}'),
'\u{FE32}' => out.push('\u{2013}'),
'\u{FE33}' => out.push('_'),
'\u{FE34}' => out.push('_'),
'\u{FE35}' => out.push('('),
'\u{FE36}' => out.push(')'),
'\u{FE37}' => out.push('{'),
'\u{FE38}' => out.push('}'),
'\u{FE39}' => out.push('\u{3014}'),
'\u{FE3A}' => out.push('\u{3015}'),
'\u{FE3B}' => out.push('\u{3010}'),
'\u{FE3C}' => out.push('\u{3011}'),
'\u{FE3D}' => out.push('\u{300A}'),
'\u{FE3E}' => out.push('\u{300B}'),
'\u{FE3F}' => out.push('\u{3008}'),
'\u{FE40}' => out.push('\u{3009}'),
'\u{FE41}' => out.push('\u{300C}'),
'\u{FE42}' => out.push('\u{300D}'),
'\u{FE43}' => out.push('\u{300E}'),
'\u{FE44}' => out.push('\u{300F}'),
'\u{FE47}' => out.push('['),
'\u{FE48}' => out.push(']'),
'\u{FE4D}' => out.push('_'),
'\u{FE4E}' => out.push('_'),
'\u{FE4F}' => out.push('_'),
'\u{FF5F}' => out.push('\u{2985}'),
'\u{FF60}' => out.push('\u{2986}'),
'\u{FF61}' => out.push('\u{3002}'),
'\u{FF62}' => out.push('\u{300C}'),
'\u{FF63}' => out.push('\u{300D}'),
'\u{FF64}' => out.push('\u{3001}'),
'\u{FF65}' => out.push('\u{30FB}'),
'\u{FF66}' => out.push('\u{30F2}'),
'\u{FF67}' => out.push('\u{30A1}'),
'\u{FF68}' => out.push('\u{30A3}'),
'\u{FF69}' => out.push('\u{30A5}'),
'\u{FF6A}' => out.push('\u{30A7}'),
'\u{FF6B}' => out.push('\u{30A9}'),
'\u{FF6C}' => out.push('\u{30E3}'),
'\u{FF6D}' => out.push('\u{30E5}'),
'\u{FF6E}' => out.push('\u{30E7}'),
'\u{FF6F}' => out.push('\u{30C3}'),
'\u{FF70}' => out.push('\u{30FC}'),
'\u{FF71}' => out.push('\u{30A2}'),
'\u{FF72}' => out.push('\u{30A4}'),
'\u{FF73}' => out.push('\u{30A6}'),
'\u{FF74}' => out.push('\u{30A8}'),
'\u{FF75}' => out.push('\u{30AA}'),
'\u{FF76}' => out.push('\u{30AB}'),
'\u{FF77}' => out.push('\u{30AD}'),
'\u{FF78}' => out.push('\u{30AF}'),
'\u{FF79}' => out.push('\u{30B1}'),
'\u{FF7A}' => out.push('\u{30B3}'),
'\u{FF7B}' => out.push('\u{30B5}'),
'\u{FF7C}' => out.push('\u{30B7}'),
'\u{FF7D}' => out.push('\u{30B9}'),
'\u{FF7E}' => out.push('\u{30BB}'),
'\u{FF7F}' => out.push('\u{30BD}'),
'\u{FF80}' => out.push('\u{30BF}'),
'\u{FF81}' => out.push('\u{30C1}'),
'\u{FF82}' => out.push('\u{30C4}'),
'\u{FF83}' => out.push('\u{30C6}'),
'\u{FF84}' => out.push('\u{30C8}'),
'\u{FF85}' => out.push('\u{30CA}'),
'\u{FF86}' => out.push('\u{30CB}'),
'\u{FF87}' => out.push('\u{30CC}'),
'\u{FF88}' => out.push('\u{30CD}'),
'\u{FF89}' => out.push('\u{30CE}'),
'\u{FF8A}' => out.push('\u{30CF}'),
'\u{FF8B}' => out.push('\u{30D2}'),
'\u{FF8C}' => out.push('\u{30D5}'),
'\u{FF8D}' => out.push('\u{30D8}'),
'\u{FF8E}' => out.push('\u{30DB}'),
'\u{FF8F}' => out.push('\u{30DE}'),
'\u{FF90}' => out.push('\u{30DF}'),
'\u{FF91}' => out.push('\u{30E0}'),
'\u{FF92}' => out.push('\u{30E1}'),
'\u{FF93}' => out.push('\u{30E2}'),
'\u{FF94}' => out.push('\u{30E4}'),
'\u{FF95}' => out.push('\u{30E6}'),
'\u{FF96}' => out.push('\u{30E8}'),
'\u{FF97}' => out.push('\u{30E9}'),
'\u{FF98}' => out.push('\u{30EA}'),
'\u{FF99}' => out.push('\u{30EB}'),
'\u{FF9A}' => out.push('\u{30EC}'),
'\u{FF9B}' => out.push('\u{30ED}'),
'\u{FF9C}' => out.push('\u{30EF}'),
'\u{FF9D}' => out.push('\u{30F3}'),
'\u{FF9E}' => out.push('\u{3099}'),
'\u{FF9F}' => out.push('\u{309A}'),
'\u{FFA0}' => out.push('\u{1160}'),
'\u{FFA1}' => out.push('\u{1100}'),
'\u{FFA2}' => out.push('\u{1101}'),
'\u{FFA3}' => out.push('\u{11AA}'),
'\u{FFA4}' => out.push('\u{1102}'),
'\u{FFA5}' => out.push('\u{11AC}'),
'\u{FFA6}' => out.push('\u{11AD}'),
'\u{FFA7}' => out.push('\u{1103}'),
'\u{FFA8}' => out.push('\u{1104}'),
'\u{FFA9}' => out.push('\u{1105}'),
'\u{FFAA}' => out.push('\u{11B0}'),
'\u{FFAB}' => out.push('\u{11B1}'),
'\u{FFAC}' => out.push('\u{11B2}'),
'\u{FFAD}' => out.push('\u{11B3}'),
'\u{FFAE}' => out.push('\u{11B4}'),
'\u{FFAF}' => out.push('\u{11B5}'),
'\u{FFB0}' => out.push('\u{111A}'),
'\u{FFB1}' => out.push('\u{1106}'),
'\u{FFB2}' => out.push('\u{1107}'),
'\u{FFB3}' => out.push('\u{1108}'),
'\u{FFB4}' => out.push('\u{1121}'),
'\u{FFB5}' => out.push('\u{1109}'),
'\u{FFB6}' => out.push('\u{110A}'),
'\u{FFB7}' => out.push('\u{110B}'),
'\u{FFB8}' => out.push('\u{110C}'),
'\u{FFB9}' => out.push('\u{110D}'),
'\u{FFBA}' => out.push('\u{110E}'),
'\u{FFBB}' => out.push('\u{110F}'),
'\u{FFBC}' => out.push('\u{1110}'),
'\u{FFBD}' => out.push('\u{1111}'),
'\u{FFBE}' => out.push('\u{1112}'),
'\u{FFC2}' => out.push('\u{1161}'),
'\u{FFC3}' => out.push('\u{1162}'),
'\u{FFC4}' => out.push('\u{1163}'),
'\u{FFC5}' => out.push('\u{1164}'),
'\u{FFC6}' => out.push('\u{1165}'),
'\u{FFC7}' => out.push('\u{1166}'),
'\u{FFCA}' => out.push('\u{1167}'),
'\u{FFCB}' => out.push('\u{1168}'),
'\u{FFCC}' => out.push('\u{1169}'),
'\u{FFCD}' => out.push('\u{116A}'),
'\u{FFCE}' => out.push('\u{116B}'),
'\u{FFCF}' => out.push('\u{116C}'),
'\u{FFD2}' => out.push('\u{116D}'),
'\u{FFD3}' => out.push('\u{116E}'),
'\u{FFD4}' => out.push('\u{116F}'),
'\u{FFD5}' => out.push('\u{1170}'),
'\u{FFD6}' => out.push('\u{1171}'),
'\u{FFD7}' => out.push('\u{1172}'),
'\u{FFDA}' => out.push('\u{1173}'),
'\u{FFDB}' => out.push('\u{1174}'),
'\u{FFDC}' => out.push('\u{1175}'),
'\u{FFE0}' => out.push('\u{A2}'),
'\u{FFE1}' => out.push('\u{A3}'),
'\u{FFE2}' => out.push('\u{AC}'),
'\u{FFE4}' => out.push('\u{A6}'),
'\u{FFE5}' => out.push('\u{A5}'),
'\u{FFE6}' => out.push('\u{20A9}'),
'\u{FFE8}' => out.push('\u{2502}'),
'\u{FFE9}' => out.push('\u{2190}'),
'\u{FFEA}' => out.push('\u{2191}'),
'\u{FFEB}' => out.push('\u{2192}'),
'\u{FFEC}' => out.push('\u{2193}'),
'\u{FFED}' => out.push('\u{25A0}'),
'\u{FFEE}' => out.push('\u{25CB}'),
'\u{A8}' => out.push_str(" \u{308}"),
'\u{AF}' => out.push_str(" \u{304}"),
'\u{B4}' => out.push_str(" \u{301}"),
'\u{B8}' => out.push_str(" \u{327}"),
'\u{BC}' => out.push_str("1\u{2044}4"),
'\u{BD}' => out.push_str("1\u{2044}2"),
'\u{BE}' => out.push_str("3\u{2044}4"),
'\u{2017}' => out.push_str(" \u{333}"),
'\u{2025}' => out.push_str(".."),
'\u{2026}' => out.push_str("..."),
'\u{2033}' => out.push_str("\u{2032}\u{2032}"),
'\u{2034}' => out.push_str("\u{2032}\u{2032}\u{2032}"),
'\u{2036}' => out.push_str("\u{2035}\u{2035}"),
'\u{2037}' => out.push_str("\u{2035}\u{2035}\u{2035}"),
'\u{203C}' => out.push_str("!!"),
'\u{203E}' => out.push_str(" \u{305}"),
'\u{2047}' => out.push_str("??"),
'\u{2048}' => out.push_str("?!"),
'\u{2049}' => out.push_str("!?"),
'\u{2057}' => out.push_str("\u{2032}\u{2032}\u{2032}\u{2032}"),
'\u{20A8}' => out.push_str("Rs"),
'\u{2100}' => out.push_str("a/c"),
'\u{2101}' => out.push_str("a/s"),
'\u{2103}' => out.push_str("\u{B0}C"),
'\u{2105}' => out.push_str("c/o"),
'\u{2106}' => out.push_str("c/u"),
'\u{2109}' => out.push_str("\u{B0}F"),
'\u{2116}' => out.push_str("No"),
'\u{2120}' => out.push_str("SM"),
'\u{2121}' => out.push_str("TEL"),
'\u{2122}' => out.push_str("TM"),
'\u{213B}' => out.push_str("FAX"),
'\u{2150}' => out.push_str("1\u{2044}7"),
'\u{2151}' => out.push_str("1\u{2044}9"),
'\u{2152}' => out.push_str("1\u{2044}10"),
'\u{2153}' => out.push_str("1\u{2044}3"),
'\u{2154}' => out.push_str("2\u{2044}3"),
'\u{2155}' => out.push_str("1\u{2044}5"),
'\u{2156}' => out.push_str("2\u{2044}5"),
'\u{2157}' => out.push_str("3\u{2044}5"),
'\u{2158}' => out.push_str("4\u{2044}5"),
'\u{2159}' => out.push_str("1\u{2044}6"),
'\u{215A}' => out.push_str("5\u{2044}6"),
'\u{215B}' => out.push_str("1\u{2044}8"),
'\u{215C}' => out.push_str("3\u{2044}8"),
'\u{215D}' => out.push_str("5\u{2044}8"),
'\u{215E}' => out.push_str("7\u{2044}8"),
'\u{215F}' => out.push_str("1\u{2044}"),
'\u{2161}' => out.push_str("II"),
'\u{2162}' => out.push_str("III"),
'\u{2163}' => out.push_str("IV"),
'\u{2165}' => out.push_str("VI"),
'\u{2166}' => out.push_str("VII"),
'\u{2167}' => out.push_str("VIII"),
'\u{2168}' => out.push_str("IX"),
'\u{216A}' => out.push_str("XI"),
'\u{216B}' => out.push_str("XII"),
'\u{2171}' => out.push_str("ii"),
'\u{2172}' => out.push_str("iii"),
'\u{2173}' => out.push_str("iv"),
'\u{2175}' => out.push_str("vi"),
'\u{2176}' => out.push_str("vii"),
'\u{2177}' => out.push_str("viii"),
'\u{2178}' => out.push_str("ix"),
'\u{217A}' => out.push_str("xi"),
'\u{217B}' => out.push_str("xii"),
'\u{2189}' => out.push_str("0\u{2044}3"),
'\u{222C}' => out.push_str("\u{222B}\u{222B}"),
'\u{222D}' => out.push_str("\u{222B}\u{222B}\u{222B}"),
'\u{222F}' => out.push_str("\u{222E}\u{222E}"),
'\u{2230}' => out.push_str("\u{222E}\u{222E}\u{222E}"),
'\u{2469}' => out.push_str("10"),
'\u{246A}' => out.push_str("11"),
'\u{246B}' => out.push_str("12"),
'\u{246C}' => out.push_str("13"),
'\u{246D}' => out.push_str("14"),
'\u{246E}' => out.push_str("15"),
'\u{246F}' => out.push_str("16"),
'\u{2470}' => out.push_str("17"),
'\u{2471}' => out.push_str("18"),
'\u{2472}' => out.push_str("19"),
'\u{2473}' => out.push_str("20"),
'\u{2474}' => out.push_str("(1)"),
'\u{2475}' => out.push_str("(2)"),
'\u{2476}' => out.push_str("(3)"),
'\u{2477}' => out.push_str("(4)"),
'\u{2478}' => out.push_str("(5)"),
'\u{2479}' => out.push_str("(6)"),
'\u{247A}' => out.push_str("(7)"),
'\u{247B}' => out.push_str("(8)"),
'\u{247C}' => out.push_str("(9)"),
'\u{247D}' => out.push_str("(10)"),
'\u{247E}' => out.push_str("(11)"),
'\u{247F}' => out.push_str("(12)"),
'\u{2480}' => out.push_str("(13)"),
'\u{2481}' => out.push_str("(14)"),
'\u{2482}' => out.push_str("(15)"),
'\u{2483}' => out.push_str("(16)"),
'\u{2484}' => out.push_str("(17)"),
'\u{2485}' => out.push_str("(18)"),
'\u{2486}' => out.push_str("(19)"),
'\u{2487}' => out.push_str("(20)"),
'\u{2488}' => out.push_str("1."),
'\u{2489}' => out.push_str("2."),
'\u{248A}' => out.push_str("3."),
'\u{248B}' => out.push_str("4."),
'\u{248C}' => out.push_str("5."),
'\u{248D}' => out.push_str("6."),
'\u{248E}' => out.push_str("7."),
'\u{248F}' => out.push_str("8."),
'\u{2490}' => out.push_str("9."),
'\u{2491}' => out.push_str("10."),
'\u{2492}' => out.push_str("11."),
'\u{2493}' => out.push_str("12."),
'\u{2494}' => out.push_str("13."),
'\u{2495}' => out.push_str("14."),
'\u{2496}' => out.push_str("15."),
'\u{2497}' => out.push_str("16."),
'\u{2498}' => out.push_str("17."),
'\u{2499}' => out.push_str("18."),
'\u{249A}' => out.push_str("19."),
'\u{249B}' => out.push_str("20."),
'\u{249C}' => out.push_str("(a)"),
'\u{249D}' => out.push_str("(b)"),
'\u{249E}' => out.push_str("(c)"),
'\u{249F}' => out.push_str("(d)"),
'\u{24A0}' => out.push_str("(e)"),
'\u{24A1}' => out.push_str("(f)"),
'\u{24A2}' => out.push_str("(g)"),
'\u{24A3}' => out.push_str("(h)"),
'\u{24A4}' => out.push_str("(i)"),
'\u{24A5}' => out.push_str("(j)"),
'\u{24A6}' => out.push_str("(k)"),
'\u{24A7}' => out.push_str("(l)"),
'\u{24A8}' => out.push_str("(m)"),
'\u{24A9}' => out.push_str("(n)"),
'\u{24AA}' => out.push_str("(o)"),
'\u{24AB}' => out.push_str("(p)"),
'\u{24AC}' => out.push_str("(q)"),
'\u{24AD}' => out.push_str("(r)"),
'\u{24AE}' => out.push_str("(s)"),
'\u{24AF}' => out.push_str("(t)"),
'\u{24B0}' => out.push_str("(u)"),
'\u{24B1}' => out.push_str("(v)"),
'\u{24B2}' => out.push_str("(w)"),
'\u{24B3}' => out.push_str("(x)"),
'\u{24B4}' => out.push_str("(y)"),
'\u{24B5}' => out.push_str("(z)"),
'\u{2A0C}' => out.push_str("\u{222B}\u{222B}\u{222B}\u{222B}"),
'\u{2A74}' => out.push_str("::="),
'\u{2A75}' => out.push_str("=="),
'\u{2A76}' => out.push_str("==="),
'\u{2ADC}' => out.push_str("\u{2ADD}\u{338}"),
'\u{309B}' => out.push_str(" \u{3099}"),
'\u{309C}' => out.push_str(" \u{309A}"),
'\u{309F}' => out.push_str("\u{3088}\u{308A}"),
'\u{30FF}' => out.push_str("\u{30B3}\u{30C8}"),
'\u{3200}' => out.push_str("(\u{1100})"),
'\u{3201}' => out.push_str("(\u{1102})"),
'\u{3202}' => out.push_str("(\u{1103})"),
'\u{3203}' => out.push_str("(\u{1105})"),
'\u{3204}' => out.push_str("(\u{1106})"),
'\u{3205}' => out.push_str("(\u{1107})"),
'\u{3206}' => out.push_str("(\u{1109})"),
'\u{3207}' => out.push_str("(\u{110B})"),
'\u{3208}' => out.push_str("(\u{110C})"),
'\u{3209}' => out.push_str("(\u{110E})"),
'\u{320A}' => out.push_str("(\u{110F})"),
'\u{320B}' => out.push_str("(\u{1110})"),
'\u{320C}' => out.push_str("(\u{1111})"),
'\u{320D}' => out.push_str("(\u{1112})"),
'\u{320E}' => out.push_str("(\u{AC00})"),
'\u{320F}' => out.push_str("(\u{B098})"),
'\u{3210}' => out.push_str("(\u{B2E4})"),
'\u{3211}' => out.push_str("(\u{B77C})"),
'\u{3212}' => out.push_str("(\u{B9C8})"),
'\u{3213}' => out.push_str("(\u{BC14})"),
'\u{3214}' => out.push_str("(\u{C0AC})"),
'\u{3215}' => out.push_str("(\u{C544})"),
'\u{3216}' => out.push_str("(\u{C790})"),
'\u{3217}' => out.push_str("(\u{CC28})"),
'\u{3218}' => out.push_str("(\u{CE74})"),
'\u{3219}' => out.push_str("(\u{D0C0})"),
'\u{321A}' => out.push_str("(\u{D30C})"),
'\u{321B}' => out.push_str("(\u{D558})"),
'\u{321C}' => out.push_str("(\u{C8FC})"),
'\u{321D}' => out.push_str("(\u{C624}\u{C804})"),
'\u{321E}' => out.push_str("(\u{C624}\u{D6C4})"),
'\u{3220}' => out.push_str("(\u{4E00})"),
'\u{3221}' => out.push_str("(\u{4E8C})"),
'\u{3222}' => out.push_str("(\u{4E09})"),
'\u{3223}' => out.push_str("(\u{56DB})"),
'\u{3224}' => out.push_str("(\u{4E94})"),
'\u{3225}' => out.push_str("(\u{516D})"),
'\u{3226}' => out.push_str("(\u{4E03})"),
'\u{3227}' => out.push_str("(\u{516B})"),
'\u{3228}' => out.push_str("(\u{4E5D})"),
'\u{3229}' => out.push_str("(\u{5341})"),
'\u{322A}' => out.push_str("(\u{6708})"),
'\u{322B}' => out.push_str("(\u{706B})"),
'\u{322C}' => out.push_str("(\u{6C34})"),
'\u{322D}' => out.push_str("(\u{6728})"),
'\u{322E}' => out.push_str("(\u{91D1})"),
'\u{322F}' => out.push_str("(\u{571F})"),
'\u{3230}' => out.push_str("(\u{65E5})"),
'\u{3231}' => out.push_str("(\u{682A})"),
'\u{3232}' => out.push_str("(\u{6709})"),
'\u{3233}' => out.push_str("(\u{793E})"),
'\u{3234}' => out.push_str("(\u{540D})"),
'\u{3235}' => out.push_str("(\u{7279})"),
'\u{3236}' => out.push_str("(\u{8CA1})"),
'\u{3237}' => out.push_str("(\u{795D})"),
'\u{3238}' => out.push_str("(\u{52B4})"),
'\u{3239}' => out.push_str("(\u{4EE3})"),
'\u{323A}' => out.push_str("(\u{547C})"),
'\u{323B}' => out.push_str("(\u{5B66})"),
'\u{323C}' => out.push_str("(\u{76E3})"),
'\u{323D}' => out.push_str("(\u{4F01})"),
'\u{323E}' => out.push_str("(\u{8CC7})"),
'\u{323F}' => out.push_str("(\u{5354})"),
'\u{3240}' => out.push_str("(\u{796D})"),
'\u{3241}' => out.push_str("(\u{4F11})"),
'\u{3242}' => out.push_str("(\u{81EA})"),
'\u{3243}' => out.push_str("(\u{81F3})"),
'\u{3250}' => out.push_str("PTE"),
'\u{3251}' => out.push_str("21"),
'\u{3252}' => out.push_str("22"),
'\u{3253}' => out.push_str("23"),
'\u{3254}' => out.push_str("24"),
'\u{3255}' => out.push_str("25"),
'\u{3256}' => out.push_str("26"),
'\u{3257}' => out.push_str("27"),
'\u{3258}' => out.push_str("28"),
'\u{3259}' => out.push_str("29"),
'\u{325A}' => out.push_str("30"),
'\u{325B}' => out.push_str("31"),
'\u{325C}' => out.push_str("32"),
'\u{325D}' => out.push_str("33"),
'\u{325E}' => out.push_str("34"),
'\u{325F}' => out.push_str("35"),
'\u{327C}' => out.push_str("\u{CC38}\u{ACE0}"),
'\u{327D}' => out.push_str("\u{C8FC}\u{C758}"),
'\u{32B1}' => out.push_str("36"),
'\u{32B2}' => out.push_str("37"),
'\u{32B3}' => out.push_str("38"),
'\u{32B4}' => out.push_str("39"),
'\u{32B5}' => out.push_str("40"),
'\u{32B6}' => out.push_str("41"),
'\u{32B7}' => out.push_str("42"),
'\u{32B8}' => out.push_str("43"),
'\u{32B9}' => out.push_str("44"),
'\u{32BA}' => out.push_str("45"),
'\u{32BB}' => out.push_str("46"),
'\u{32BC}' => out.push_str("47"),
'\u{32BD}' => out.push_str("48"),
'\u{32BE}' => out.push_str("49"),
'\u{32BF}' => out.push_str("50"),
'\u{32C0}' => out.push_str("1\u{6708}"),
'\u{32C1}' => out.push_str("2\u{6708}"),
'\u{32C2}' => out.push_str("3\u{6708}"),
'\u{32C3}' => out.push_str("4\u{6708}"),
'\u{32C4}' => out.push_str("5\u{6708}"),
'\u{32C5}' => out.push_str("6\u{6708}"),
'\u{32C6}' => out.push_str("7\u{6708}"),
'\u{32C7}' => out.push_str("8\u{6708}"),
'\u{32C8}' => out.push_str("9\u{6708}"),
'\u{32C9}' => out.push_str("10\u{6708}"),
'\u{32CA}' => out.push_str("11\u{6708}"),
'\u{32CB}' => out.push_str("12\u{6708}"),
'\u{32CC}' => out.push_str("Hg"),
'\u{32CD}' => out.push_str("erg"),
'\u{32CE}' => out.push_str("eV"),
'\u{32CF}' => out.push_str("LTD"),
'\u{32FF}' => out.push_str("\u{4EE4}\u{548C}"),
'\u{3300}' => out.push_str("\u{30A2}\u{30D1}\u{30FC}\u{30C8}"),
'\u{3301}' => out.push_str("\u{30A2}\u{30EB}\u{30D5}\u{30A1}"),
'\u{3302}' => out.push_str("\u{30A2}\u{30F3}\u{30DA}\u{30A2}"),
'\u{3303}' => out.push_str("\u{30A2}\u{30FC}\u{30EB}"),
'\u{3304}' => out.push_str("\u{30A4}\u{30CB}\u{30F3}\u{30B0}"),
'\u{3305}' => out.push_str("\u{30A4}\u{30F3}\u{30C1}"),
'\u{3306}' => out.push_str("\u{30A6}\u{30A9}\u{30F3}"),
'\u{3307}' => out.push_str("\u{30A8}\u{30B9}\u{30AF}\u{30FC}\u{30C9}"),
'\u{3308}' => out.push_str("\u{30A8}\u{30FC}\u{30AB}\u{30FC}"),
'\u{3309}' => out.push_str("\u{30AA}\u{30F3}\u{30B9}"),
'\u{330A}' => out.push_str("\u{30AA}\u{30FC}\u{30E0}"),
'\u{330B}' => out.push_str("\u{30AB}\u{30A4}\u{30EA}"),
'\u{330C}' => out.push_str("\u{30AB}\u{30E9}\u{30C3}\u{30C8}"),
'\u{330D}' => out.push_str("\u{30AB}\u{30ED}\u{30EA}\u{30FC}"),
'\u{330E}' => out.push_str("\u{30AC}\u{30ED}\u{30F3}"),
'\u{330F}' => out.push_str("\u{30AC}\u{30F3}\u{30DE}"),
'\u{3310}' => out.push_str("\u{30AE}\u{30AC}"),
'\u{3311}' => out.push_str("\u{30AE}\u{30CB}\u{30FC}"),
'\u{3312}' => out.push_str("\u{30AD}\u{30E5}\u{30EA}\u{30FC}"),
'\u{3313}' => out.push_str("\u{30AE}\u{30EB}\u{30C0}\u{30FC}"),
'\u{3314}' => out.push_str("\u{30AD}\u{30ED}"),
'\u{3315}' => out.push_str("\u{30AD}\u{30ED}\u{30B0}\u{30E9}\u{30E0}"),
'\u{3316}' => out.push_str("\u{30AD}\u{30ED}\u{30E1}\u{30FC}\u{30C8}\u{30EB}"),
'\u{3317}' => out.push_str("\u{30AD}\u{30ED}\u{30EF}\u{30C3}\u{30C8}"),
'\u{3318}' => out.push_str("\u{30B0}\u{30E9}\u{30E0}"),
'\u{3319}' => out.push_str("\u{30B0}\u{30E9}\u{30E0}\u{30C8}\u{30F3}"),
'\u{331A}' => out.push_str("\u{30AF}\u{30EB}\u{30BC}\u{30A4}\u{30ED}"),
'\u{331B}' => out.push_str("\u{30AF}\u{30ED}\u{30FC}\u{30CD}"),
'\u{331C}' => out.push_str("\u{30B1}\u{30FC}\u{30B9}"),
'\u{331D}' => out.push_str("\u{30B3}\u{30EB}\u{30CA}"),
'\u{331E}' => out.push_str("\u{30B3}\u{30FC}\u{30DD}"),
'\u{331F}' => out.push_str("\u{30B5}\u{30A4}\u{30AF}\u{30EB}"),
'\u{3320}' => out.push_str("\u{30B5}\u{30F3}\u{30C1}\u{30FC}\u{30E0}"),
'\u{3321}' => out.push_str("\u{30B7}\u{30EA}\u{30F3}\u{30B0}"),
'\u{3322}' => out.push_str("\u{30BB}\u{30F3}\u{30C1}"),
'\u{3323}' => out.push_str("\u{30BB}\u{30F3}\u{30C8}"),
'\u{3324}' => out.push_str("\u{30C0}\u{30FC}\u{30B9}"),
'\u{3325}' => out.push_str("\u{30C7}\u{30B7}"),
'\u{3326}' => out.push_str("\u{30C9}\u{30EB}"),
'\u{3327}' => out.push_str("\u{30C8}\u{30F3}"),
'\u{3328}' => out.push_str("\u{30CA}\u{30CE}"),
'\u{3329}' => out.push_str("\u{30CE}\u{30C3}\u{30C8}"),
'\u{332A}' => out.push_str("\u{30CF}\u{30A4}\u{30C4}"),
'\u{332B}' => out.push_str("\u{30D1}\u{30FC}\u{30BB}\u{30F3}\u{30C8}"),
'\u{332C}' => out.push_str("\u{30D1}\u{30FC}\u{30C4}"),
'\u{332D}' => out.push_str("\u{30D0}\u{30FC}\u{30EC}\u{30EB}"),
'\u{332E}' => out.push_str("\u{30D4}\u{30A2}\u{30B9}\u{30C8}\u{30EB}"),
'\u{332F}' => out.push_str("\u{30D4}\u{30AF}\u{30EB}"),
'\u{3330}' => out.push_str("\u{30D4}\u{30B3}"),
'\u{3331}' => out.push_str("\u{30D3}\u{30EB}"),
'\u{3332}' => out.push_str("\u{30D5}\u{30A1}\u{30E9}\u{30C3}\u{30C9}"),
'\u{3333}' => out.push_str("\u{30D5}\u{30A3}\u{30FC}\u{30C8}"),
'\u{3334}' => out.push_str("\u{30D6}\u{30C3}\u{30B7}\u{30A7}\u{30EB}"),
'\u{3335}' => out.push_str("\u{30D5}\u{30E9}\u{30F3}"),
'\u{3336}' => out.push_str("\u{30D8}\u{30AF}\u{30BF}\u{30FC}\u{30EB}"),
'\u{3337}' => out.push_str("\u{30DA}\u{30BD}"),
'\u{3338}' => out.push_str("\u{30DA}\u{30CB}\u{30D2}"),
'\u{3339}' => out.push_str("\u{30D8}\u{30EB}\u{30C4}"),
'\u{333A}' => out.push_str("\u{30DA}\u{30F3}\u{30B9}"),
'\u{333B}' => out.push_str("\u{30DA}\u{30FC}\u{30B8}"),
'\u{333C}' => out.push_str("\u{30D9}\u{30FC}\u{30BF}"),
'\u{333D}' => out.push_str("\u{30DD}\u{30A4}\u{30F3}\u{30C8}"),
'\u{333E}' => out.push_str("\u{30DC}\u{30EB}\u{30C8}"),
'\u{333F}' => out.push_str("\u{30DB}\u{30F3}"),
'\u{3340}' => out.push_str("\u{30DD}\u{30F3}\u{30C9}"),
'\u{3341}' => out.push_str("\u{30DB}\u{30FC}\u{30EB}"),
'\u{3342}' => out.push_str("\u{30DB}\u{30FC}\u{30F3}"),
'\u{3343}' => out.push_str("\u{30DE}\u{30A4}\u{30AF}\u{30ED}"),
'\u{3344}' => out.push_str("\u{30DE}\u{30A4}\u{30EB}"),
'\u{3345}' => out.push_str("\u{30DE}\u{30C3}\u{30CF}"),
'\u{3346}' => out.push_str("\u{30DE}\u{30EB}\u{30AF}"),
'\u{3347}' => out.push_str("\u{30DE}\u{30F3}\u{30B7}\u{30E7}\u{30F3}"),
'\u{3348}' => out.push_str("\u{30DF}\u{30AF}\u{30ED}\u{30F3}"),
'\u{3349}' => out.push_str("\u{30DF}\u{30EA}"),
'\u{334A}' => out.push_str("\u{30DF}\u{30EA}\u{30D0}\u{30FC}\u{30EB}"),
'\u{334B}' => out.push_str("\u{30E1}\u{30AC}"),
'\u{334C}' => out.push_str("\u{30E1}\u{30AC}\u{30C8}\u{30F3}"),
'\u{334D}' => out.push_str("\u{30E1}\u{30FC}\u{30C8}\u{30EB}"),
'\u{334E}' => out.push_str("\u{30E4}\u{30FC}\u{30C9}"),
'\u{334F}' => out.push_str("\u{30E4}\u{30FC}\u{30EB}"),
'\u{3350}' => out.push_str("\u{30E6}\u{30A2}\u{30F3}"),
'\u{3351}' => out.push_str("\u{30EA}\u{30C3}\u{30C8}\u{30EB}"),
'\u{3352}' => out.push_str("\u{30EA}\u{30E9}"),
'\u{3353}' => out.push_str("\u{30EB}\u{30D4}\u{30FC}"),
'\u{3354}' => out.push_str("\u{30EB}\u{30FC}\u{30D6}\u{30EB}"),
'\u{3355}' => out.push_str("\u{30EC}\u{30E0}"),
'\u{3356}' => out.push_str("\u{30EC}\u{30F3}\u{30C8}\u{30B2}\u{30F3}"),
'\u{3357}' => out.push_str("\u{30EF}\u{30C3}\u{30C8}"),
'\u{3358}' => out.push_str("0\u{70B9}"),
'\u{3359}' => out.push_str("1\u{70B9}"),
'\u{335A}' => out.push_str("2\u{70B9}"),
'\u{335B}' => out.push_str("3\u{70B9}"),
'\u{335C}' => out.push_str("4\u{70B9}"),
'\u{335D}' => out.push_str("5\u{70B9}"),
'\u{335E}' => out.push_str("6\u{70B9}"),
'\u{335F}' => out.push_str("7\u{70B9}"),
'\u{3360}' => out.push_str("8\u{70B9}"),
'\u{3361}' => out.push_str("9\u{70B9}"),
'\u{3362}' => out.push_str("10\u{70B9}"),
'\u{3363}' => out.push_str("11\u{70B9}"),
'\u{3364}' => out.push_str("12\u{70B9}"),
'\u{3365}' => out.push_str("13\u{70B9}"),
'\u{3366}' => out.push_str("14\u{70B9}"),
'\u{3367}' => out.push_str("15\u{70B9}"),
'\u{3368}' => out.push_str("16\u{70B9}"),
'\u{3369}' => out.push_str("17\u{70B9}"),
'\u{336A}' => out.push_str("18\u{70B9}"),
'\u{336B}' => out.push_str("19\u{70B9}"),
'\u{336C}' => out.push_str("20\u{70B9}"),
'\u{336D}' => out.push_str("21\u{70B9}"),
'\u{336E}' => out.push_str("22\u{70B9}"),
'\u{336F}' => out.push_str("23\u{70B9}"),
'\u{3370}' => out.push_str("24\u{70B9}"),
'\u{3371}' => out.push_str("hPa"),
'\u{3372}' => out.push_str("da"),
'\u{3373}' => out.push_str("AU"),
'\u{3374}' => out.push_str("bar"),
'\u{3375}' => out.push_str("oV"),
'\u{3376}' => out.push_str("pc"),
'\u{3377}' => out.push_str("dm"),
'\u{3378}' => out.push_str("dm2"),
'\u{3379}' => out.push_str("dm3"),
'\u{337A}' => out.push_str("IU"),
'\u{337B}' => out.push_str("\u{5E73}\u{6210}"),
'\u{337C}' => out.push_str("\u{662D}\u{548C}"),
'\u{337D}' => out.push_str("\u{5927}\u{6B63}"),
'\u{337E}' => out.push_str("\u{660E}\u{6CBB}"),
'\u{337F}' => out.push_str("\u{682A}\u{5F0F}\u{4F1A}\u{793E}"),
'\u{3380}' => out.push_str("pA"),
'\u{3381}' => out.push_str("nA"),
'\u{3382}' => out.push_str("\u{3BC}A"),
'\u{3383}' => out.push_str("mA"),
'\u{3384}' => out.push_str("kA"),
'\u{3385}' => out.push_str("KB"),
'\u{3386}' => out.push_str("MB"),
'\u{3387}' => out.push_str("GB"),
'\u{3388}' => out.push_str("cal"),
'\u{3389}' => out.push_str("kcal"),
'\u{338A}' => out.push_str("pF"),
'\u{338B}' => out.push_str("nF"),
'\u{338C}' => out.push_str("\u{3BC}F"),
'\u{338D}' => out.push_str("\u{3BC}g"),
'\u{338E}' => out.push_str("mg"),
'\u{338F}' => out.push_str("kg"),
'\u{3390}' => out.push_str("Hz"),
'\u{3391}' => out.push_str("kHz"),
'\u{3392}' => out.push_str("MHz"),
'\u{3393}' => out.push_str("GHz"),
'\u{3394}' => out.push_str("THz"),
'\u{3395}' => out.push_str("\u{3BC}l"),
'\u{3396}' => out.push_str("ml"),
'\u{3397}' => out.push_str("dl"),
'\u{3398}' => out.push_str("kl"),
'\u{3399}' => out.push_str("fm"),
'\u{339A}' => out.push_str("nm"),
'\u{339B}' => out.push_str("\u{3BC}m"),
'\u{339C}' => out.push_str("mm"),
'\u{339D}' => out.push_str("cm"),
'\u{339E}' => out.push_str("km"),
'\u{339F}' => out.push_str("mm2"),
'\u{33A0}' => out.push_str("cm2"),
'\u{33A1}' => out.push_str("m2"),
'\u{33A2}' => out.push_str("km2"),
'\u{33A3}' => out.push_str("mm3"),
'\u{33A4}' => out.push_str("cm3"),
'\u{33A5}' => out.push_str("m3"),
'\u{33A6}' => out.push_str("km3"),
'\u{33A7}' => out.push_str("m\u{2215}s"),
'\u{33A8}' => out.push_str("m\u{2215}s2"),
'\u{33A9}' => out.push_str("Pa"),
'\u{33AA}' => out.push_str("kPa"),
'\u{33AB}' => out.push_str("MPa"),
'\u{33AC}' => out.push_str("GPa"),
'\u{33AD}' => out.push_str("rad"),
'\u{33AE}' => out.push_str("rad\u{2215}s"),
'\u{33AF}' => out.push_str("rad\u{2215}s2"),
'\u{33B0}' => out.push_str("ps"),
'\u{33B1}' => out.push_str("ns"),
'\u{33B2}' => out.push_str("\u{3BC}s"),
'\u{33B3}' => out.push_str("ms"),
'\u{33B4}' => out.push_str("pV"),
'\u{33B5}' => out.push_str("nV"),
'\u{33B6}' => out.push_str("\u{3BC}V"),
'\u{33B7}' => out.push_str("mV"),
'\u{33B8}' => out.push_str("kV"),
'\u{33B9}' => out.push_str("MV"),
'\u{33BA}' => out.push_str("pW"),
'\u{33BB}' => out.push_str("nW"),
'\u{33BC}' => out.push_str("\u{3BC}W"),
'\u{33BD}' => out.push_str("mW"),
'\u{33BE}' => out.push_str("kW"),
'\u{33BF}' => out.push_str("MW"),
'\u{33C0}' => out.push_str("k\u{3A9}"),
'\u{33C1}' => out.push_str("M\u{3A9}"),
'\u{33C2}' => out.push_str("a.m."),
'\u{33C3}' => out.push_str("Bq"),
'\u{33C4}' => out.push_str("cc"),
'\u{33C5}' => out.push_str("cd"),
'\u{33C6}' => out.push_str("C\u{2215}kg"),
'\u{33C7}' => out.push_str("Co."),
'\u{33C8}' => out.push_str("dB"),
'\u{33C9}' => out.push_str("Gy"),
'\u{33CA}' => out.push_str("ha"),
'\u{33CB}' => out.push_str("HP"),
'\u{33CC}' => out.push_str("in"),
'\u{33CD}' => out.push_str("KK"),
'\u{33CE}' => out.push_str("KM"),
'\u{33CF}' => out.push_str("kt"),
'\u{33D0}' => out.push_str("lm"),
'\u{33D1}' => out.push_str("ln"),
'\u{33D2}' => out.push_str("log"),
'\u{33D3}' => out.push_str("lx"),
'\u{33D4}' => out.push_str("mb"),
'\u{33D5}' => out.push_str("mil"),
'\u{33D6}' => out.push_str("mol"),
'\u{33D7}' => out.push_str("PH"),
'\u{33D8}' => out.push_str("p.m."),
'\u{33D9}' => out.push_str("PPM"),
'\u{33DA}' => out.push_str("PR"),
'\u{33DB}' => out.push_str("sr"),
'\u{33DC}' => out.push_str("Sv"),
'\u{33DD}' => out.push_str("Wb"),
'\u{33DE}' => out.push_str("V\u{2215}m"),
'\u{33DF}' => out.push_str("A\u{2215}m"),
'\u{33E0}' => out.push_str("1\u{65E5}"),
'\u{33E1}' => out.push_str("2\u{65E5}"),
'\u{33E2}' => out.push_str("3\u{65E5}"),
'\u{33E3}' => out.push_str("4\u{65E5}"),
'\u{33E4}' => out.push_str("5\u{65E5}"),
'\u{33E5}' => out.push_str("6\u{65E5}"),
'\u{33E6}' => out.push_str("7\u{65E5}"),
'\u{33E7}' => out.push_str("8\u{65E5}"),
'\u{33E8}' => out.push_str("9\u{65E5}"),
'\u{33E9}' => out.push_str("10\u{65E5}"),
'\u{33EA}' => out.push_str("11\u{65E5}"),
'\u{33EB}' => out.push_str("12\u{65E5}"),
'\u{33EC}' => out.push_str("13\u{65E5}"),
'\u{33ED}' => out.push_str("14\u{65E5}"),
'\u{33EE}' => out.push_str("15\u{65E5}"),
'\u{33EF}' => out.push_str("16\u{65E5}"),
'\u{33F0}' => out.push_str("17\u{65E5}"),
'\u{33F1}' => out.push_str("18\u{65E5}"),
'\u{33F2}' => out.push_str("19\u{65E5}"),
'\u{33F3}' => out.push_str("20\u{65E5}"),
'\u{33F4}' => out.push_str("21\u{65E5}"),
'\u{33F5}' => out.push_str("22\u{65E5}"),
'\u{33F6}' => out.push_str("23\u{65E5}"),
'\u{33F7}' => out.push_str("24\u{65E5}"),
'\u{33F8}' => out.push_str("25\u{65E5}"),
'\u{33F9}' => out.push_str("26\u{65E5}"),
'\u{33FA}' => out.push_str("27\u{65E5}"),
'\u{33FB}' => out.push_str("28\u{65E5}"),
'\u{33FC}' => out.push_str("29\u{65E5}"),
'\u{33FD}' => out.push_str("30\u{65E5}"),
'\u{33FE}' => out.push_str("31\u{65E5}"),
'\u{33FF}' => out.push_str("gal"),
'\u{FB00}' => out.push_str("ff"),
'\u{FB01}' => out.push_str("fi"),
'\u{FB02}' => out.push_str("fl"),
'\u{FB03}' => out.push_str("ffi"),
'\u{FB04}' => out.push_str("ffl"),
'\u{FB05}' => out.push_str("st"),
'\u{FB06}' => out.push_str("st"),
'\u{FB13}' => out.push_str("\u{574}\u{576}"),
'\u{FB14}' => out.push_str("\u{574}\u{565}"),
'\u{FB15}' => out.push_str("\u{574}\u{56B}"),
'\u{FB16}' => out.push_str("\u{57E}\u{576}"),
'\u{FB17}' => out.push_str("\u{574}\u{56D}"),
'\u{FB1D}' => out.push_str("\u{5D9}\u{5B4}"),
'\u{FB1F}' => out.push_str("\u{5F2}\u{5B7}"),
'\u{FB2A}' => out.push_str("\u{5E9}\u{5C1}"),
'\u{FB2B}' => out.push_str("\u{5E9}\u{5C2}"),
'\u{FB2C}' => out.push_str("\u{5E9}\u{5BC}\u{5C1}"),
'\u{FB2D}' => out.push_str("\u{5E9}\u{5BC}\u{5C2}"),
'\u{FB2E}' => out.push_str("\u{5D0}\u{5B7}"),
'\u{FB2F}' => out.push_str("\u{5D0}\u{5B8}"),
'\u{FB30}' => out.push_str("\u{5D0}\u{5BC}"),
'\u{FB31}' => out.push_str("\u{5D1}\u{5BC}"),
'\u{FB32}' => out.push_str("\u{5D2}\u{5BC}"),
'\u{FB33}' => out.push_str("\u{5D3}\u{5BC}"),
'\u{FB34}' => out.push_str("\u{5D4}\u{5BC}"),
'\u{FB35}' => out.push_str("\u{5D5}\u{5BC}"),
'\u{FB36}' => out.push_str("\u{5D6}\u{5BC}"),
'\u{FB38}' => out.push_str("\u{5D8}\u{5BC}"),
'\u{FB39}' => out.push_str("\u{5D9}\u{5BC}"),
'\u{FB3A}' => out.push_str("\u{5DA}\u{5BC}"),
'\u{FB3B}' => out.push_str("\u{5DB}\u{5BC}"),
'\u{FB3C}' => out.push_str("\u{5DC}\u{5BC}"),
'\u{FB3E}' => out.push_str("\u{5DE}\u{5BC}"),
'\u{FB40}' => out.push_str("\u{5E0}\u{5BC}"),
'\u{FB41}' => out.push_str("\u{5E1}\u{5BC}"),
'\u{FB43}' => out.push_str("\u{5E3}\u{5BC}"),
'\u{FB44}' => out.push_str("\u{5E4}\u{5BC}"),
'\u{FB46}' => out.push_str("\u{5E6}\u{5BC}"),
'\u{FB47}' => out.push_str("\u{5E7}\u{5BC}"),
'\u{FB48}' => out.push_str("\u{5E8}\u{5BC}"),
'\u{FB49}' => out.push_str("\u{5E9}\u{5BC}"),
'\u{FB4A}' => out.push_str("\u{5EA}\u{5BC}"),
'\u{FB4B}' => out.push_str("\u{5D5}\u{5B9}"),
'\u{FB4C}' => out.push_str("\u{5D1}\u{5BF}"),
'\u{FB4D}' => out.push_str("\u{5DB}\u{5BF}"),
'\u{FB4E}' => out.push_str("\u{5E4}\u{5BF}"),
'\u{FB4F}' => out.push_str("\u{5D0}\u{5DC}"),
'\u{FBDD}' => out.push_str("\u{6C7}\u{674}"),
'\u{FBEA}' => out.push_str("\u{626}\u{627}"),
'\u{FBEB}' => out.push_str("\u{626}\u{627}"),
'\u{FBEC}' => out.push_str("\u{626}\u{6D5}"),
'\u{FBED}' => out.push_str("\u{626}\u{6D5}"),
'\u{FBEE}' => out.push_str("\u{626}\u{648}"),
'\u{FBEF}' => out.push_str("\u{626}\u{648}"),
'\u{FBF0}' => out.push_str("\u{626}\u{6C7}"),
'\u{FBF1}' => out.push_str("\u{626}\u{6C7}"),
'\u{FBF2}' => out.push_str("\u{626}\u{6C6}"),
'\u{FBF3}' => out.push_str("\u{626}\u{6C6}"),
'\u{FBF4}' => out.push_str("\u{626}\u{6C8}"),
'\u{FBF5}' => out.push_str("\u{626}\u{6C8}"),
'\u{FBF6}' => out.push_str("\u{626}\u{6D0}"),
'\u{FBF7}' => out.push_str("\u{626}\u{6D0}"),
'\u{FBF8}' => out.push_str("\u{626}\u{6D0}"),
'\u{FBF9}' => out.push_str("\u{626}\u{649}"),
'\u{FBFA}' => out.push_str("\u{626}\u{649}"),
'\u{FBFB}' => out.push_str("\u{626}\u{649}"),
'\u{FC00}' => out.push_str("\u{626}\u{62C}"),
'\u{FC01}' => out.push_str("\u{626}\u{62D}"),
'\u{FC02}' => out.push_str("\u{626}\u{645}"),
'\u{FC03}' => out.push_str("\u{626}\u{649}"),
'\u{FC04}' => out.push_str("\u{626}\u{64A}"),
'\u{FC05}' => out.push_str("\u{628}\u{62C}"),
'\u{FC06}' => out.push_str("\u{628}\u{62D}"),
'\u{FC07}' => out.push_str("\u{628}\u{62E}"),
'\u{FC08}' => out.push_str("\u{628}\u{645}"),
'\u{FC09}' => out.push_str("\u{628}\u{649}"),
'\u{FC0A}' => out.push_str("\u{628}\u{64A}"),
'\u{FC0B}' => out.push_str("\u{62A}\u{62C}"),
'\u{FC0C}' => out.push_str("\u{62A}\u{62D}"),
'\u{FC0D}' => out.push_str("\u{62A}\u{62E}"),
'\u{FC0E}' => out.push_str("\u{62A}\u{645}"),
'\u{FC0F}' => out.push_str("\u{62A}\u{649}"),
'\u{FC10}' => out.push_str("\u{62A}\u{64A}"),
'\u{FC11}' => out.push_str("\u{62B}\u{62C}"),
'\u{FC12}' => out.push_str("\u{62B}\u{645}"),
'\u{FC13}' => out.push_str("\u{62B}\u{649}"),
'\u{FC14}' => out.push_str("\u{62B}\u{64A}"),
'\u{FC15}' => out.push_str("\u{62C}\u{62D}"),
'\u{FC16}' => out.push_str("\u{62C}\u{645}"),
'\u{FC17}' => out.push_str("\u{62D}\u{62C}"),
'\u{FC18}' => out.push_str("\u{62D}\u{645}"),
'\u{FC19}' => out.push_str("\u{62E}\u{62C}"),
'\u{FC1A}' => out.push_str("\u{62E}\u{62D}"),
'\u{FC1B}' => out.push_str("\u{62E}\u{645}"),
'\u{FC1C}' => out.push_str("\u{633}\u{62C}"),
'\u{FC1D}' => out.push_str("\u{633}\u{62D}"),
'\u{FC1E}' => out.push_str("\u{633}\u{62E}"),
'\u{FC1F}' => out.push_str("\u{633}\u{645}"),
'\u{FC20}' => out.push_str("\u{635}\u{62D}"),
'\u{FC21}' => out.push_str("\u{635}\u{645}"),
'\u{FC22}' => out.push_str("\u{636}\u{62C}"),
'\u{FC23}' => out.push_str("\u{636}\u{62D}"),
'\u{FC24}' => out.push_str("\u{636}\u{62E}"),
'\u{FC25}' => out.push_str("\u{636}\u{645}"),
'\u{FC26}' => out.push_str("\u{637}\u{62D}"),
'\u{FC27}' => out.push_str("\u{637}\u{645}"),
'\u{FC28}' => out.push_str("\u{638}\u{645}"),
'\u{FC29}' => out.push_str("\u{639}\u{62C}"),
'\u{FC2A}' => out.push_str("\u{639}\u{645}"),
'\u{FC2B}' => out.push_str("\u{63A}\u{62C}"),
'\u{FC2C}' => out.push_str("\u{63A}\u{645}"),
'\u{FC2D}' => out.push_str("\u{641}\u{62C}"),
'\u{FC2E}' => out.push_str("\u{641}\u{62D}"),
'\u{FC2F}' => out.push_str("\u{641}\u{62E}"),
'\u{FC30}' => out.push_str("\u{641}\u{645}"),
'\u{FC31}' => out.push_str("\u{641}\u{649}"),
'\u{FC32}' => out.push_str("\u{641}\u{64A}"),
'\u{FC33}' => out.push_str("\u{642}\u{62D}"),
'\u{FC34}' => out.push_str("\u{642}\u{645}"),
'\u{FC35}' => out.push_str("\u{642}\u{649}"),
'\u{FC36}' => out.push_str("\u{642}\u{64A}"),
'\u{FC37}' => out.push_str("\u{643}\u{627}"),
'\u{FC38}' => out.push_str("\u{643}\u{62C}"),
'\u{FC39}' => out.push_str("\u{643}\u{62D}"),
'\u{FC3A}' => out.push_str("\u{643}\u{62E}"),
'\u{FC3B}' => out.push_str("\u{643}\u{644}"),
'\u{FC3C}' => out.push_str("\u{643}\u{645}"),
'\u{FC3D}' => out.push_str("\u{643}\u{649}"),
'\u{FC3E}' => out.push_str("\u{643}\u{64A}"),
'\u{FC3F}' => out.push_str("\u{644}\u{62C}"),
'\u{FC40}' => out.push_str("\u{644}\u{62D}"),
'\u{FC41}' => out.push_str("\u{644}\u{62E}"),
'\u{FC42}' => out.push_str("\u{644}\u{645}"),
'\u{FC43}' => out.push_str("\u{644}\u{649}"),
'\u{FC44}' => out.push_str("\u{644}\u{64A}"),
'\u{FC45}' => out.push_str("\u{645}\u{62C}"),
'\u{FC46}' => out.push_str("\u{645}\u{62D}"),
'\u{FC47}' => out.push_str("\u{645}\u{62E}"),
'\u{FC48}' => out.push_str("\u{645}\u{645}"),
'\u{FC49}' => out.push_str("\u{645}\u{649}"),
'\u{FC4A}' => out.push_str("\u{645}\u{64A}"),
'\u{FC4B}' => out.push_str("\u{646}\u{62C}"),
'\u{FC4C}' => out.push_str("\u{646}\u{62D}"),
'\u{FC4D}' => out.push_str("\u{646}\u{62E}"),
'\u{FC4E}' => out.push_str("\u{646}\u{645}"),
'\u{FC4F}' => out.push_str("\u{646}\u{649}"),
'\u{FC50}' => out.push_str("\u{646}\u{64A}"),
'\u{FC51}' => out.push_str("\u{647}\u{62C}"),
'\u{FC52}' => out.push_str("\u{647}\u{645}"),
'\u{FC53}' => out.push_str("\u{647}\u{649}"),
'\u{FC54}' => out.push_str("\u{647}\u{64A}"),
'\u{FC55}' => out.push_str("\u{64A}\u{62C}"),
'\u{FC56}' => out.push_str("\u{64A}\u{62D}"),
'\u{FC57}' => out.push_str("\u{64A}\u{62E}"),
'\u{FC58}' => out.push_str("\u{64A}\u{645}"),
'\u{FC59}' => out.push_str("\u{64A}\u{649}"),
'\u{FC5A}' => out.push_str("\u{64A}\u{64A}"),
'\u{FC5B}' => out.push_str("\u{630}\u{670}"),
'\u{FC5C}' => out.push_str("\u{631}\u{670}"),
'\u{FC5D}' => out.push_str("\u{649}\u{670}"),
'\u{FC5E}' => out.push_str(" \u{64C}\u{651}"),
'\u{FC5F}' => out.push_str(" \u{64D}\u{651}"),
'\u{FC60}' => out.push_str(" \u{64E}\u{651}"),
'\u{FC61}' => out.push_str(" \u{64F}\u{651}"),
'\u{FC62}' => out.push_str(" \u{650}\u{651}"),
'\u{FC63}' => out.push_str(" \u{651}\u{670}"),
'\u{FC64}' => out.push_str("\u{626}\u{631}"),
'\u{FC65}' => out.push_str("\u{626}\u{632}"),
'\u{FC66}' => out.push_str("\u{626}\u{645}"),
'\u{FC67}' => out.push_str("\u{626}\u{646}"),
'\u{FC68}' => out.push_str("\u{626}\u{649}"),
'\u{FC69}' => out.push_str("\u{626}\u{64A}"),
'\u{FC6A}' => out.push_str("\u{628}\u{631}"),
'\u{FC6B}' => out.push_str("\u{628}\u{632}"),
'\u{FC6C}' => out.push_str("\u{628}\u{645}"),
'\u{FC6D}' => out.push_str("\u{628}\u{646}"),
'\u{FC6E}' => out.push_str("\u{628}\u{649}"),
'\u{FC6F}' => out.push_str("\u{628}\u{64A}"),
'\u{FC70}' => out.push_str("\u{62A}\u{631}"),
'\u{FC71}' => out.push_str("\u{62A}\u{632}"),
'\u{FC72}' => out.push_str("\u{62A}\u{645}"),
'\u{FC73}' => out.push_str("\u{62A}\u{646}"),
'\u{FC74}' => out.push_str("\u{62A}\u{649}"),
'\u{FC75}' => out.push_str("\u{62A}\u{64A}"),
'\u{FC76}' => out.push_str("\u{62B}\u{631}"),
'\u{FC77}' => out.push_str("\u{62B}\u{632}"),
'\u{FC78}' => out.push_str("\u{62B}\u{645}"),
'\u{FC79}' => out.push_str("\u{62B}\u{646}"),
'\u{FC7A}' => out.push_str("\u{62B}\u{649}"),
'\u{FC7B}' => out.push_str("\u{62B}\u{64A}"),
'\u{FC7C}' => out.push_str("\u{641}\u{649}"),
'\u{FC7D}' => out.push_str("\u{641}\u{64A}"),
'\u{FC7E}' => out.push_str("\u{642}\u{649}"),
'\u{FC7F}' => out.push_str("\u{642}\u{64A}"),
'\u{FC80}' => out.push_str("\u{643}\u{627}"),
'\u{FC81}' => out.push_str("\u{643}\u{644}"),
'\u{FC82}' => out.push_str("\u{643}\u{645}"),
'\u{FC83}' => out.push_str("\u{643}\u{649}"),
'\u{FC84}' => out.push_str("\u{643}\u{64A}"),
'\u{FC85}' => out.push_str("\u{644}\u{645}"),
'\u{FC86}' => out.push_str("\u{644}\u{649}"),
'\u{FC87}' => out.push_str("\u{644}\u{64A}"),
'\u{FC88}' => out.push_str("\u{645}\u{627}"),
'\u{FC89}' => out.push_str("\u{645}\u{645}"),
'\u{FC8A}' => out.push_str("\u{646}\u{631}"),
'\u{FC8B}' => out.push_str("\u{646}\u{632}"),
'\u{FC8C}' => out.push_str("\u{646}\u{645}"),
'\u{FC8D}' => out.push_str("\u{646}\u{646}"),
'\u{FC8E}' => out.push_str("\u{646}\u{649}"),
'\u{FC8F}' => out.push_str("\u{646}\u{64A}"),
'\u{FC90}' => out.push_str("\u{649}\u{670}"),
'\u{FC91}' => out.push_str("\u{64A}\u{631}"),
'\u{FC92}' => out.push_str("\u{64A}\u{632}"),
'\u{FC93}' => out.push_str("\u{64A}\u{645}"),
'\u{FC94}' => out.push_str("\u{64A}\u{646}"),
'\u{FC95}' => out.push_str("\u{64A}\u{649}"),
'\u{FC96}' => out.push_str("\u{64A}\u{64A}"),
'\u{FC97}' => out.push_str("\u{626}\u{62C}"),
'\u{FC98}' => out.push_str("\u{626}\u{62D}"),
'\u{FC99}' => out.push_str("\u{626}\u{62E}"),
'\u{FC9A}' => out.push_str("\u{626}\u{645}"),
'\u{FC9B}' => out.push_str("\u{626}\u{647}"),
'\u{FC9C}' => out.push_str("\u{628}\u{62C}"),
'\u{FC9D}' => out.push_str("\u{628}\u{62D}"),
'\u{FC9E}' => out.push_str("\u{628}\u{62E}"),
'\u{FC9F}' => out.push_str("\u{628}\u{645}"),
'\u{FCA0}' => out.push_str("\u{628}\u{647}"),
'\u{FCA1}' => out.push_str("\u{62A}\u{62C}"),
'\u{FCA2}' => out.push_str("\u{62A}\u{62D}"),
'\u{FCA3}' => out.push_str("\u{62A}\u{62E}"),
'\u{FCA4}' => out.push_str("\u{62A}\u{645}"),
'\u{FCA5}' => out.push_str("\u{62A}\u{647}"),
'\u{FCA6}' => out.push_str("\u{62B}\u{645}"),
'\u{FCA7}' => out.push_str("\u{62C}\u{62D}"),
'\u{FCA8}' => out.push_str("\u{62C}\u{645}"),
'\u{FCA9}' => out.push_str("\u{62D}\u{62C}"),
'\u{FCAA}' => out.push_str("\u{62D}\u{645}"),
'\u{FCAB}' => out.push_str("\u{62E}\u{62C}"),
'\u{FCAC}' => out.push_str("\u{62E}\u{645}"),
'\u{FCAD}' => out.push_str("\u{633}\u{62C}"),
'\u{FCAE}' => out.push_str("\u{633}\u{62D}"),
'\u{FCAF}' => out.push_str("\u{633}\u{62E}"),
'\u{FCB0}' => out.push_str("\u{633}\u{645}"),
'\u{FCB1}' => out.push_str("\u{635}\u{62D}"),
'\u{FCB2}' => out.push_str("\u{635}\u{62E}"),
'\u{FCB3}' => out.push_str("\u{635}\u{645}"),
'\u{FCB4}' => out.push_str("\u{636}\u{62C}"),
'\u{FCB5}' => out.push_str("\u{636}\u{62D}"),
'\u{FCB6}' => out.push_str("\u{636}\u{62E}"),
'\u{FCB7}' => out.push_str("\u{636}\u{645}"),
'\u{FCB8}' => out.push_str("\u{637}\u{62D}"),
'\u{FCB9}' => out.push_str("\u{638}\u{645}"),
'\u{FCBA}' => out.push_str("\u{639}\u{62C}"),
'\u{FCBB}' => out.push_str("\u{639}\u{645}"),
'\u{FCBC}' => out.push_str("\u{63A}\u{62C}"),
'\u{FCBD}' => out.push_str("\u{63A}\u{645}"),
'\u{FCBE}' => out.push_str("\u{641}\u{62C}"),
'\u{FCBF}' => out.push_str("\u{641}\u{62D}"),
'\u{FCC0}' => out.push_str("\u{641}\u{62E}"),
'\u{FCC1}' => out.push_str("\u{641}\u{645}"),
'\u{FCC2}' => out.push_str("\u{642}\u{62D}"),
'\u{FCC3}' => out.push_str("\u{642}\u{645}"),
'\u{FCC4}' => out.push_str("\u{643}\u{62C}"),
'\u{FCC5}' => out.push_str("\u{643}\u{62D}"),
'\u{FCC6}' => out.push_str("\u{643}\u{62E}"),
'\u{FCC7}' => out.push_str("\u{643}\u{644}"),
'\u{FCC8}' => out.push_str("\u{643}\u{645}"),
'\u{FCC9}' => out.push_str("\u{644}\u{62C}"),
'\u{FCCA}' => out.push_str("\u{644}\u{62D}"),
'\u{FCCB}' => out.push_str("\u{644}\u{62E}"),
'\u{FCCC}' => out.push_str("\u{644}\u{645}"),
'\u{FCCD}' => out.push_str("\u{644}\u{647}"),
'\u{FCCE}' => out.push_str("\u{645}\u{62C}"),
'\u{FCCF}' => out.push_str("\u{645}\u{62D}"),
'\u{FCD0}' => out.push_str("\u{645}\u{62E}"),
'\u{FCD1}' => out.push_str("\u{645}\u{645}"),
'\u{FCD2}' => out.push_str("\u{646}\u{62C}"),
'\u{FCD3}' => out.push_str("\u{646}\u{62D}"),
'\u{FCD4}' => out.push_str("\u{646}\u{62E}"),
'\u{FCD5}' => out.push_str("\u{646}\u{645}"),
'\u{FCD6}' => out.push_str("\u{646}\u{647}"),
'\u{FCD7}' => out.push_str("\u{647}\u{62C}"),
'\u{FCD8}' => out.push_str("\u{647}\u{645}"),
'\u{FCD9}' => out.push_str("\u{647}\u{670}"),
'\u{FCDA}' => out.push_str("\u{64A}\u{62C}"),
'\u{FCDB}' => out.push_str("\u{64A}\u{62D}"),
'\u{FCDC}' => out.push_str("\u{64A}\u{62E}"),
'\u{FCDD}' => out.push_str("\u{64A}\u{645}"),
'\u{FCDE}' => out.push_str("\u{64A}\u{647}"),
'\u{FCDF}' => out.push_str("\u{626}\u{645}"),
'\u{FCE0}' => out.push_str("\u{626}\u{647}"),
'\u{FCE1}' => out.push_str("\u{628}\u{645}"),
'\u{FCE2}' => out.push_str("\u{628}\u{647}"),
'\u{FCE3}' => out.push_str("\u{62A}\u{645}"),
'\u{FCE4}' => out.push_str("\u{62A}\u{647}"),
'\u{FCE5}' => out.push_str("\u{62B}\u{645}"),
'\u{FCE6}' => out.push_str("\u{62B}\u{647}"),
'\u{FCE7}' => out.push_str("\u{633}\u{645}"),
'\u{FCE8}' => out.push_str("\u{633}\u{647}"),
'\u{FCE9}' => out.push_str("\u{634}\u{645}"),
'\u{FCEA}' => out.push_str("\u{634}\u{647}"),
'\u{FCEB}' => out.push_str("\u{643}\u{644}"),
'\u{FCEC}' => out.push_str("\u{643}\u{645}"),
'\u{FCED}' => out.push_str("\u{644}\u{645}"),
'\u{FCEE}' => out.push_str("\u{646}\u{645}"),
'\u{FCEF}' => out.push_str("\u{646}\u{647}"),
'\u{FCF0}' => out.push_str("\u{64A}\u{645}"),
'\u{FCF1}' => out.push_str("\u{64A}\u{647}"),
'\u{FCF2}' => out.push_str("\u{640}\u{64E}\u{651}"),
'\u{FCF3}' => out.push_str("\u{640}\u{64F}\u{651}"),
'\u{FCF4}' => out.push_str("\u{640}\u{650}\u{651}"),
'\u{FCF5}' => out.push_str("\u{637}\u{649}"),
'\u{FCF6}' => out.push_str("\u{637}\u{64A}"),
'\u{FCF7}' => out.push_str("\u{639}\u{649}"),
'\u{FCF8}' => out.push_str("\u{639}\u{64A}"),
'\u{FCF9}' => out.push_str("\u{63A}\u{649}"),
'\u{FCFA}' => out.push_str("\u{63A}\u{64A}"),
'\u{FCFB}' => out.push_str("\u{633}\u{649}"),
'\u{FCFC}' => out.push_str("\u{633}\u{64A}"),
'\u{FCFD}' => out.push_str("\u{634}\u{649}"),
'\u{FCFE}' => out.push_str("\u{634}\u{64A}"),
'\u{FCFF}' => out.push_str("\u{62D}\u{649}"),
'\u{FD00}' => out.push_str("\u{62D}\u{64A}"),
'\u{FD01}' => out.push_str("\u{62C}\u{649}"),
'\u{FD02}' => out.push_str("\u{62C}\u{64A}"),
'\u{FD03}' => out.push_str("\u{62E}\u{649}"),
'\u{FD04}' => out.push_str("\u{62E}\u{64A}"),
'\u{FD05}' => out.push_str("\u{635}\u{649}"),
'\u{FD06}' => out.push_str("\u{635}\u{64A}"),
'\u{FD07}' => out.push_str("\u{636}\u{649}"),
'\u{FD08}' => out.push_str("\u{636}\u{64A}"),
'\u{FD09}' => out.push_str("\u{634}\u{62C}"),
'\u{FD0A}' => out.push_str("\u{634}\u{62D}"),
'\u{FD0B}' => out.push_str("\u{634}\u{62E}"),
'\u{FD0C}' => out.push_str("\u{634}\u{645}"),
'\u{FD0D}' => out.push_str("\u{634}\u{631}"),
'\u{FD0E}' => out.push_str("\u{633}\u{631}"),
'\u{FD0F}' => out.push_str("\u{635}\u{631}"),
'\u{FD10}' => out.push_str("\u{636}\u{631}"),
'\u{FD11}' => out.push_str("\u{637}\u{649}"),
'\u{FD12}' => out.push_str("\u{637}\u{64A}"),
'\u{FD13}' => out.push_str("\u{639}\u{649}"),
'\u{FD14}' => out.push_str("\u{639}\u{64A}"),
'\u{FD15}' => out.push_str("\u{63A}\u{649}"),
'\u{FD16}' => out.push_str("\u{63A}\u{64A}"),
'\u{FD17}' => out.push_str("\u{633}\u{649}"),
'\u{FD18}' => out.push_str("\u{633}\u{64A}"),
'\u{FD19}' => out.push_str("\u{634}\u{649}"),
'\u{FD1A}' => out.push_str("\u{634}\u{64A}"),
'\u{FD1B}' => out.push_str("\u{62D}\u{649}"),
'\u{FD1C}' => out.push_str("\u{62D}\u{64A}"),
'\u{FD1D}' => out.push_str("\u{62C}\u{649}"),
'\u{FD1E}' => out.push_str("\u{62C}\u{64A}"),
'\u{FD1F}' => out.push_str("\u{62E}\u{649}"),
'\u{FD20}' => out.push_str("\u{62E}\u{64A}"),
'\u{FD21}' => out.push_str("\u{635}\u{649}"),
'\u{FD22}' => out.push_str("\u{635}\u{64A}"),
'\u{FD23}' => out.push_str("\u{636}\u{649}"),
'\u{FD24}' => out.push_str("\u{636}\u{64A}"),
'\u{FD25}' => out.push_str("\u{634}\u{62C}"),
'\u{FD26}' => out.push_str("\u{634}\u{62D}"),
'\u{FD27}' => out.push_str("\u{634}\u{62E}"),
'\u{FD28}' => out.push_str("\u{634}\u{645}"),
'\u{FD29}' => out.push_str("\u{634}\u{631}"),
'\u{FD2A}' => out.push_str("\u{633}\u{631}"),
'\u{FD2B}' => out.push_str("\u{635}\u{631}"),
'\u{FD2C}' => out.push_str("\u{636}\u{631}"),
'\u{FD2D}' => out.push_str("\u{634}\u{62C}"),
'\u{FD2E}' => out.push_str("\u{634}\u{62D}"),
'\u{FD2F}' => out.push_str("\u{634}\u{62E}"),
'\u{FD30}' => out.push_str("\u{634}\u{645}"),
'\u{FD31}' => out.push_str("\u{633}\u{647}"),
'\u{FD32}' => out.push_str("\u{634}\u{647}"),
'\u{FD33}' => out.push_str("\u{637}\u{645}"),
'\u{FD34}' => out.push_str("\u{633}\u{62C}"),
'\u{FD35}' => out.push_str("\u{633}\u{62D}"),
'\u{FD36}' => out.push_str("\u{633}\u{62E}"),
'\u{FD37}' => out.push_str("\u{634}\u{62C}"),
'\u{FD38}' => out.push_str("\u{634}\u{62D}"),
'\u{FD39}' => out.push_str("\u{634}\u{62E}"),
'\u{FD3A}' => out.push_str("\u{637}\u{645}"),
'\u{FD3B}' => out.push_str("\u{638}\u{645}"),
'\u{FD3C}' => out.push_str("\u{627}\u{64B}"),
'\u{FD3D}' => out.push_str("\u{627}\u{64B}"),
'\u{FD50}' => out.push_str("\u{62A}\u{62C}\u{645}"),
'\u{FD51}' => out.push_str("\u{62A}\u{62D}\u{62C}"),
'\u{FD52}' => out.push_str("\u{62A}\u{62D}\u{62C}"),
'\u{FD53}' => out.push_str("\u{62A}\u{62D}\u{645}"),
'\u{FD54}' => out.push_str("\u{62A}\u{62E}\u{645}"),
'\u{FD55}' => out.push_str("\u{62A}\u{645}\u{62C}"),
'\u{FD56}' => out.push_str("\u{62A}\u{645}\u{62D}"),
'\u{FD57}' => out.push_str("\u{62A}\u{645}\u{62E}"),
'\u{FD58}' => out.push_str("\u{62C}\u{645}\u{62D}"),
'\u{FD59}' => out.push_str("\u{62C}\u{645}\u{62D}"),
'\u{FD5A}' => out.push_str("\u{62D}\u{645}\u{64A}"),
'\u{FD5B}' => out.push_str("\u{62D}\u{645}\u{649}"),
'\u{FD5C}' => out.push_str("\u{633}\u{62D}\u{62C}"),
'\u{FD5D}' => out.push_str("\u{633}\u{62C}\u{62D}"),
'\u{FD5E}' => out.push_str("\u{633}\u{62C}\u{649}"),
'\u{FD5F}' => out.push_str("\u{633}\u{645}\u{62D}"),
'\u{FD60}' => out.push_str("\u{633}\u{645}\u{62D}"),
'\u{FD61}' => out.push_str("\u{633}\u{645}\u{62C}"),
'\u{FD62}' => out.push_str("\u{633}\u{645}\u{645}"),
'\u{FD63}' => out.push_str("\u{633}\u{645}\u{645}"),
'\u{FD64}' => out.push_str("\u{635}\u{62D}\u{62D}"),
'\u{FD65}' => out.push_str("\u{635}\u{62D}\u{62D}"),
'\u{FD66}' => out.push_str("\u{635}\u{645}\u{645}"),
'\u{FD67}' => out.push_str("\u{634}\u{62D}\u{645}"),
'\u{FD68}' => out.push_str("\u{634}\u{62D}\u{645}"),
'\u{FD69}' => out.push_str("\u{634}\u{62C}\u{64A}"),
'\u{FD6A}' => out.push_str("\u{634}\u{645}\u{62E}"),
'\u{FD6B}' => out.push_str("\u{634}\u{645}\u{62E}"),
'\u{FD6C}' => out.push_str("\u{634}\u{645}\u{645}"),
'\u{FD6D}' => out.push_str("\u{634}\u{645}\u{645}"),
'\u{FD6E}' => out.push_str("\u{636}\u{62D}\u{649}"),
'\u{FD6F}' => out.push_str("\u{636}\u{62E}\u{645}"),
'\u{FD70}' => out.push_str("\u{636}\u{62E}\u{645}"),
'\u{FD71}' => out.push_str("\u{637}\u{645}\u{62D}"),
'\u{FD72}' => out.push_str("\u{637}\u{645}\u{62D}"),
'\u{FD73}' => out.push_str("\u{637}\u{645}\u{645}"),
'\u{FD74}' => out.push_str("\u{637}\u{645}\u{64A}"),
'\u{FD75}' => out.push_str("\u{639}\u{62C}\u{645}"),
'\u{FD76}' => out.push_str("\u{639}\u{645}\u{645}"),
'\u{FD77}' => out.push_str("\u{639}\u{645}\u{645}"),
'\u{FD78}' => out.push_str("\u{639}\u{645}\u{649}"),
'\u{FD79}' => out.push_str("\u{63A}\u{645}\u{645}"),
'\u{FD7A}' => out.push_str("\u{63A}\u{645}\u{64A}"),
'\u{FD7B}' => out.push_str("\u{63A}\u{645}\u{649}"),
'\u{FD7C}' => out.push_str("\u{641}\u{62E}\u{645}"),
'\u{FD7D}' => out.push_str("\u{641}\u{62E}\u{645}"),
'\u{FD7E}' => out.push_str("\u{642}\u{645}\u{62D}"),
'\u{FD7F}' => out.push_str("\u{642}\u{645}\u{645}"),
'\u{FD80}' => out.push_str("\u{644}\u{62D}\u{645}"),
'\u{FD81}' => out.push_str("\u{644}\u{62D}\u{64A}"),
'\u{FD82}' => out.push_str("\u{644}\u{62D}\u{649}"),
'\u{FD83}' => out.push_str("\u{644}\u{62C}\u{62C}"),
'\u{FD84}' => out.push_str("\u{644}\u{62C}\u{62C}"),
'\u{FD85}' => out.push_str("\u{644}\u{62E}\u{645}"),
'\u{FD86}' => out.push_str("\u{644}\u{62E}\u{645}"),
'\u{FD87}' => out.push_str("\u{644}\u{645}\u{62D}"),
'\u{FD88}' => out.push_str("\u{644}\u{645}\u{62D}"),
'\u{FD89}' => out.push_str("\u{645}\u{62D}\u{62C}"),
'\u{FD8A}' => out.push_str("\u{645}\u{62D}\u{645}"),
'\u{FD8B}' => out.push_str("\u{645}\u{62D}\u{64A}"),
'\u{FD8C}' => out.push_str("\u{645}\u{62C}\u{62D}"),
'\u{FD8D}' => out.push_str("\u{645}\u{62C}\u{645}"),
'\u{FD8E}' => out.push_str("\u{645}\u{62E}\u{62C}"),
'\u{FD8F}' => out.push_str("\u{645}\u{62E}\u{645}"),
'\u{FD92}' => out.push_str("\u{645}\u{62C}\u{62E}"),
'\u{FD93}' => out.push_str("\u{647}\u{645}\u{62C}"),
'\u{FD94}' => out.push_str("\u{647}\u{645}\u{645}"),
'\u{FD95}' => out.push_str("\u{646}\u{62D}\u{645}"),
'\u{FD96}' => out.push_str("\u{646}\u{62D}\u{649}"),
'\u{FD97}' => out.push_str("\u{646}\u{62C}\u{645}"),
'\u{FD98}' => out.push_str("\u{646}\u{62C}\u{645}"),
'\u{FD99}' => out.push_str("\u{646}\u{62C}\u{649}"),
'\u{FD9A}' => out.push_str("\u{646}\u{645}\u{64A}"),
'\u{FD9B}' => out.push_str("\u{646}\u{645}\u{649}"),
'\u{FD9C}' => out.push_str("\u{64A}\u{645}\u{645}"),
'\u{FD9D}' => out.push_str("\u{64A}\u{645}\u{645}"),
'\u{FD9E}' => out.push_str("\u{628}\u{62E}\u{64A}"),
'\u{FD9F}' => out.push_str("\u{62A}\u{62C}\u{64A}"),
'\u{FDA0}' => out.push_str("\u{62A}\u{62C}\u{649}"),
'\u{FDA1}' => out.push_str("\u{62A}\u{62E}\u{64A}"),
'\u{FDA2}' => out.push_str("\u{62A}\u{62E}\u{649}"),
'\u{FDA3}' => out.push_str("\u{62A}\u{645}\u{64A}"),
'\u{FDA4}' => out.push_str("\u{62A}\u{645}\u{649}"),
'\u{FDA5}' => out.push_str("\u{62C}\u{645}\u{64A}"),
'\u{FDA6}' => out.push_str("\u{62C}\u{62D}\u{649}"),
'\u{FDA7}' => out.push_str("\u{62C}\u{645}\u{649}"),
'\u{FDA8}' => out.push_str("\u{633}\u{62E}\u{649}"),
'\u{FDA9}' => out.push_str("\u{635}\u{62D}\u{64A}"),
'\u{FDAA}' => out.push_str("\u{634}\u{62D}\u{64A}"),
'\u{FDAB}' => out.push_str("\u{636}\u{62D}\u{64A}"),
'\u{FDAC}' => out.push_str("\u{644}\u{62C}\u{64A}"),
'\u{FDAD}' => out.push_str("\u{644}\u{645}\u{64A}"),
'\u{FDAE}' => out.push_str("\u{64A}\u{62D}\u{64A}"),
'\u{FDAF}' => out.push_str("\u{64A}\u{62C}\u{64A}"),
'\u{FDB0}' => out.push_str("\u{64A}\u{645}\u{64A}"),
'\u{FDB1}' => out.push_str("\u{645}\u{645}\u{64A}"),
'\u{FDB2}' => out.push_str("\u{642}\u{645}\u{64A}"),
'\u{FDB3}' => out.push_str("\u{646}\u{62D}\u{64A}"),
'\u{FDB4}' => out.push_str("\u{642}\u{645}\u{62D}"),
'\u{FDB5}' => out.push_str("\u{644}\u{62D}\u{645}"),
'\u{FDB6}' => out.push_str("\u{639}\u{645}\u{64A}"),
'\u{FDB7}' => out.push_str("\u{643}\u{645}\u{64A}"),
'\u{FDB8}' => out.push_str("\u{646}\u{62C}\u{62D}"),
'\u{FDB9}' => out.push_str("\u{645}\u{62E}\u{64A}"),
'\u{FDBA}' => out.push_str("\u{644}\u{62C}\u{645}"),
'\u{FDBB}' => out.push_str("\u{643}\u{645}\u{645}"),
'\u{FDBC}' => out.push_str("\u{644}\u{62C}\u{645}"),
'\u{FDBD}' => out.push_str("\u{646}\u{62C}\u{62D}"),
'\u{FDBE}' => out.push_str("\u{62C}\u{62D}\u{64A}"),
'\u{FDBF}' => out.push_str("\u{62D}\u{62C}\u{64A}"),
'\u{FDC0}' => out.push_str("\u{645}\u{62C}\u{64A}"),
'\u{FDC1}' => out.push_str("\u{641}\u{645}\u{64A}"),
'\u{FDC2}' => out.push_str("\u{628}\u{62D}\u{64A}"),
'\u{FDC3}' => out.push_str("\u{643}\u{645}\u{645}"),
'\u{FDC4}' => out.push_str("\u{639}\u{62C}\u{645}"),
'\u{FDC5}' => out.push_str("\u{635}\u{645}\u{645}"),
'\u{FDC6}' => out.push_str("\u{633}\u{62E}\u{64A}"),
'\u{FDC7}' => out.push_str("\u{646}\u{62C}\u{64A}"),
'\u{FDF0}' => out.push_str("\u{635}\u{644}\u{6D2}"),
'\u{FDF1}' => out.push_str("\u{642}\u{644}\u{6D2}"),
'\u{FDF2}' => out.push_str("\u{627}\u{644}\u{644}\u{647}"),
'\u{FDF3}' => out.push_str("\u{627}\u{643}\u{628}\u{631}"),
'\u{FDF4}' => out.push_str("\u{645}\u{62D}\u{645}\u{62F}"),
'\u{FDF5}' => out.push_str("\u{635}\u{644}\u{639}\u{645}"),
'\u{FDF6}' => out.push_str("\u{631}\u{633}\u{648}\u{644}"),
'\u{FDF7}' => out.push_str("\u{639}\u{644}\u{64A}\u{647}"),
'\u{FDF8}' => out.push_str("\u{648}\u{633}\u{644}\u{645}"),
'\u{FDF9}' => out.push_str("\u{635}\u{644}\u{649}"),
'\u{FDFA}' => out.push_str("\u{635}\u{644}\u{649} \u{627}\u{644}\u{644}\u{647} \u{639}\u{644}\u{64A}\u{647} \u{648}\u{633}\u{644}\u{645}"),
'\u{FDFB}' => out.push_str("\u{62C}\u{644} \u{62C}\u{644}\u{627}\u{644}\u{647}"),
'\u{FDFC}' => out.push_str("\u{631}\u{6CC}\u{627}\u{644}"),
'\u{FE30}' => out.push_str(".."),
'\u{FE49}' => out.push_str(" \u{305}"),
'\u{FE4A}' => out.push_str(" \u{305}"),
'\u{FE4B}' => out.push_str(" \u{305}"),
'\u{FE4C}' => out.push_str(" \u{305}"),
'\u{FFE3}' => out.push_str(" \u{304}"),
            _ => out.push(ch),
        }
    }
    out.nfc().collect()
}

/// 비슷한 이름을 견줄 때 쓰는 글자: 괄호 속을 빼고 '캡셀·캅셀' → '캡슐',
/// '그람' → '그램', '밀리그램' → 'mg'. 화면에 보여 주는 이름이 아니다.
pub fn match_name(name: &str) -> String {
    let no_paren = PAREN.replace_all(name, "");
    let bare = CAPSULE_SPELLING.replace_all(&no_paren, "캡슐");
    let bare = GRAM_SPELLING.replace_all(&bare, "${1}그램");
    MG_SPELLING.replace_all(&bare, "${1}mg").trim().to_string()
}

/// 한글 한 글자를 자음·모음으로 푼다 (Python `NFD`의 한글 범위 대응).
fn decompose_hangul(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        let code = ch as u32;
        if (0xAC00..=0xD7A3).contains(&code) {
            let s = code - 0xAC00;
            out.push(char::from_u32(0x1100 + s / 588).unwrap_or(ch));
            out.push(char::from_u32(0x1161 + (s % 588) / 28).unwrap_or(ch));
            let t = s % 28;
            if t > 0 {
                out.push(char::from_u32(0x11A7 + t).unwrap_or(ch));
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// 이름을 (자음·모음으로 쪼갠 이름, 제형, 함량 숫자)로 나눈다.
fn letter_parts(name: &str) -> (String, String, Option<String>) {
    let plain: String = match_name(&nfkc_fold(name)).to_lowercase();
    let plain: String = SPACE.replace_all(&plain, "").to_string();
    let plain = CAPSULE_MISREAD.replace_all(&plain, "캡슐").to_string();
    let number = FIRST_NUMBER.find(&plain).map(|m| m.as_str().to_string());
    let stem = plain.split(char::is_numeric).next().unwrap_or("");
    let form = FORM
        .find(stem)
        .map(|m| m.as_str().to_string())
        .unwrap_or_default();
    let stem = if form.is_empty() {
        stem.to_string()
    } else {
        stem[..stem.len() - form.len()].to_string()
    };
    if stem.chars().count() < 3 {
        return (String::new(), String::new(), None);
    }
    (decompose_hangul(&stem), form, number)
}

/// 두 약 이름을 자음·모음으로 쪼개 견준 비슷함(0~1).
/// 제형이나 함량 숫자가 다르면 0 (다른 약).
pub fn letter_similarity(a: &str, b: &str) -> f64 {
    let (x, form_x, num_x) = letter_parts(a);
    let (y, form_y, num_y) = letter_parts(b);
    if x.is_empty()
        || y.is_empty()
        || form_x != form_y
        || (num_x.is_some() && num_y.is_some() && num_x != num_y)
    {
        return 0.0;
    }
    pill_match::similarity(&x, &y)
}

/// 제품명이 읽은 이름에 없던 글자가 끼어든 다른 약인지
/// ('알비스정' → '알비스톨정'). 글자가 바뀐 것('역사던' → '액사딘')이나
/// 앞에 회사 이름이 붙은 것('디아제팜정' → '삼진디아제팜정')은 아니다.
fn bare_stem(name: &str) -> String {
    let plain: String = match_name(&nfkc_fold(name)).to_lowercase();
    let plain: String = SPACE.replace_all(&plain, "").to_string();
    let stem = plain.split(char::is_numeric).next().unwrap_or(&plain);
    FORM.replace_all(stem, "").to_string()
}

/// 제품명이 읽은 이름에 없던 글자가 (첫 글자 뒤에) 끼어든 다른 약인지.
pub fn has_inserted_letters(read: &str, product: &str) -> bool {
    let a = bare_stem(read);
    let b = bare_stem(product);
    let Some(first) = a.chars().next() else {
        return false;
    };
    if b.chars().count() <= a.chars().count() || !b.starts_with(first) {
        return false;
    }
    // `a`의 글자가 순서대로 `b` 안에 들어 있는지 (부분 수열).
    let mut rest = b.chars();
    for ch in a.chars() {
        if !rest.any(|c| c == ch) {
            return false;
        }
    }
    true
}

/// 글자를 자음·모음으로 쪼개 견줘 닮은 제품명, 가장 닮은 것부터.
pub fn closest_by_letters(name: &str, products: &[String], limit: i64) -> Vec<String> {
    let mut scored: Vec<(f64, &String)> = products
        .iter()
        .map(|p| (letter_similarity(name, p), p))
        .collect();
    scored.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| a.1.chars().count().cmp(&b.1.chars().count()))
            .then_with(|| a.1.cmp(b.1))
    });
    scored
        .into_iter()
        .filter(|(s, _)| *s >= LETTER_SIMILARITY)
        .take(limit.max(0) as usize)
        .map(|(_, p)| p.clone())
        .collect()
}

/// 이름마다 약 번호 하나: 제품명이 똑같은 약 먼저, 없으면 괄호·띄어쓰기를 뺀
/// 이름이 같은 약 중 이름이 짧은 것.
pub fn pick_ids(names: &[String], rows: &[(i64, String)]) -> HashMap<String, i64> {
    let mut ordered: Vec<&(i64, String)> = rows.iter().collect();
    ordered.sort_by(|a, b| {
        a.1.chars()
            .count()
            .cmp(&b.1.chars().count())
            .then_with(|| a.0.cmp(&b.0))
    });
    let mut exact: HashMap<&str, i64> = HashMap::new();
    let mut loose: HashMap<String, i64> = HashMap::new();
    for (drug_id, product) in ordered {
        exact.entry(product.as_str()).or_insert(*drug_id);
        loose.entry(compact_name(product)).or_insert(*drug_id);
    }
    let mut found = HashMap::new();
    for n in names {
        if let Some(id) = exact.get(n.as_str()) {
            found.insert(n.clone(), *id);
        } else {
            let bare = compact_name(n);
            if !bare.is_empty()
                && let Some(id) = loose.get(&bare)
            {
                found.insert(n.clone(), *id);
            }
        }
    }
    found
}

/// 파이썬 `round(x, 3)`과 같은 반올림 (딱 절반은 짝수 쪽으로).
fn round3(x: f64) -> f64 {
    let m = x * 1000.0;
    let f = m.floor();
    let d = m - f;
    let r = if d < 0.5 {
        f
    } else if d > 0.5 {
        f + 1.0
    } else if (f as i64) % 2 == 0 {
        f
    } else {
        f + 1.0
    };
    r / 1000.0
}

/// 공공 API에서 받은 약 하나 (DB 저장 전). providers 미포팅이라 여기서 정의한다.
#[derive(Debug, Clone)]
pub struct FetchedDrug {
    pub item_code: String,
    pub product_name: String,
    pub company_name: Option<String>,
    pub image_url: Option<String>,
    pub updated_at: Option<NaiveDate>,
    pub sections: Vec<FetchedSection>,
    pub ingredients: Vec<String>,
    pub efficacy_group: Option<String>,
    pub etc_otc: Option<String>,
    pub narcotic_kind: Option<String>,
    pub permit_status: Option<String>,
}

/// 공공 API에서 받은 설명서 항목 하나.
#[derive(Debug, Clone)]
pub struct FetchedSection {
    pub section_type: String,
    pub body: String,
    pub source: String,
}

/// 임베딩한 청크 하나. `section_index`는 `sections` 목록에서의 위치다.
#[derive(Debug, Clone)]
pub struct ChunkVector {
    pub section_index: usize,
    pub section_type: String,
    pub body: String,
    pub embedding: Vec<f32>,
}

/// 약 목록·상세 조회 인터페이스. Python `DrugsRepository` 그대로다.
pub trait DrugsRepository {
    fn search_drugs(&self, kind: &str, query: &str) -> Vec<DrugSummary>;
    fn get_drug(&self, drug_id: i64) -> Option<DrugDetail>;
    fn get_food_cautions(&self, drug_id: i64) -> Vec<FoodCaution>;
    fn similar_names(&self, kind: &str, name: &str, limit: i64) -> Vec<String>;
    fn names_containing(&self, kind: &str, part: &str, limit: i64) -> Vec<String>;
    fn names_starting(&self, kind: &str, prefix: &str, limit: i64) -> Vec<String>;
    fn names_by_letters(&self, kind: &str, name: &str, limit: i64) -> Vec<String>;
    fn ids_by_names(&self, kind: &str, names: &[String]) -> HashMap<String, i64>;
    fn has_drug(&self, item_code: &str) -> bool;
    fn drug_id(&self, item_code: &str) -> Option<i64>;
    fn has_source(&self, item_code: &str, source: &str) -> bool;
    fn is_up_to_date(&self, item_code: &str, updated_at: Option<NaiveDate>, source: &str) -> bool;
    fn sections_to_store(&self, fetched: FetchedDrug, source: &str) -> FetchedDrug;
    fn save_drug(
        &self,
        kind: &str,
        fetched: FetchedDrug,
        source: &str,
        chunks: Vec<ChunkVector>,
    ) -> i64;
    fn get_combo_taboos(&self, drug_id: i64) -> Option<(Vec<ComboTaboo>, i64, bool)>;
    fn save_combo_taboos(
        &self,
        drug_id: i64,
        items: Vec<ComboTaboo>,
        total_rows: i64,
        truncated: bool,
    );
}

/// mock 저장소. 서버를 다시 시작하면 초기화된다.
#[derive(Debug, Default)]
pub struct InMemoryDrugsRepository {
    inner: Mutex<InMemoryDrugs>,
}

#[derive(Debug, Default)]
struct InMemoryDrugs {
    next_id: i64,
    next_section_id: i64,
    drugs: HashMap<i64, InMemoryDrug>,
    /// 항목 번호 → 임베딩. 항목을 지우면 딸린 청크도 함께 지운다 (SQL과 같다).
    chunks: HashMap<i64, Vec<f32>>,
    combo_fetches: HashMap<i64, (Vec<ComboTaboo>, i64, bool, DateTime<Utc>)>,
}

#[derive(Debug)]
struct InMemoryDrug {
    kind: String,
    product_name: String,
    company_name: Option<String>,
    item_code: Option<String>,
    image_url: Option<String>,
    ingredients: Vec<String>,
    efficacy_group: Option<String>,
    etc_otc: Option<String>,
    permit_status: Option<String>,
    narcotic_kind: Option<String>,
    source: String,
    updated_at: DateTime<Utc>,
    sections: Vec<InMemorySection>,
}

#[derive(Debug)]
struct InMemorySection {
    id: i64,
    section_type: String,
    body: String,
    source: String,
}

impl InMemoryDrugsRepository {
    /// 빈 저장소를 만든다.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(InMemoryDrugs::default()),
        }
    }

    fn summary(id: i64, d: &InMemoryDrug) -> DrugSummary {
        DrugSummary {
            id,
            kind: d.kind.clone(),
            product_name: d.product_name.clone(),
            company_name: d.company_name.clone(),
            item_code: d.item_code.clone(),
            image_url: d.image_url.clone(),
            etc_otc: d.etc_otc.clone(),
            permit_status: d.permit_status.clone(),
            narcotic_kind: d.narcotic_kind.clone(),
            ingredients: d.ingredients.clone(),
            efficacy_group: d.efficacy_group.clone(),
        }
    }

    fn detail(id: i64, d: &InMemoryDrug) -> DrugDetail {
        let mut sections = d.sections.iter().collect::<Vec<_>>();
        sections.sort_by(|a, b| {
            section_order(&a.section_type)
                .cmp(&section_order(&b.section_type))
                .then_with(|| a.id.cmp(&b.id))
        });
        DrugDetail {
            id,
            kind: d.kind.clone(),
            product_name: d.product_name.clone(),
            company_name: d.company_name.clone(),
            item_code: d.item_code.clone(),
            image_url: d.image_url.clone(),
            etc_otc: d.etc_otc.clone(),
            permit_status: d.permit_status.clone(),
            narcotic_kind: d.narcotic_kind.clone(),
            ingredients: d.ingredients.clone(),
            efficacy_group: d.efficacy_group.clone(),
            sections: sections
                .into_iter()
                .map(|s| DrugSection {
                    section_type: s.section_type.clone(),
                    body: s.body.clone(),
                    source: s.source.clone(),
                })
                .collect(),
            source: d.source.clone(),
            updated_at: d.updated_at.date_naive(),
        }
    }
}

/// 항목 순서(효능→사용법→주의사항…)대로. 모르는 항목은 뒤로.
fn section_order(section_type: &str) -> usize {
    SECTION_TYPES
        .iter()
        .position(|s| *s == section_type)
        .unwrap_or(usize::MAX)
}

impl DrugsRepository for InMemoryDrugsRepository {
    fn search_drugs(&self, kind: &str, query: &str) -> Vec<DrugSummary> {
        let inner = self.inner.lock().expect("잠금 오류");
        let q = query.trim().to_lowercase();
        let mut rows: Vec<(i64, &InMemoryDrug)> = inner
            .drugs
            .iter()
            .filter(|(_, d)| {
                d.kind == kind && (q.is_empty() || d.product_name.to_lowercase().contains(&q))
            })
            .map(|(id, d)| (*id, d))
            .collect();
        rows.sort_by(|a, b| a.1.product_name.cmp(&b.1.product_name));
        rows.into_iter()
            .take(LIST_LIMIT as usize)
            .map(|(id, d)| Self::summary(id, d))
            .collect()
    }

    fn get_drug(&self, drug_id: i64) -> Option<DrugDetail> {
        let inner = self.inner.lock().expect("잠금 오류");
        inner.drugs.get(&drug_id).map(|d| Self::detail(drug_id, d))
    }

    fn get_food_cautions(&self, _drug_id: i64) -> Vec<FoodCaution> {
        // 음식 주의 정보는 아직 공공데이터에서 적재하지 않는다.
        vec![]
    }

    fn similar_names(&self, kind: &str, name: &str, limit: i64) -> Vec<String> {
        // 메모리에는 pg_trgm이 없어 자음·모음 비교로 대신한다 (mock용).
        self.names_by_letters(kind, name, limit)
    }

    fn names_containing(&self, kind: &str, part: &str, limit: i64) -> Vec<String> {
        let q = part.trim();
        if q.is_empty() {
            return vec![];
        }
        let inner = self.inner.lock().expect("잠금 오류");
        let mut names: Vec<String> = inner
            .drugs
            .values()
            .filter(|d| d.kind == kind && d.product_name.contains(q))
            .map(|d| d.product_name.clone())
            .collect();
        names.sort_by(|a, b| {
            a.chars()
                .count()
                .cmp(&b.chars().count())
                .then_with(|| a.cmp(b))
        });
        names.dedup();
        names.truncate(limit.max(0) as usize);
        names
    }

    fn names_starting(&self, kind: &str, prefix: &str, limit: i64) -> Vec<String> {
        let q = prefix.trim();
        if q.is_empty() {
            return vec![];
        }
        let inner = self.inner.lock().expect("잠금 오류");
        let mut names: Vec<String> = inner
            .drugs
            .values()
            .filter(|d| d.kind == kind && d.product_name.starts_with(q))
            .map(|d| d.product_name.clone())
            .collect();
        // 덧붙은 글자가 적은 것(괄호 속을 뺀 이름이 짧은 것)부터.
        names.sort_by(|a, b| {
            compact_name(a)
                .chars()
                .count()
                .cmp(&compact_name(b).chars().count())
                .then_with(|| a.chars().count().cmp(&b.chars().count()))
                .then_with(|| a.cmp(b))
        });
        names.dedup();
        names.truncate(limit.max(0) as usize);
        names
    }

    fn names_by_letters(&self, kind: &str, name: &str, limit: i64) -> Vec<String> {
        let inner = self.inner.lock().expect("잠금 오류");
        let products: Vec<String> = inner
            .drugs
            .values()
            .filter(|d| d.kind == kind)
            .map(|d| d.product_name.clone())
            .collect();
        drop(inner);
        closest_by_letters(name, &products, limit)
    }

    fn ids_by_names(&self, kind: &str, names: &[String]) -> HashMap<String, i64> {
        let inner = self.inner.lock().expect("잠금 오류");
        let rows: Vec<(i64, String)> = inner
            .drugs
            .iter()
            .filter(|(_, d)| d.kind == kind)
            .map(|(id, d)| (*id, d.product_name.clone()))
            .collect();
        drop(inner);
        pick_ids(names, &rows)
    }

    fn has_drug(&self, item_code: &str) -> bool {
        let inner = self.inner.lock().expect("잠금 오류");
        inner
            .drugs
            .values()
            .any(|d| d.item_code.as_deref() == Some(item_code))
    }

    fn drug_id(&self, item_code: &str) -> Option<i64> {
        let inner = self.inner.lock().expect("잠금 오류");
        inner
            .drugs
            .iter()
            .find(|(_, d)| d.item_code.as_deref() == Some(item_code))
            .map(|(id, _)| *id)
    }

    fn has_source(&self, item_code: &str, source: &str) -> bool {
        let inner = self.inner.lock().expect("잠금 오류");
        inner.drugs.values().any(|d| {
            d.item_code.as_deref() == Some(item_code)
                && d.sections.iter().any(|s| s.source == source)
        })
    }

    fn is_up_to_date(&self, item_code: &str, updated_at: Option<NaiveDate>, source: &str) -> bool {
        let inner = self.inner.lock().expect("잠금 오류");
        let found = inner
            .drugs
            .values()
            .find(|d| d.item_code.as_deref() == Some(item_code));
        let Some(d) = found else { return false };
        if updated_at.is_some_and(|u| d.updated_at.date_naive() != u) {
            return false;
        }
        // 항목이 아니라 청크가 있어야 최신이다 (SQL의 `COUNT(drug_chunks)`와 같다).
        d.sections
            .iter()
            .any(|s| s.source == source && inner.chunks.contains_key(&s.id))
    }

    fn sections_to_store(&self, fetched: FetchedDrug, source: &str) -> FetchedDrug {
        if source == PRIMARY_SOURCE || source == PERMIT_SOURCE {
            return fetched;
        }
        let inner = self.inner.lock().expect("잠금 오류");
        let covered = inner.drugs.values().any(|d| {
            d.item_code.as_deref() == Some(fetched.item_code.as_str())
                && d.sections
                    .iter()
                    .any(|s| s.source == PRIMARY_SOURCE || s.source == PERMIT_SOURCE)
        });
        drop(inner);
        if !covered {
            return fetched;
        }
        let mut out = fetched;
        out.sections.retain(|s| s.section_type == "주의사항");
        out
    }

    fn save_drug(
        &self,
        kind: &str,
        fetched: FetchedDrug,
        source: &str,
        chunks: Vec<ChunkVector>,
    ) -> i64 {
        let mut inner = self.inner.lock().expect("잠금 오류");
        let found = inner
            .drugs
            .iter()
            .find(|(_, d)| d.item_code.as_deref() == Some(fetched.item_code.as_str()))
            .map(|(id, _)| *id);
        let id = match found {
            Some(id) => id,
            None => {
                inner.next_id += 1;
                let id = inner.next_id;
                inner.drugs.insert(
                    id,
                    InMemoryDrug {
                        kind: kind.to_string(),
                        product_name: String::new(),
                        company_name: None,
                        item_code: Some(fetched.item_code.clone()),
                        image_url: None,
                        ingredients: vec![],
                        efficacy_group: None,
                        etc_otc: None,
                        permit_status: None,
                        narcotic_kind: None,
                        source: source.to_string(),
                        updated_at: Utc::now(),
                        sections: vec![],
                    },
                );
                id
            }
        };
        let is_new = found.is_none();
        // 항목 번호를 미리 받아 둔다 (아래에서 약을 빌리는 동안 카운터를 못 건드려서).
        let mut next_section_id = inner.next_section_id;
        let section_ids: Vec<i64>;
        {
            let d = inner.drugs.get_mut(&id).expect("방금 넣은 약");
            if is_new || source == PRIMARY_SOURCE || d.source == source {
                d.product_name = fetched.product_name.chars().take(300).collect();
                d.company_name = match &fetched.company_name {
                    Some(c) if !c.is_empty() => Some(c.chars().take(200).collect()),
                    _ => None,
                };
                d.source = source.to_string();
                if let Some(u) = fetched.updated_at {
                    d.updated_at = u.and_hms_opt(0, 0, 0).expect("자정").and_utc();
                }
            }
            if let Some(url) = &fetched.image_url {
                d.image_url = Some(url.clone());
            }
            if !fetched.ingredients.is_empty() {
                d.ingredients = fetched.ingredients.clone();
            }
            if let Some(e) = &fetched.efficacy_group {
                d.efficacy_group = Some(e.chars().take(200).collect());
            }
            if let Some(e) = &fetched.etc_otc {
                d.etc_otc = Some(e.chars().take(20).collect());
            }
            if let Some(p) = &fetched.permit_status {
                d.permit_status = Some(p.chars().take(30).collect());
            }
            if let Some(n) = &fetched.narcotic_kind {
                d.narcotic_kind = Some(n.chars().take(20).collect());
            }
            // 항목을 지우면 청크도 함께 지워진다.
            let keep = |s: &InMemorySection| {
                if s.source == source {
                    return false;
                }
                if source == PRIMARY_SOURCE {
                    return s.section_type == "주의사항" && s.source != PERMIT_SOURCE;
                }
                if source == PERMIT_SOURCE {
                    return !(s.source == DUR_SOURCE && s.section_type != "주의사항");
                }
                true
            };
            d.sections.retain(|s| keep(s));
            for s in &fetched.sections {
                next_section_id += 1;
                d.sections.push(InMemorySection {
                    id: next_section_id,
                    section_type: s.section_type.clone(),
                    body: s.body.clone(),
                    source: s.source.clone(),
                });
            }
            section_ids = d.sections.iter().map(|s| s.id).collect();
        }
        inner.next_section_id = next_section_id;
        let base = section_ids.len().saturating_sub(fetched.sections.len());
        // 살아남은 항목의 청크만 남기고, 이번에 받은 청크를 얹는다.
        inner.chunks.retain(|sid, _| section_ids.contains(sid));
        for c in &chunks {
            if let Some(sid) = section_ids.get(base + c.section_index) {
                inner.chunks.insert(*sid, c.embedding.clone());
            }
        }
        id
    }

    fn get_combo_taboos(&self, drug_id: i64) -> Option<(Vec<ComboTaboo>, i64, bool)> {
        let inner = self.inner.lock().expect("잠금 오류");
        let (items, total, truncated, fetched_at) = inner.combo_fetches.get(&drug_id)?;
        if Utc::now() - *fetched_at > chrono::Duration::days(COMBO_TABOO_REFRESH_DAYS) {
            return None;
        }
        Some((items.clone(), *total, *truncated))
    }

    fn save_combo_taboos(
        &self,
        drug_id: i64,
        items: Vec<ComboTaboo>,
        total_rows: i64,
        truncated: bool,
    ) {
        let mut inner = self.inner.lock().expect("잠금 오류");
        inner
            .combo_fetches
            .insert(drug_id, (items, total_rows, truncated, Utc::now()));
    }
}

/// `drugs` 테이블 저장소. `query!`만 쓴다.
pub struct SqlDrugsRepository {
    pool: sqlx::PgPool,
}

impl SqlDrugsRepository {
    /// 연결 풀을 받아 저장소를 만든다.
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    // 행 → 스키마 변환이라 열 개수만큼 인자를 받는다.
    #[allow(clippy::too_many_arguments)]
    fn summary(
        id: i32,
        kind: String,
        product_name: String,
        company_name: Option<String>,
        item_code: Option<String>,
        image_url: Option<String>,
        ingredients: Vec<String>,
        efficacy_group: Option<String>,
        etc_otc: Option<String>,
        permit_status: Option<String>,
        narcotic_kind: Option<String>,
    ) -> DrugSummary {
        DrugSummary {
            id: id as i64,
            kind,
            product_name,
            company_name,
            item_code,
            image_url,
            etc_otc,
            permit_status,
            narcotic_kind,
            ingredients,
            efficacy_group,
        }
    }

    /// 약 목록을 이름 순으로 찾는다. 검색어가 비면 전체다.
    pub async fn search_drugs(
        &self,
        kind: &str,
        query: &str,
    ) -> Result<Vec<DrugSummary>, RepoError> {
        let q = query.trim();
        let rows = sqlx::query!(
            r#"SELECT id AS "id: i32", kind AS "kind: String", product_name AS "product_name: String",
                company_name AS "company_name: String", item_code AS "item_code: String",
                image_url AS "image_url: String", ingredients AS "ingredients: Vec<String>",
                efficacy_group AS "efficacy_group: String", etc_otc AS "etc_otc: String",
                permit_status AS "permit_status: String", narcotic_kind AS "narcotic_kind: String"
                FROM drugs
                WHERE kind = $1 AND ($2 = '' OR product_name ILIKE '%' || $2 || '%')
                ORDER BY product_name LIMIT 300"#,
            kind,
            q
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                Self::summary(
                    r.id,
                    r.kind,
                    r.product_name,
                    r.company_name,
                    r.item_code,
                    r.image_url,
                    r.ingredients,
                    r.efficacy_group,
                    r.etc_otc,
                    r.permit_status,
                    r.narcotic_kind,
                )
            })
            .collect())
    }

    /// 약 상세를 찾는다. 없으면 `Ok(None)`이다.
    pub async fn get_drug(&self, drug_id: i64) -> Result<Option<DrugDetail>, RepoError> {
        let row = sqlx::query!(
            r#"SELECT id AS "id: i32", kind AS "kind: String", product_name AS "product_name: String",
                company_name AS "company_name: String", item_code AS "item_code: String",
                image_url AS "image_url: String", ingredients AS "ingredients: Vec<String>",
                efficacy_group AS "efficacy_group: String", etc_otc AS "etc_otc: String",
                permit_status AS "permit_status: String", narcotic_kind AS "narcotic_kind: String",
                source AS "source: String",
                updated_at AS "updated_at: chrono::DateTime<chrono::Utc>"
                FROM drugs WHERE id = $1"#,
            drug_id as i32
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        let Some(d) = row else { return Ok(None) };
        // 항목 순서(효능→사용법→주의사항…)대로, 같은 항목은 저장 순서대로.
        let sections = sqlx::query!(
            r#"SELECT id AS "id: i32", section_type AS "section_type: String",
                body AS "body: String", source AS "source: String"
                FROM drug_sections WHERE drug_id = $1"#,
            d.id
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        let mut sections = sections.into_iter().collect::<Vec<_>>();
        sections.sort_by(|a, b| {
            section_order(&a.section_type)
                .cmp(&section_order(&b.section_type))
                .then_with(|| a.id.cmp(&b.id))
        });
        let summary = Self::summary(
            d.id,
            d.kind,
            d.product_name,
            d.company_name,
            d.item_code,
            d.image_url,
            d.ingredients,
            d.efficacy_group,
            d.etc_otc,
            d.permit_status,
            d.narcotic_kind,
        );
        Ok(Some(DrugDetail {
            id: summary.id,
            kind: summary.kind,
            product_name: summary.product_name,
            company_name: summary.company_name,
            item_code: summary.item_code,
            image_url: summary.image_url,
            etc_otc: summary.etc_otc,
            permit_status: summary.permit_status,
            narcotic_kind: summary.narcotic_kind,
            ingredients: summary.ingredients,
            efficacy_group: summary.efficacy_group,
            sections: sections
                .into_iter()
                .map(|s| DrugSection {
                    section_type: s.section_type,
                    body: s.body,
                    source: s.source,
                })
                .collect(),
            source: d.source,
            updated_at: d.updated_at.date_naive(),
        }))
    }

    /// 음식 주의 정보를 찾는다. 아직 적재하지 않아 항상 비어 있다.
    pub async fn get_food_cautions(&self, _drug_id: i64) -> Result<Vec<FoodCaution>, RepoError> {
        Ok(vec![])
    }

    /// 제품명이 비슷한 약 이름 (오타 허용, pg_trgm). 가장 비슷한 것부터.
    ///
    /// 글자 전체 비슷함(similarity)이 기준 이상이거나, 읽은 이름이 제품명 앞부분과
    /// 거의 같으면(word_similarity) 찾는다.
    pub async fn similar_names(
        &self,
        kind: &str,
        name: &str,
        limit: i64,
    ) -> Result<Vec<String>, RepoError> {
        let q = match_name(name);
        if q.is_empty() {
            return Ok(vec![]);
        }
        // 괄호 속 성분·수출명은 빼고 견준다. '캡셀/캅셀', '그람/그램',
        // 'mg/밀리그램'은 같은 글자로 본다 (match_name과 같은 뜻).
        let rows = sqlx::query!(
            r#"SELECT product_name AS "product_name: String",
                max(similarity($1, bare))::float8 AS "sim: f64",
                max(word_similarity($1, bare))::float8 AS "word_sim: f64"
                FROM (SELECT product_name,
                    regexp_replace(regexp_replace(regexp_replace(regexp_replace(
                        product_name, '\([^)]*\)', '', 'g'),
                        '캡\s*[술슬셀]|캅\s*셀', '캡슐', 'g'),
                        '([0-9][가-힣\s]{0,5})그람', '\1그램', 'g'),
                        '([0-9])\s*(?:㎎|[mM][gG]|밀리그램)', '\1mg', 'g') AS bare
                    FROM drugs WHERE kind = $2) AS t
                WHERE similarity($1, bare) >= 0.3 OR word_similarity($1, bare) >= 0.6
                GROUP BY product_name
                ORDER BY max(similarity($1, bare)) DESC, max(word_similarity($1, bare)) DESC,
                    length(product_name)
                LIMIT $3"#,
            q,
            kind,
            limit.max(0) * 3
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        // 점수가 같으면 글자를 하나하나 견줘 더 닮은 이름부터.
        let mut scored: Vec<(f64, f64, f64, usize, String)> = rows
            .into_iter()
            .map(|r| {
                let plain = match_name(&r.product_name);
                let ratio = pill_match::similarity(&q, &plain);
                (
                    round3(r.sim.unwrap_or(0.0)),
                    round3(r.word_sim.unwrap_or(0.0)),
                    ratio,
                    plain.chars().count(),
                    r.product_name,
                )
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| b.1.total_cmp(&a.1))
                .then_with(|| b.2.total_cmp(&a.2))
                .then_with(|| a.3.cmp(&b.3))
        });
        Ok(scored
            .into_iter()
            .take(limit.max(0) as usize)
            .map(|(_, _, _, _, name)| name)
            .collect())
    }

    /// 제품명에 글자가 그대로 들어 있는 약 이름 (짧은 이름부터).
    pub async fn names_containing(
        &self,
        kind: &str,
        part: &str,
        limit: i64,
    ) -> Result<Vec<String>, RepoError> {
        let q = part.trim();
        if q.is_empty() {
            return Ok(vec![]);
        }
        // `strpos`는 와일드카드 걱정 없는 `LIKE '%...%'`와 같다.
        let rows = sqlx::query!(
            r#"SELECT product_name AS "product_name: String" FROM drugs
                WHERE kind = $1 AND strpos(product_name, $2) > 0
                GROUP BY product_name
                ORDER BY length(product_name), product_name LIMIT $3"#,
            kind,
            q,
            limit.max(0)
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(rows.into_iter().map(|r| r.product_name).collect())
    }

    /// 제품명이 이 글자로 시작하는 약 이름. 덧붙은 글자가 적은 것부터.
    pub async fn names_starting(
        &self,
        kind: &str,
        prefix: &str,
        limit: i64,
    ) -> Result<Vec<String>, RepoError> {
        let q = prefix.trim();
        if q.is_empty() {
            return Ok(vec![]);
        }
        // 덧붙은 글자가 적은 것(괄호 속을 뺀 이름이 짧은 것)부터 = 가장 비슷한 것부터.
        let rows = sqlx::query!(
            r#"SELECT product_name AS "product_name: String" FROM drugs
                WHERE kind = $1 AND strpos(product_name, $2) = 1
                GROUP BY product_name
                ORDER BY min(length(regexp_replace(product_name, '\([^)]*\)', '', 'g'))),
                    length(product_name), product_name
                LIMIT $3"#,
            kind,
            q,
            limit.max(0)
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(rows.into_iter().map(|r| r.product_name).collect())
    }

    /// 자음·모음으로 쪼개 견줘 닮은 제품명 (제형이 같고 함량 숫자가 다르지 않은 약만).
    pub async fn names_by_letters(
        &self,
        kind: &str,
        name: &str,
        limit: i64,
    ) -> Result<Vec<String>, RepoError> {
        // 자음·모음 비교는 코드가 한다. 후보는 제품명만 distinct로 받는다.
        let rows = sqlx::query!(
            r#"SELECT DISTINCT product_name AS "product_name: String"
                FROM drugs WHERE kind = $1"#,
            kind
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        let products: Vec<String> = rows.into_iter().map(|r| r.product_name).collect();
        Ok(closest_by_letters(name, &products, limit))
    }

    /// 약 이름 → 약 번호. 제품명이 똑같거나 괄호·띄어쓰기를 뺀 이름이 같은 약만.
    pub async fn ids_by_names(
        &self,
        kind: &str,
        names: &[String],
    ) -> Result<HashMap<String, i64>, RepoError> {
        let mut keys: Vec<String> = names
            .iter()
            .map(|n| compact_name(n))
            .filter(|k| !k.is_empty())
            .collect();
        keys.sort();
        keys.dedup();
        if keys.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query!(
            r#"SELECT id AS "id: i32", product_name AS "product_name: String" FROM drugs
                WHERE kind = $1
                    AND regexp_replace(regexp_replace(product_name, '\([^)]*\)', '', 'g'), '\s+', '', 'g') = ANY($2)"#,
            kind,
            keys.as_slice()
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        let rows: Vec<(i64, String)> = rows
            .into_iter()
            .map(|r| (r.id as i64, r.product_name))
            .collect();
        Ok(pick_ids(names, &rows))
    }

    /// 품목 코드로 약이 있는지.
    pub async fn has_drug(&self, item_code: &str) -> Result<bool, RepoError> {
        let row = sqlx::query!(
            r#"SELECT EXISTS(SELECT 1 FROM drugs WHERE item_code = $1) AS "exists!: bool""#,
            item_code
        )
        .fetch_one(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(row.exists)
    }

    /// 품목 코드로 DB id. 없으면 `Ok(None)`이다.
    pub async fn drug_id(&self, item_code: &str) -> Result<Option<i64>, RepoError> {
        let row = sqlx::query!(
            r#"SELECT id AS "id: i32" FROM drugs WHERE item_code = $1"#,
            item_code
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(row.map(|r| r.id as i64))
    }

    /// 품목기준코드로 찾은 약의 빈 성분을 채운다. 그 약이 아직 없으면 `Ok(false)`.
    /// Python `SqlDrugsRepository.set_ingredients_by_code`와 같다.
    pub async fn set_ingredients_by_code(
        &self,
        item_code: &str,
        names: &[String],
    ) -> Result<bool, RepoError> {
        let row = sqlx::query!(
            r#"SELECT id AS "id: i32", ingredients AS "ingredients: Vec<String>"
                FROM drugs WHERE item_code = $1"#,
            item_code
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        let Some(drug) = row else {
            return Ok(false);
        };
        if !drug.ingredients.is_empty() || names.is_empty() {
            return Ok(true);
        }
        // Python `[name[:200] for name in names]` 자리 (글자 단위 자르기).
        let cut: Vec<String> = names
            .iter()
            .map(|n| n.chars().take(200).collect())
            .collect();
        sqlx::query!(
            r#"UPDATE drugs SET ingredients = $2 WHERE id = $1"#,
            drug.id,
            &cut as &[String]
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(true)
    }

    /// 이 약에 이 출처의 항목이 이미 저장돼 있는지.
    pub async fn has_source(&self, item_code: &str, source: &str) -> Result<bool, RepoError> {
        let row = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!: i64" FROM drug_sections
                JOIN drugs ON drugs.id = drug_sections.drug_id
                WHERE drugs.item_code = $1 AND drug_sections.source = $2"#,
            item_code,
            source
        )
        .fetch_one(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(row.count > 0)
    }

    /// 이 출처의 항목·청크가 이미 저장돼 있으면 true (다시 임베딩하지 않음).
    pub async fn is_up_to_date(
        &self,
        item_code: &str,
        updated_at: Option<NaiveDate>,
        source: &str,
    ) -> Result<bool, RepoError> {
        let drug = sqlx::query!(
            r#"SELECT id AS "id: i32",
                updated_at AS "updated_at: chrono::DateTime<chrono::Utc>"
                FROM drugs WHERE item_code = $1"#,
            item_code
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        let Some(d) = drug else { return Ok(false) };
        if updated_at.is_some_and(|u| d.updated_at.date_naive() != u) {
            return Ok(false);
        }
        let row = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!: i64" FROM drug_chunks
                JOIN drug_sections ON drug_sections.id = drug_chunks.section_id
                WHERE drug_sections.drug_id = $1 AND drug_sections.source = $2"#,
            d.id,
            source
        )
        .fetch_one(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(row.count > 0)
    }

    /// 보조 출처(DUR)는 설명서가 이미 있는 약이면 '주의사항'만 남긴다. 임베딩 전에 부른다.
    pub async fn sections_to_store(
        &self,
        fetched: FetchedDrug,
        source: &str,
    ) -> Result<FetchedDrug, RepoError> {
        if source == PRIMARY_SOURCE || source == PERMIT_SOURCE {
            return Ok(fetched);
        }
        let drug = sqlx::query!(
            r#"SELECT id AS "id: i32" FROM drugs WHERE item_code = $1"#,
            fetched.item_code
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        let Some(d) = drug else { return Ok(fetched) };
        let row = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!: i64" FROM drug_sections
                WHERE drug_id = $1 AND (source = $2 OR source = $3)"#,
            d.id,
            PRIMARY_SOURCE,
            PERMIT_SOURCE
        )
        .fetch_one(&self.pool)
        .await
        .map_err(RepoError::from)?;
        if row.count == 0 {
            return Ok(fetched);
        }
        let mut out = fetched;
        out.sections.retain(|s| s.section_type == "주의사항");
        Ok(out)
    }

    /// 약 하나를 저장(있으면 갱신)한다. 같은 출처의 항목·청크는 지우고 새로 넣는다.
    pub async fn save_drug(
        &self,
        kind: &str,
        fetched: FetchedDrug,
        source: &str,
        chunks: Vec<ChunkVector>,
    ) -> Result<i64, RepoError> {
        let existing = sqlx::query!(
            r#"SELECT id AS "id: i32", product_name AS "product_name: String",
                source AS "source: String" FROM drugs WHERE item_code = $1"#,
            fetched.item_code
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        let stamp = fetched
            .updated_at
            .and_then(|u| u.and_hms_opt(0, 0, 0))
            .map(|n| n.and_utc());
        let id: i32 = match &existing {
            Some(d) => d.id,
            None => {
                sqlx::query!(
                    r#"INSERT INTO drugs (kind, product_name, company_name, item_code, image_url,
                        ingredients, efficacy_group, etc_otc, permit_status, narcotic_kind, source, updated_at)
                    VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, COALESCE($12, now()))
                    RETURNING id AS "id: i32""#,
                    kind,
                    &fetched.product_name.chars().take(300).collect::<String>(),
                    fetched.company_name.as_deref().and_then(|c| if c.is_empty() {
                        None
                    } else {
                        Some(c.chars().take(200).collect::<String>())
                    }),
                    &fetched.item_code,
                    fetched.image_url.as_deref(),
                    fetched.ingredients.as_slice(),
                    fetched.efficacy_group.as_deref(),
                    fetched.etc_otc.as_deref(),
                    fetched.permit_status.as_deref(),
                    fetched.narcotic_kind.as_deref(),
                    source,
                    stamp
                )
                .fetch_one(&self.pool)
                .await
                .map_err(RepoError::from)?
                .id
            }
        };
        let is_new = existing.is_none();
        let same_source = existing.as_ref().is_some_and(|d| d.source == source);
        if is_new || source == PRIMARY_SOURCE || same_source {
            // TX: 아래 항목·청크 삭제·삽입과 한 트랜잭션.
            let product_name: String = fetched.product_name.chars().take(300).collect();
            let company_name: Option<String> = match &fetched.company_name {
                Some(c) if !c.is_empty() => Some(c.chars().take(200).collect()),
                _ => None,
            };
            sqlx::query!(
                r#"UPDATE drugs SET product_name = $2, company_name = $3, source = $4,
                    updated_at = COALESCE($5, updated_at) WHERE id = $1"#,
                id,
                product_name,
                company_name,
                source,
                stamp
            )
            .execute(&self.pool)
            .await
            .map_err(RepoError::from)?;
        }
        if let Some(url) = &fetched.image_url {
            sqlx::query!(r#"UPDATE drugs SET image_url = $2 WHERE id = $1"#, id, url)
                .execute(&self.pool)
                .await
                .map_err(RepoError::from)?;
        }
        if !fetched.ingredients.is_empty() {
            sqlx::query!(
                r#"UPDATE drugs SET ingredients = $2 WHERE id = $1"#,
                id,
                fetched.ingredients.as_slice()
            )
            .execute(&self.pool)
            .await
            .map_err(RepoError::from)?;
        }
        if let Some(e) = &fetched.efficacy_group {
            let efficacy_group: String = e.chars().take(200).collect();
            sqlx::query!(
                r#"UPDATE drugs SET efficacy_group = $2 WHERE id = $1"#,
                id,
                efficacy_group
            )
            .execute(&self.pool)
            .await
            .map_err(RepoError::from)?;
        }
        if let Some(e) = &fetched.etc_otc {
            let etc_otc: String = e.chars().take(20).collect();
            sqlx::query!(
                r#"UPDATE drugs SET etc_otc = $2 WHERE id = $1"#,
                id,
                etc_otc
            )
            .execute(&self.pool)
            .await
            .map_err(RepoError::from)?;
        }
        if let Some(p) = &fetched.permit_status {
            let permit_status: String = p.chars().take(30).collect();
            sqlx::query!(
                r#"UPDATE drugs SET permit_status = $2 WHERE id = $1"#,
                id,
                permit_status
            )
            .execute(&self.pool)
            .await
            .map_err(RepoError::from)?;
        }
        if let Some(n) = &fetched.narcotic_kind {
            let narcotic_kind: String = n.chars().take(20).collect();
            sqlx::query!(
                r#"UPDATE drugs SET narcotic_kind = $2 WHERE id = $1"#,
                id,
                narcotic_kind
            )
            .execute(&self.pool)
            .await
            .map_err(RepoError::from)?;
        }
        // 항목을 지우면 청크도 CASCADE로 지워진다.
        if source == PRIMARY_SOURCE {
            // e약은요가 들어오면 DUR이 대신 채워 둔 효능·보관법과 채팅이 넣은 허가정보는
            // 지우고 DUR '주의사항'만 남긴다.
            sqlx::query!(
                r#"DELETE FROM drug_sections WHERE drug_id = $1
                    AND (source = $2 OR section_type <> '주의사항' OR source = $3)"#,
                id,
                PRIMARY_SOURCE,
                PERMIT_SOURCE
            )
            .execute(&self.pool)
            .await
            .map_err(RepoError::from)?;
        } else if source == PERMIT_SOURCE {
            // 허가정보가 들어오면 DUR이 대신 채운 효능(약효 분류 한 줄)·보관법만 지운다.
            // DUR '주의사항'(임부금기·노인주의 등)은 남긴다.
            sqlx::query!(
                r#"DELETE FROM drug_sections WHERE drug_id = $1
                    AND (source = $2 OR (source = $3 AND section_type <> '주의사항'))"#,
                id,
                PERMIT_SOURCE,
                DUR_SOURCE
            )
            .execute(&self.pool)
            .await
            .map_err(RepoError::from)?;
        } else {
            sqlx::query!(
                r#"DELETE FROM drug_sections WHERE drug_id = $1 AND source = $2"#,
                id,
                source
            )
            .execute(&self.pool)
            .await
            .map_err(RepoError::from)?;
        }
        let mut section_ids = Vec::with_capacity(fetched.sections.len());
        for s in &fetched.sections {
            let row = sqlx::query!(
                r#"INSERT INTO drug_sections (drug_id, section_type, body, source)
                    VALUES ($1, $2, $3, $4) RETURNING id AS "id: i32""#,
                id,
                s.section_type,
                s.body,
                s.source
            )
            .fetch_one(&self.pool)
            .await
            .map_err(RepoError::from)?;
            section_ids.push(row.id);
        }
        for c in &chunks {
            if let Some(section_id) = section_ids.get(c.section_index) {
                // `vector` 파라미터는 query! 매핑표에 없어서 pgvector 공식 용법대로
                // 미검사 쿼리로 바인딩한다. 차원은 DB CHECK가 검증한다.
                let embedding = pgvector::Vector::from(c.embedding.clone());
                sqlx::query(
                    r#"INSERT INTO drug_chunks (section_id, body, embedding) VALUES ($1, $2, $3)"#,
                )
                .bind(section_id)
                .bind(&c.body)
                .bind(embedding)
                .execute(&self.pool)
                .await
                .map_err(RepoError::from)?;
            }
        }
        Ok(id as i64)
    }

    /// 저장된 병용금기 (상대 성분별 묶음, 전체 건수, 일부만 받았는지).
    /// 없거나 30일이 지났으면 `Ok(None)`이다.
    pub async fn get_combo_taboos(
        &self,
        drug_id: i64,
    ) -> Result<Option<(Vec<ComboTaboo>, i64, bool)>, RepoError> {
        let fetch = sqlx::query!(
            r#"SELECT total_rows AS "total_rows: i32", truncated AS "truncated: bool",
                fetched_at AS "fetched_at: chrono::DateTime<chrono::Utc>"
                FROM drug_combo_taboo_fetches WHERE drug_id = $1"#,
            drug_id as i32
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(RepoError::from)?;
        let Some(fetch) = fetch else { return Ok(None) };
        if Utc::now() - fetch.fetched_at > chrono::Duration::days(COMBO_TABOO_REFRESH_DAYS) {
            return Ok(None);
        }
        let rows = sqlx::query!(
            r#"SELECT ingredient AS "ingredient: String",
                ingredient_en AS "ingredient_en: String", reason AS "reason: String",
                products AS "products: Vec<String>"
                FROM drug_combo_taboos WHERE drug_id = $1 ORDER BY ingredient, id"#,
            drug_id as i32
        )
        .fetch_all(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(Some((
            rows.into_iter()
                .map(|r| ComboTaboo {
                    ingredient: r.ingredient,
                    ingredient_en: r.ingredient_en,
                    reason: r.reason,
                    products: r.products,
                })
                .collect(),
            fetch.total_rows as i64,
            fetch.truncated,
        )))
    }

    /// 조회한 병용금기를 저장한다 (예전 것은 지우고 새로). 0건이어도 조회 기록은 남긴다.
    pub async fn save_combo_taboos(
        &self,
        drug_id: i64,
        items: Vec<ComboTaboo>,
        total_rows: i64,
        truncated: bool,
    ) -> Result<(), RepoError> {
        // TX: 예전 것 삭제·새 것 삽입·조회 기록을 한 트랜잭션.
        let drug_id = drug_id as i32;
        sqlx::query!(
            r#"DELETE FROM drug_combo_taboos WHERE drug_id = $1"#,
            drug_id
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        for g in &items {
            let ingredient: String = g.ingredient.chars().take(300).collect();
            sqlx::query!(
                r#"INSERT INTO drug_combo_taboos (drug_id, ingredient, ingredient_en, reason, products)
                    VALUES ($1, $2, $3, $4, $5)"#,
                drug_id,
                ingredient,
                g.ingredient_en.as_deref(),
                g.reason,
                g.products.as_slice()
            )
            .execute(&self.pool)
            .await
            .map_err(RepoError::from)?;
        }
        sqlx::query!(
            r#"INSERT INTO drug_combo_taboo_fetches (drug_id, total_rows, truncated, fetched_at)
                VALUES ($1, $2, $3, now())
                ON CONFLICT (drug_id) DO UPDATE
                SET total_rows = EXCLUDED.total_rows, truncated = EXCLUDED.truncated, fetched_at = now()"#,
            drug_id,
            total_rows as i32,
            truncated
        )
        .execute(&self.pool)
        .await
        .map_err(RepoError::from)?;
        Ok(())
    }
}

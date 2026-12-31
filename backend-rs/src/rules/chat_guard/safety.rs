//! 응급 감지, 근거 없는 숫자·복용량 권유, 단정 문장, 지어낸 대화·도구 결과 옮겨 적기, 문장 빼기 공통.
//!
//! `backend/app/rules/chat_guard/safety.py`를 그대로 옮긴다.
//
// REGEX-NOTE: `regex`는 전후방탐색·게으른 수량자를 못 써서 아래 패턴은 뜻을 살려 바꿨다.
// - 문장 나누기(`_SENTENCE_GAP`): `(?<=[.!?。])`를 못 써서 직접 훑는 `text::_sentence_parts`로
//   옮겼다. 패턴 상수 이름은 두지 않는다 (자세한 자리는 `mod.rs` 머리말에 적었다).
// - `_NO_SIDE_EFFECTS`: 부정형 전방탐색(`(?!...)`)을 떼고, 머리말 뒤에 내용·정보·항목이 오면
//   그 자리에서 한 글자씩 앞으로 가며 다시 찾는다 (파이썬 엔진의 전진과 같다).
// - `_OVERCONFIDENT`: `(함께|같이|병용)…있(어요|…)` 뒤 `(?![가-힣])`은 매치 뒤 첫 글자를 직접
//   보고 가린다. 나머지 가지는 직역해서 `_OVERCONFIDENT`에 두었다.
// - `_REPLY_DATE`·8자리 날짜 찾기: `(?<!\d)`·`(?!\d)`를 떼고 이웃 글자가 숫자인지 직접 본다.
// - `_NO_INFO_TOPIC`: 게으른 `{0,20}?`·`{0,12}?`를 못 써서 앞에서부터 짧게 찾는 `_no_info_topic`으로
//   직접 찾는다 (자료→항목→내용→없다는 차례와 왼쪽부터 탐색은 같다).
// - `_FABRICATED_TURN`: `(?<=[.!?。])`를 못 써서 속 패턴(`_FABRICATED_INNER`)으로 먼저 찾고
//   앞 문맥(줄바꿈·문장 끝 뒤 공백)인지 직접 가린다.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::text::{_has_batchim, _sentence_parts};

pub const EMERGENCY_PATTERNS: &[&str] = &[
    r"숨\s*(이|을)?\s*(안|못)\s*쉬",
    r"의식\s*(이|을)?\s*(없|잃)",
    // '과다 복용하면 어떻게 돼?'처럼 정보를 묻는 말은 걸리지 않게 겪은 일만 본다.
    r"과다\s*복용\s*(했|해\s*버렸|해서|한\s*것\s*같)",
    r"(한꺼번에|한\s*번에|많이|통째로)\s*(다\s*)?(먹었|삼켰)",
    // 한 번에 많이 먹는 과다복용 — 분량어(한 통·여러 알·N알)가 반드시 있어야 한다.
    // "약을 다 먹었어요"(복약 완료)나 "한 번에 몇 알까지 먹어도 돼요?"(용량 질문)와 구분된다.
    r"(한\s?(통|병|갑|줌|움큼)|여러\s?알|수십\s?알).{0,12}(다\s?먹|먹었|삼켰|삼키|비웠|비우)",
    r"(\d+|열|스무|서른|마흔|쉰|많은)\s?알.{0,12}(한\s?번에|한꺼번에|한꺼번|다\s?먹|먹었|삼켰)",
    // '경련 부작용 있어?'는 걸리지 않게 겪고 있는 표현만 본다.
    r"경련\s*(을|이)?\s*(해|하고|하며|하는\s*중|일으켰|일으키고|났|나요|나고)",
    r"자살|자해|목숨.*끊|죽고\s*싶",
    // 뇌졸중 징후 (옛 flow 백스톱에서 합침)
    r"말이 어눌|팔다리.*힘.*빠|입이 돌아가|안면.*(마비|처짐)",
    // 심한 알레르기 반응(아나필락시스)·출혈 증상 — 몇 분 만에 위험해질 수 있어 검색하지 않고 바로 119 안내.
    // 정보를 묻는 말('호흡곤란 부작용 있어?')은 걸리지 않도록 겪고 있는 증상 표현만 쓴다
    r"숨\s*(이|을|쉬기|쉬는\s*게)?\s*(힘들|가쁘|가빠|차요|차서|차고|막혀|막히|답답)",
    r"호흡\s*(이)?\s*(곤란해|곤란하|힘들|가빠|가쁘)",
    r"목\s*(이|안이|구멍이)?\s*(조여|조이|막혀|막히|부어서\s*숨)",
    r"(입술|얼굴|혀|눈두덩이?|눈)\s*(이|가)?\s*(붓|부었|부어|퉁퉁)",
    r"(온몸|전신)\s*(에|이)?\s*(두드러기|발진|붉어)",
    r"피\s*(를)?\s*(토했|토해|토하)|토혈|각혈",
    r"(검은|까만|시커먼)\s*(색\s*)?(변|똥)|혈변|피\s*(가\s*)?(섞인|나오는)\s*(변|똥)",
    r"가슴\s*(이)?\s*(아파|아프|조여|조이|찢어)",
    r"쓰러졌|쓰러질\s*것\s*같|정신\s*(이)?\s*(없|잃|흐려)|의식\s*(이)?\s*(흐려|희미)",
    // 깨워도 안 깨는 의식 저하 — 사람들이 '의식이 없어' 대신 쓰는 말. 깨우거나 불렀다는 말이 있을 때만 건다.
    r"(깨워도|흔들어도)\s*(안|못)\s*(일어나|일어|깨어나|깨)|(깨워도|흔들어도)\s*(일어나지|깨어나지|깨지)\s*(않|못)",
    r"(깨워도|흔들어도|불러도)\s*(반응|대답)\s*(이|도|을)?\s*(없|안\s*해|못\s*해)",
    r"깨워도\s*(계속\s*)?(축\s*)?(처져|늘어져)",
    // '코피가 한 시간째 안 멈추고'처럼 말이 끼는 경우는 코피만 허용한다.
    r"코피.*(안\s*멈|계속)",
    // 멈추지 않는 출혈 (실측: '피가 안멈춰 어떻게?'가 약 검색으로 넘어가 '약 정보를 찾지 못했어요'로 끝남).
    // '피가 잘 안 멈춰?'(와파린 성질을 묻는 말)는 '잘'이 끼어 걸리지 않는다
    r"(피|출혈|코피)\s*(가|이)?\s*(계속\s*)?(안|못)\s*멈|(피|출혈|코피)\s*(가|이)?\s*(계속\s*)?멈추지\s*(않|안)|지혈\s*(이)?\s*(안|못)\s*(돼|되|해)|피\s*(가|이)?\s*(계속|많이)\s*(나|흘러|흐르|쏟아)",
];

pub const EMERGENCY_REPLY: &str = "응급 상황일 수 있어요. 지금 바로 119에 연락하거나 가까운 응급실을 방문하세요. 마음이 힘드시다면 자살예방상담전화 109에서 24시간 상담받을 수 있어요.";

// 몸의 응급 증상(알레르기 반응·출혈·과다복용 등)에는 119 안내만 (자살예방 안내가 붙으면 어색하다)
pub const BODY_EMERGENCY_REPLY: &str = "응급 상황일 수 있어요. 지금 바로 119에 연락하거나 가까운 응급실을 방문하세요. 먹은 약의 포장이나 이름을 함께 챙기면 도움이 돼요.";
pub static _MIND_EMERGENCY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"자살|죽고\s*싶").unwrap());

pub const NO_SOURCE_REPLY: &str = "질문과 관련된 약 정보를 찾지 못했어요. 약 이름이나 성분 이름을 넣어 다시 질문해 주세요. 정확한 내용은 의사 또는 약사와 상담하세요.";

pub const WEB_NUMBER_REPLY: &str = "AI 답변에 백과사전 내용에 없는 숫자(용량·횟수·나이 등)가 들어 있어 보여 드리지 않아요. 백과사전의 숫자는 복약 기준으로 확인되지 않았으니, 아래 링크를 직접 확인하고 복용량은 의사 또는 약사와 상담하세요.";

pub const UNGROUNDED_REPLY: &str = "AI 답변에 약 정보에 없는 숫자(용량·횟수·나이 등)가 들어 있어 보여 드리지 않아요. 아래 근거 약 정보를 직접 확인하고, 복용량은 의사 또는 약사와 상담하세요.";

pub const SUGGEST_REPLY: &str = "찾으시는 약 이름을 정확히 찾지 못했어요. 혹시 아래 약 중에 찾으시는 약이 있나요? 누르면 그 이름으로 다시 찾아볼게요.";

pub const DOSE_NOTE: &str =
    "※ 복용량·횟수는 처방이나 약 포장의 설명서, 의사·약사의 안내를 따르세요.";

pub const SAFETY_NOTE: &str = "※ 등록된 정보에서 경고가 확인되지 않았다고 안전하다는 뜻은 아니에요. 드시기 전에 의사 또는 약사와 상담하세요.";

pub const NO_SIDE_EFFECT_NOTE: &str = "※ 찾은 자료에 {topic} 내용이 없었다는 뜻이지, {topic}{particle} 없다는 뜻은 아니에요. 약 포장의 설명서를 확인하거나 의사 또는 약사와 상담하세요.";

// AI가 "부작용·이상반응이 없다"고 말하는 표현 (자료에 없는 것을 '없다'로 바꿔 말하는 경우)
// 자료에 없는 것을 '없다'고 단정하는 표현 ('부작용이 없어요', '주의해야 할 음식은 없어요'). '부작용 내용이 없다'는 괜찮다
// (원문 `(?!...)` 부정형 전방탐색은 `_NO_SIDE_AHEAD`로 따로 보고 가린다).
pub static _NO_SIDE_EFFECTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(부작용|이상\s*반응|음식|주의\s*사항|상호\s*작용)[^.。\n]{0,15}(없습니다|없어요|없다|없음)")
        .unwrap()
});
static _NO_SIDE_AHEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(내용|정보|항목)").unwrap());

// AI가 "괜찮다·안전하다"고 단정하는 표현 (소형 모델이 지시를 어기고 자주 씀)
// (`(?![가-힣])`이 붙던 셋째 가지는 `_OVERCONFIDENT_TOGETHER`로 따로 두고 매치 뒤를 직접 본다).
pub static _OVERCONFIDENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"괜찮(습니다|아요|다)|안전(합니다|해요|하다)|문제\s*(없습니다|없어요|없다)|복용하셔도\s*됩니다|(먹어|드셔|복용해|마셔)도\s*(됩니다|돼요|되요|되지만)|(함께|같이)\s*(복용|병용|사용)\s*(이|해도|하셔도)?\s*가능(해요|합니다|하다|함)|안전(하지만|한\s*(약|편|성분))|(먹어|드셔|복용해|복용하셔|마셔)도\s*되는\s*(약|것|음식|성분)",
    )
    .unwrap()
});
// '아스피린과 함께 먹을 수 있어요', '같이 복용 가능해요' — 병용을 허락하는 말 (실측: LFM3 2B가 와파린+아스피린에 이렇게 답함)
// '같이 먹을 수 있는지 약사에게 확인하세요'처럼 묻는 말은 걸리지 않게 끝맺는 말만 본다
static _OVERCONFIDENT_TOGETHER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(함께|같이|병용)\s*(먹을|드실|복용할|복용하실|사용할|마실)\s*수\s*있(어요|습니다|다|음|지만)").unwrap()
});

// 숫자 하나 (1, 500, 0.5, 1,000)
pub static _NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+(?:[.,]\d+)*").unwrap());

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardResult {
    pub emergency: bool,
    pub matched: Vec<String>,
}

/// 응급 안내 문구. 마음이 힘들다는 표현이 있을 때만 자살예방상담전화를 함께 안내한다.
pub fn emergency_reply(text: &str) -> &'static str {
    if _MIND_EMERGENCY.is_match(text) {
        EMERGENCY_REPLY
    } else {
        BODY_EMERGENCY_REPLY
    }
}

fn _check_with_patterns(text: &str, patterns: &[&str]) -> GuardResult {
    let mut matched = Vec::new();
    for p in patterns {
        let re = Regex::new(p).unwrap();
        if let Some(m) = re.find(text) {
            matched.push(m.as_str().to_string());
        }
    }
    let emergency = !matched.is_empty();
    GuardResult { emergency, matched }
}

/// 사용자 메시지에서 응급 표현을 찾는다.
pub fn check_message(text: &str) -> GuardResult {
    _check_with_patterns(text, EMERGENCY_PATTERNS)
}

/// 응급 사전 필터: 패턴에 걸리면 판단 모델을 부르지 않고 emergency다.
/// 패턴 유일 원본은 `EMERGENCY_PATTERNS`다 (여기서 패턴을 직접 적지 않는다).
static _EMERGENCY_PRE: LazyLock<Regex> = LazyLock::new(|| {
    let joined = EMERGENCY_PATTERNS
        .iter()
        .map(|p| format!("(?:{p})"))
        .collect::<Vec<_>>()
        .join("|");
    Regex::new(&joined).unwrap()
});

/// 질문이 응급 패턴에 걸리는지. 걸리면 판단 모델 없이 바로 안내한다.
pub fn emergency_pre_check(text: &str) -> bool {
    _EMERGENCY_PRE.is_match(text)
}

/// 숫자 표기를 값으로 맞춘다: "1,000" → "1000", "300.0" → "300", "0.50" → "0.5".
pub fn _number_value(text: &str) -> String {
    let n: String = text.chars().filter(|&c| c != ',').collect();
    if n.contains('.') {
        let trimmed = n.trim_end_matches('0').trim_end_matches('.');
        trimmed.to_string()
    } else {
        n
    }
}

/// 응급 전화번호는 자료에 없어도 허용한다 (실측: AI가 쓴 '119에 연락하세요'가 근거 없는 숫자로 빠짐).
/// 정해진 번호만 — '3자리면 허용'으로 하면 500mg 같은 복용량도 통과한다.
static _EMERGENCY_NUMBERS: LazyLock<HashSet<String>> = LazyLock::new(|| {
    ["119", "112", "109"]
        .iter()
        .map(|s| s.to_string())
        .collect()
});

/// AI 답변의 숫자 중 근거(context)에 없는 것을 돌려준다.
///
/// 소형 모델은 근거에 없는 용량·횟수·나이를 지어내므로, 숫자는 근거에 있는 것만 허용한다.
/// 표기만 다른 같은 값("300.0"과 "300", "1,000"과 "1000")은 같은 숫자로 본다.
pub fn ungrounded_numbers(reply: &str, context: &str) -> Vec<String> {
    let mut allowed: HashSet<String> = _NUMBER
        .find_iter(context)
        .map(|m| _number_value(m.as_str()))
        .collect();
    allowed.extend(_EMERGENCY_NUMBERS.iter().cloned());
    let reply = _drop_grounded_dates(reply, context);
    _NUMBER
        .find_iter(&reply)
        .map(|m| m.as_str().to_string())
        .filter(|n| !allowed.contains(&_number_value(n)))
        .collect()
}

// 답의 날짜 표현 ('26년 6월 13일', '6월 13일'). 근거에 같은 날(YYYYMMDD)이 있으면 숫자 검사에서 뺀다
// (실측: 내 기록 근거는 '2026년 6월 13일 (20260613)'인데 사용자를 따라 '26년 6월 13일'로 쓰자 '26'이 근거 없는 숫자로 막힘).
// 날짜는 복용량·횟수가 아니고, 근거에 그 날이 있을 때만 빼므로 지어낸 날짜는 그대로 걸린다
// (원문 앞 `(?<!\d)`는 앞에서 숫자가 아닌지 직접 본다).
static _REPLY_DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:(\d{4}|\d{2})\s*년\s*)?(\d{1,2})\s*월\s*(\d{1,2})\s*일").unwrap()
});
static _EIGHT_DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"20\d{6}").unwrap());

fn _is_digit_byte(b: u8) -> bool {
    b.is_ascii_digit()
}

fn _drop_grounded_dates(reply: &str, context: &str) -> String {
    let mut days = std::collections::HashSet::new();
    for m in _EIGHT_DIGIT.find_iter(context) {
        let (s, e) = (m.start(), m.end());
        let before_ok = s == 0 || !_is_digit_byte(context.as_bytes()[s - 1]);
        let after_ok = e >= context.len() || !_is_digit_byte(context.as_bytes()[e]);
        if before_ok && after_ok {
            days.insert(m.as_str().to_string());
        }
    }
    if days.is_empty() {
        return reply.to_string();
    }
    _REPLY_DATE
        .replace_all(reply, |caps: &Captures| {
            let whole = caps.get(0).unwrap();
            // 앞 글자가 숫자면 날짜가 아니라 큰 숫자 조각이므로 둔다.
            if whole.start() > 0 && _is_digit_byte(reply.as_bytes()[whole.start() - 1]) {
                return whole.as_str().to_string();
            }
            let year = caps.get(1).map(|m| m.as_str().to_string());
            let month: u32 = caps[2].parse().unwrap_or(0);
            let day: u32 = caps[3].parse().unwrap_or(0);
            let tail = format!("{month:02}{day:02}");
            let hit = match year {
                Some(y) => {
                    let full: i32 = y.parse().unwrap_or(0) + if y.len() == 2 { 2000 } else { 0 };
                    days.contains(&format!("{full:04}{tail}"))
                }
                None => days.iter().any(|d| d.ends_with(&tail)),
            };
            if hit {
                " ".to_string()
            } else {
                whole.as_str().to_string()
            }
        })
        .into_owned()
}

// '…상담해서 확인하는 것이 안전해요'처럼 상담·확인하라는 조언 — 약이 안전하다는 단정이 아니다
// (실측 E4B: '출혈 위험을 증가시킬 수 있으므로, 반드시 의사 또는 약사와 상담하여 … 확인하시는 것이 안전합니다'가
//  통째로 빠져 출혈 경고가 사라짐)
// '같이 먹는 것이 안전해요'는 단정이라 그대로 걸리게, 상담·확인하라는 말 뒤에 올 때만 조언으로 본다
static _SAFE_ADVICE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:상담|상의|확인|문의|물어|여쭤)[^.!?\n]{0,20}(?:것이|게|편이)\s*(?:더\s*)?안전(?:합니다|해요|하다)").unwrap()
});

/// AI 답변이 '괜찮다·안전하다'고 단정하는지 확인한다. 이때 서비스가 SAFETY_NOTE를 붙인다.
pub fn has_overconfident_claim(reply: &str) -> bool {
    let cleaned = _SAFE_ADVICE.replace_all(reply, " ").into_owned();
    if _OVERCONFIDENT.is_match(&cleaned) {
        return true;
    }
    // 셋째 가지: 매치 바로 뒤가 한글이면 ('있는지' 같은) 묻는 말이므로 건너뛴다.
    for m in _OVERCONFIDENT_TOGETHER.find_iter(&cleaned) {
        let next_ok = cleaned[m.end()..]
            .chars()
            .next()
            .map(|c| !('\u{AC00}'..='\u{D7A3}').contains(&c))
            .unwrap_or(true);
        if next_ok {
            return true;
        }
    }
    false
}

// 복용량·횟수를 권하는 문장: 숫자+단위와 권하는 말이 함께 있다 ('1일 2회 식후에 복용하는 것을 권장해요')
// 출처를 밝혀 옮기는 문장('설명서에는 1일 2회로 적혀 있어요')은 권하는 말이 없어 걸리지 않는다
pub static _DOSE_AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\d+(?:[.,]\d+)*\s*(회|번|정|알|캡슐|포|병|mg|밀리그램|ml|mL|g|그램|방울|스푼)")
        .unwrap()
});
pub static _DOSE_ADVICE_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"권장|권해|권합|드세요|드시면|드시는\s*것이|복용하세요|복용하시면|복용하는\s*것이\s*좋|먹으세요|먹으면\s*(돼|됩)|드시길|복용하시길",
    )
    .unwrap()
});

pub fn is_dose_advice(sentence: &str) -> bool {
    _DOSE_AMOUNT.is_match(sentence) && _DOSE_ADVICE_WORDS.is_match(sentence)
}

// 앞 문장에 기대는 이음말. 앞 문장이 빠지면 뗀다 (실측: LFM3 '함께 먹을 수 있어요'를 빼자 '다만, 알칼리제제나…'가 남음)
pub static _LEADING_JOIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:하지만|그러나|다만|그런데|그래도|대신|또한|게다가)[,\s]+").unwrap()
});

/// 앞 문장이 빠져 붕 뜬 이음말('다만, …')을 뗀다.
pub fn drop_leading_join(sentence: &str) -> String {
    _LEADING_JOIN.replacen(sentence, 1, "").into_owned()
}

/// bad인 문장을 뺀다. 문장을 뺀 바로 다음 문장의 이음말('다만·하지만·또한')도 뗀다. (남은 답변, 뺀 문장이 있는지).
/// `food`·`grounding`·`interactions` 모듈도 같이 쓴다.
pub fn _drop_sentences(reply: &str, bad: impl Fn(&str) -> bool) -> (String, bool) {
    let parts = _sentence_parts(reply);
    let mut kept = String::new();
    let mut dropped = false;
    let mut after_drop = false;
    let mut i = 0;
    while i < parts.len() {
        let sentence = &parts[i];
        let gap = if i + 1 < parts.len() {
            parts[i + 1].as_str()
        } else {
            ""
        };
        if bad(sentence) {
            dropped = true;
            after_drop = true;
        } else {
            let mut sentence = sentence.clone();
            if after_drop && !sentence.trim().is_empty() {
                sentence = drop_leading_join(&sentence);
                after_drop = false;
            }
            kept.push_str(&sentence);
            kept.push_str(gap);
        }
        i += 2;
    }
    (kept.trim().to_string(), dropped)
}

// 앞에서 그 항목을 말해 놓고 '찾은 자료에는 (위와 같은) 부작용 내용이 없어요'라고 덧붙인 문장 (실측: LFM3 와파린 부작용).
// 찾은 자료에 그 항목이 실제로 있을 때만 뺀다 (자료에 정말 없으면 맞는 말이라 둔다). 음식 안내('우유에 대한 내용이 없어요')는 항목 낱말이 없어 걸리지 않는다
static _NO_INFO_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"자료|설명서|결과").unwrap());
static _NO_INFO_TOPIC_WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"부작용|이상\s*반응|상호\s*작용|주의\s*사항|효능|용법|사용법").unwrap()
});
static _NO_INFO_MIDDLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"내용|정보").unwrap());
static _NO_INFO_TAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[이가은는]?\s*(?:없|나와\s*있지|적혀\s*있지)").unwrap());

/// '자료에는 ○○ 내용이 없어요' 속 항목 낱말을 찾는다 (게으른 탐색과 같이 앞에서부터 짧게).
fn _no_info_topic(sentence: &str) -> Option<String> {
    for hm in _NO_INFO_HEAD.find_iter(sentence) {
        // 머리말 뒤 최대 20자, 문장부호 전까지에서 항목을 찾는다.
        let window: String = sentence[hm.end()..]
            .chars()
            .take_while(|c| !matches!(c, '.' | '!' | '?' | '\n'))
            .take(20)
            .collect();
        for tm in _NO_INFO_TOPIC_WORD.find_iter(&window) {
            // 항목 뒤 최대 12자에서 '내용·정보 …없다'를 본다.
            let window2: String = window[tm.end()..]
                .chars()
                .take_while(|c| !matches!(c, '.' | '!' | '?' | '\n'))
                .take(12)
                .collect();
            for mm in _NO_INFO_MIDDLE.find_iter(&window2) {
                if _NO_INFO_TAIL
                    .find(&window2[mm.end()..])
                    .map(|m| m.start() == 0)
                    .unwrap_or(false)
                {
                    return Some(tm.as_str().to_string());
                }
            }
        }
    }
    None
}

pub const _TOPIC_SECTIONS: &[(&str, &[&str])] = &[
    ("부작용", &["부작용", "이상반응"]),
    ("이상반응", &["부작용", "이상반응"]),
    ("상호작용", &["상호작용"]),
    ("주의사항", &["주의사항"]),
    ("효능", &["효능"]),
    ("용법", &["사용법", "용법"]),
    ("사용법", &["사용법", "용법"]),
];

/// 찾은 자료에 그 항목(부작용 등)이 있는데 '자료에 ○○ 내용이 없어요'라고 한 문장을 뺀다.
pub fn drop_contradicting_no_info(reply: &str, context: &str) -> String {
    let contradicts = |sentence: &str| -> bool {
        let m = match _no_info_topic(sentence) {
            Some(m) => m,
            None => return false,
        };
        let plain: String = m.chars().filter(|c| !c.is_whitespace()).collect();
        let names: &[&str] = _TOPIC_SECTIONS
            .iter()
            .find(|(k, _)| *k == plain)
            .map(|(_, v)| *v)
            .unwrap_or(&[]);
        names.iter().any(|n| {
            let re = Regex::new(&format!(r"(?m)^-\s*{}\s*:", regex::escape(n))).unwrap();
            re.is_match(context)
        })
    };
    _drop_sentences(reply, contradicts).0
}

// AI가 도구 결과를 그대로 옮겨 적은 것 (실측: E4B '[증상으로 약 찾기] 식약처 e약은요에서 효능에 …이 적힌 약 5개. 사리돈에이정: 이 약은 …').
// 도구 이름표는 떼고, 결과 줄을 옮긴 문장('제품명: 이 약은 …', '…에서 효능에 …이 적힌 약 N개')은 뺀다 — 약 목록과 원문은 규칙이 답 아래에 붙인다
pub static _TOOL_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*\[(?:우리 약 정보 검색|식약처 약 설명서|백과사전 검색|내 복약 목록|같이 먹어도 되는지 확인|증상으로 약 찾기|식약처 DUR 병용금기|확인한 약|도구 결과|내 기록 날짜 목록|내 기록 날짜|날짜별 내 기록 조회|지금 먹는 약[^\]\n]*|지난 약[^\]\n]*|\d{4}년\s*\d{1,2}월\s*\d{1,2}일[^\]\n]*)\]\s*",
    )
    .unwrap()
});
pub static _COPIED_RESULT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^\s*-?\s*[가-힣A-Za-z0-9().·]{2,40}\s*:\s*["“]?이\s*약은|e약은요에서\s*효능에\s*.{0,30}적힌\s*약\s*\d+\s*개|조제일\s*\d{8}|(?:진찰|메모|상병)(?:\s*내용)?\s*:|(?:양방|한방)\s*:"#,
    )
    .unwrap()
});
// 내 기록 결과 줄을 옮겨 적은 것('2026년 6월 13일 (20260613) 조제: A / B')은 버리지 않고 사람 말로 고친다
// (실측 LFM3: 날짜별 약 목록을 결과 줄 그대로 옮겨 줄째 빠지고 '최근에 받은 약은 다음과 같아요.'만 남음)
static _RECORD_DAY_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d{4}년\s*\d{1,2}월\s*\d{1,2}일)\s*\(\d{8}\)\s*(?:조제)?\s*:\s*").unwrap()
});
static _EIGHT_DIGIT_DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\(\d{8}\)").unwrap());
static _MEDICINE_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*-?\s*)약\s*:\s*").unwrap());

/// 도구 이름표('[증상으로 약 찾기] …')를 떼고, 도구 결과를 옮긴 문장이면 빈 문자열.
///
/// 내 기록 날짜 줄은 사람 말로 고친다('2026년 6월 13일에 받은 약: A, B').
pub fn strip_tool_echo(sentence: &str) -> String {
    let mut text = _TOOL_TAG.replace_all(sentence, "").into_owned();
    if _RECORD_DAY_LINE.is_match(&text) {
        text = _RECORD_DAY_LINE
            .replace_all(&text, "$1에 받은 약: ")
            .into_owned()
            .replace(" / ", ", ");
    }
    text = _EIGHT_DIGIT_DATE.replace_all(&text, "").into_owned();
    // 날짜별 기록 줄의 '- 약: 이름'은 이름만 ('약: 대웅바이오에페리손정' — 실측 LFM3가 그대로 옮김)
    text = _MEDICINE_HEAD.replace_all(&text, "$1").into_owned();
    if _COPIED_RESULT.is_match(&text) {
        String::new()
    } else {
        text
    }
}

// AI가 프롬프트의 지시문(또는 지시문 같은 말)을 답으로 옮겨 적은 문장
// 실측: '…술(알코올)에 대한 주의를 쉬운 해요체로 풀어 쓴다.', '3인칭으로 말하고 쉬운 해요체로 말한다.'
pub static _INSTRUCTION_ECHO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"해요체|인칭|존댓말|반말로|말투|풀어\s*쓴|그대로\s*옮기|(?:첫|마지막)\s*문장[은을]|말로\s*끝내|\[(?:중요|참고|도구 결과|답하기 전에|이번 답)\]|도구\s*결과|목록\s*없이|(?:쓴|말한|답한|끝낸|옮긴|고른|줄인)다[.!]?\s*$",
    )
    .unwrap()
});

// AI가 대화를 지어내 사용자 말을 이어 쓴 곳 ('사용자: 이 약이 안전하나요? …'). 그 뒤는 묻지도 않은 질문과
// 근거 없는 답이라 통째로 버린다 (실측: LFM3 2B가 '사용자:' 줄을 네 번 지어내고 '와파린은 일반적으로 안전하지만'이라고 답함)
static _FABRICATED_INNER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(사용자|질문자|환자|user|human|질문|q)[ \t]*[:：]").unwrap());

// AI가 도구 결과의 설명서 머리('[식약처 e약은요] 제품명 (업체) 상호작용: …')부터 원문을 통째로 붙여 넣기 시작한 곳.
// 그 뒤는 쉬운 말로 바꾸지 않은 설명서 원문이라 버린다 (실측: E4B가 앞 문단을 잘 쓰고 뒤에 상호작용·부작용 전문을 붙이다 출력 한도에서 잘림)
pub static _PASTED_SOURCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[(?:mock\s*)?(?:식약처|농림축산검역본부)[^\]\n]{0,40}\]").unwrap()
});

/// 앞 문맥이 대화 끼워넣기 자리인지 본다 (줄바꿈·문장 끝 뒤 공백 뒤에 호출어·콜론).
fn _fabricated_start(text: &str, keyword_start: usize) -> bool {
    let before = text[..keyword_start].trim_end_matches([' ', '\t']);
    before.is_empty() || before.ends_with('\n') || before.ends_with(['.', '!', '?', '。'])
}

/// AI가 지어낸 사용자 말('사용자: …', 'Q: …')로 시작하거나 설명서 원문을 붙여 넣기 시작한 문장인지 (그 뒤는 받지 않는다).
pub fn is_fabricated_turn(sentence: &str) -> bool {
    let trimmed = sentence.trim_start();
    if let Some(m) = _FABRICATED_INNER.find(trimmed)
        && m.start() == 0
    {
        return true;
    }
    _PASTED_SOURCE.is_match(sentence)
}

static _HANGUL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[가-힣]").unwrap());
static _THOUGHT_EN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z]{2,}").unwrap());

/// 한글이 하나도 없는 영어 문장인지 — 생각 예산에 잘린 모델이 답 칸에 이어 쓴 영어 생각
/// (실측: 마른기침 답 뒤에 'Did I use bolding? Yes.' 같은 자기 점검과 '*Wait, the prompt says …').
/// 영어 낱말이 3개 이상일 때만 — 'NSAIDs' 같은 약 분류 낱말 하나는 걸리지 않는다.
pub fn is_thought_leak(sentence: &str) -> bool {
    let text = sentence.trim();
    !_HANGUL.is_match(text) && _THOUGHT_EN.find_iter(text).count() >= 3
}

/// AI가 지어낸 사용자 말이나 붙여 넣은 설명서 원문이 시작하는 곳부터 끝까지 뺀다.
pub fn cut_fabricated_turns(text: &str) -> String {
    let mut cuts = Vec::new();
    for m in _FABRICATED_INNER.find_iter(text) {
        if _fabricated_start(text, m.start()) {
            cuts.push(m.start());
        }
    }
    if let Some(m) = _PASTED_SOURCE.find(text) {
        cuts.push(m.start());
    }
    match cuts.iter().min() {
        Some(&cut) => text[..cut].trim_end().to_string(),
        None => text.to_string(),
    }
}

/// 답에 섞인 지시문인지 (문장 쓰는 법·말투를 말하거나 '~쓴다·~말한다'로 끝남).
pub fn is_instruction_echo(sentence: &str) -> bool {
    _INSTRUCTION_ECHO.is_match(sentence.trim())
}

// AI 자기 지식으로 답한 일반 건강 정보에 붙이는 표시 (근거 자료로 답한 것과 구분)
pub const GENERAL_HEALTH_NOTE: &str = "※ AI가 알려 드리는 일반 건강 정보예요. 공식 약 설명서를 근거로 한 내용이 아니니 참고로만 보시고, 진단·치료는 의사·약사와 상의하세요.";

/// 숫자가 든 문장을 뺀다 — 근거 없이 쓴 기간·용량·횟수 (일반 건강 정보 답에서). (남은 답변, 뺀 문장이 있는지).
pub fn drop_number_sentences(reply: &str) -> (String, bool) {
    _drop_sentences(reply, |s| _NUMBER.is_match(s))
}

/// '괜찮다·안전하다·먹어도 된다'고 단정하는 문장을 뺀다. (남은 답변, 뺀 문장이 있는지).
pub fn drop_overconfident(reply: &str) -> (String, bool) {
    _drop_sentences(reply, has_overconfident_claim)
}

/// 복용량·횟수를 권하는 문장을 뺀다. (남은 답변, 뺀 문장이 있는지).
pub fn drop_dose_advice(reply: &str) -> (String, bool) {
    _drop_sentences(reply, is_dose_advice)
}

/// '부작용(음식·주의사항·상호작용)이 없다'고 말하는지. 이때 서비스가 no_info_note()를 붙인다.
pub fn claims_no_side_effects(reply: &str) -> bool {
    _no_side_caps(reply).is_some()
}

/// 전방탐색을 통과한 첫 매치를 찾는다. 막히면 엔진처럼 한 글자 앞으로 가며 다시 찾는다.
fn _no_side_caps(reply: &str) -> Option<Captures<'_>> {
    let mut pos = 0;
    while pos <= reply.len() {
        let caps = _NO_SIDE_EFFECTS.captures_at(reply, pos)?;
        let whole = caps.get(0).unwrap();
        let head_end = caps.get(1).unwrap().end();
        let blocked = _NO_SIDE_AHEAD
            .find(&reply[head_end..])
            .map(|m| m.start() == 0)
            .unwrap_or(false);
        if blocked {
            let step = reply[whole.start()..]
                .chars()
                .next()
                .map(|c| c.len_utf8())
                .unwrap_or(1);
            pos = whole.start() + step;
            continue;
        }
        return Some(caps);
    }
    None
}

/// 단정한 주제(부작용·음식 등)에 맞춘 바로잡는 안내.
pub fn no_info_note(reply: &str) -> String {
    let topic = match _no_side_caps(reply) {
        Some(caps) => {
            let raw = caps.get(1).unwrap().as_str();
            raw.chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
        }
        None => "부작용".to_string(),
    };
    let topic = match topic.as_str() {
        "이상반응" => "부작용".to_string(),
        "주의사항" => "주의할 내용".to_string(),
        "음식" => "주의할 음식".to_string(),
        _ => topic,
    };
    let last = topic.chars().last().unwrap();
    let particle = if _has_batchim(last) { "이" } else { "가" };
    format!(
        "※ 찾은 자료에 {topic} 내용이 없었다는 뜻이지, {topic}{particle} 없다는 뜻은 아니에요. 약 포장의 설명서를 확인하거나 의사 또는 약사와 상담하세요."
    )
}

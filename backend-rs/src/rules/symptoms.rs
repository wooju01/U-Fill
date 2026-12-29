// REGEX-NOTE: Rust regex 크레이트는 전후방탐색·역참조를 지원하지 않아 원본의 아래 패턴을 직접 검사로 대체했다.
// ① `ALCOHOL_TALK`·`_ALCOHOL`의 `(?<![가-힣])술`: '술' 바로 앞 글자가 한글이면 낱말 단독 매칭에서 뺀다.
// ② `_ALCOHOL_NOTE`의 `(?<![가-힣])술(?=[을이은과와에도\s·,)]|$)`: 앞 조건에 더해 뒤에 조사·공백·문장부호·끝이 올 때만 본다.
// ③ `_LABEL_SENTENCE`·`_FIRST_SENTENCE`·`_SENTENCE`·`_SENTENCE_GAP`의 `(?<=[.!?])`: 마침표·느낌표·물음표 뒤 자리에서 나눈다.
// ④ `_term_at`의 `(?!성)`: 낱말 뒤에 '성'이 오면(예: '발열성') 증상 이름이 아니다.
// ⑤ `_PICK`의 `(?<![는게])\s좋아요`: 앞 글자가 '는·게'이면(약사·의사에게 넘기는 문장) 고르는 말로 보지 않는다.
// ⑥ `_PRODUCT_WORD`의 `(?![가-힣])`: 제품명 후보 뒤에 한글이 오면 제품명이 아니다.
// 동등성은 backend-rs/tests/rules_misc.rs의 술 경계·성 제외·문장 나누기·좋아요 guard 테스트로 확인한다.
//! 증상으로 약 찾기 (F07 AI 채팅).
//!
//! 질문의 말을 식약처 e약은요 효능 문장에 쓰이는 낱말('졸음', '두통')로 바꾸고, 찾은 약을 규칙이 정리한다.
//! AI에게 맡기지 않는 이유: 어떤 약을 권할지는 의료 판단이라, 설명서 효능에 그 낱말이 적힌 약만 그대로 보여 주고
//! 고르는 건 약사·의사에게 맡긴다. 복용량은 말하지 않는다.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::rules::chat_guard::audience::ANIMAL_WORDS;

// (질문 표현, e약은요 효능 검색 낱말). 앞에서부터 맞는 것을 쓴다.
// '술 마시고'는 상황이지 증상이 아니라 넣지 않는다 ('술 마시고 잠 깨는 약'은 졸음 약을 묻는다)
/// (질문 표현 패턴, 효능 검색 낱말). 앞에서부터 맞는 것을 쓴다.
pub static SYMPTOMS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (
            r"잠\s*(?:좀\s*)?(?:을\s*)?깨|졸려|졸음|졸리|잠\s*쫓",
            "졸음",
        ),
        (r"잠이\s*안\s*(?:와|오)|잠을?\s*못\s*자|불면", "불면"),
        (r"숙취|해장|과음", "숙취"),
        (
            r"머리\s*(?:가\s*)?(?:아프|아파|아픈|아플|지끈|깨질)|두통",
            "두통",
        ),
        (r"생리통", "생리통"),
        (
            r"치통|이가\s*(?:아프|아파|아픈|아플|시려)|이빨\s*(?:이\s*)?(?:아프|아파|아픈|아플)",
            "치통",
        ),
        (
            r"목\s*(?:이\s*)?(?:아프|아파|아픈|아플|따가|칼칼)|인후통",
            "인후통",
        ),
        (r"기침", "기침"),
        (r"가래", "가래"),
        // e약은요 효능에 '콧물, 코막힘'으로 따로 적혀 있다
        (r"콧물", "콧물"),
        (r"코\s*(?:가\s*)?막|코막힘", "코막힘"),
        (r"열\s*(?:이\s*)?(?:나|있|올라)|발열|미열", "발열"),
        (r"감기", "감기"),
        (r"속\s*(?:이\s*)?쓰|속쓰림|위산", "속쓰림"),
        (r"체했|체한|소화\s*(?:가\s*)?(?:안|불량)|더부룩", "소화불량"),
        (r"배\s*(?:가\s*)?(?:아프|아파|아픈|아플)|복통", "복통"),
        (r"설사", "설사"),
        (r"변비", "변비"),
        (r"멀미", "멀미"),
        (r"어지러|어지럽|어질어질|현기증", "어지러움"),
        (r"근육통|몸살|삐었|타박상|결림", "근육통"),
        (r"가려|가렵|두드러기|벌레\s*물", "가려움"),
        (r"피곤|피로", "피로"),
        (r"입\s*냄새|구취", "구취"),
        (r"구내염|입\s*(?:안|속)?\s*(?:이\s*)?헐", "구내염"),
        (r"여드름", "여드름"),
        (r"무좀", "무좀"),
        (r"화상", "화상"),
    ]
    .into_iter()
    .map(|(p, t)| (Regex::new(p).expect("정규식 오류"), t))
    .collect()
});

/// 효능 검색 낱말 최대 개수.
pub const SYMPTOM_TERM_MAX: usize = 3;

// 약을 고르지 않고 상담을 안내하는 증상: 원인이 여러 가지라 증상만으로 약을 찾으면 엉뚱한 약이 나온다
/// 증상만으로 약을 고르지 않고 상담을 안내하는 증상 → 안내 문장.
pub static CONSULT_ONLY: &[(&str, &str)] = &[(
    "어지러움",
    "어지러움은 빈혈·혈압·귀(전정기관)·약의 부작용 등 원인이 여러 가지라 증상만으로 약을 고르기 어려워요. \
    멀미 때문이라면 '멀미약 뭐 있어?'처럼 물어봐 주세요.\n\
    자주 어지럽거나 오래가면 병원에서 원인을 확인하세요. 갑자기 심하게 어지럽고 말이 어눌해지거나 \
    한쪽 팔다리에 힘이 빠지면 바로 119에 연락하세요.",
)];

// 약을 찾아 달라는 말 ('무슨 약', '약 추천', '약 뭐 있어', '뭐 먹어', '두통에 필요한 약', '관련된 거 뭐 있어').
// '타이레놀 두통에 먹는 약이야?'는 걸리지 않는다
/// 약을 찾아 달라는 말.
pub static _ASK_DRUG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:무슨|어떤|어느)\s*약|약\s*(?:좀\s*)?(?:추천|뭐|뭘|뭔|머|있|알려|없|사야|살까|먹어야|먹을까)|(?:뭐|뭘|머)\s*(?:먹|드시|사)|(?:필요한|좋은|듣는|쓰는|먹는|먹을)\s*약\s*(?:[?？!.]|$|은|좀|이\s*뭐)|(?:뭐|뭐가|머가|뭘)\s*있|관련된\s*(?:거|것|약)",
    )
    .expect("정규식 오류")
});
// 증상을 묻는 말이지 약을 찾는 말이 아니다 ('두통이 뭐야?', '어지러운 이유', '왜 머리가 아파?')
/// 증상 자체를 묻는 말 (약을 찾는 말이 아니다).
pub static _ABOUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"뭐야|뭐예요|뭔가요|무엇|이란|원인|이유|왜|병원|무슨\s*과").expect("정규식 오류")
});
// 증상만 말했는지 볼 때 무시하는 말 (몸 부위·꾸밈말·요청하는 말). 이 밖의 낱말이 남으면 약 이름일 수 있어 일반 채팅으로 보낸다
static _BODY: &str =
    r"머리|배|목|속|코|눈|이|몸|허리|어깨|다리|팔|무릎|손|발|얼굴|피부|입|귀|위|가슴|등";
/// 몸 부위·꾸밈말·요청 말 (증상 외 낱말 가리기에 쓴다).
pub static _FILLER_WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?:(?:{_BODY})(?:가|이|는|은|를|도|쪽)?|약\S{{0,2}}|\S{{0,3}}약|뭐\S{{0,3}}|뭘|머\S{{0,2}}|무슨|어떤|있\S{{0,3}}|없\S{{0,3}}|추천\S{{0,3}}|알려\S{{0,2}}|좀|너무|계속|자꾸|요즘|요새|오늘|어제|아까|지금|진짜|정말|많이|조금|살짝|갑자기|좀더|더|관련\S{{0,3}}|필요\S{{0,2}}|좋은\S{{0,2}}|듣는|쓰는|먹\S{{0,4}}|드\S{{0,3}}|거|것|게|해\S{{0,2}}|하\S{{0,3}}|해요|요|나|내가|저|제가|근데|그런데|그래서|때|때문에|같아\S{{0,1}}|같은데|ㅠ+|ㅜ+|ㅎ+|에|에는|엔)$"
    ))
    .expect("정규식 오류")
});
// 증상 낱말은 없지만 몸이 불편하다는 말 → 되묻는다 ('아픈데 무슨 약 먹어?')
/// 몸이 불편하다는 흐릿한 말.
pub static _VAGUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"아프|아파|아픈|아플|불편|안\s*좋|증상").expect("정규식 오류"));
// 이런 말이 있으면 증상으로 약 찾기가 아니다: 병용(같이 먹으면 안 되는 약), 내 약, 동물(수의사)
/// 증상 찾기가 아닌 말 (병용·내 약·동물).
pub static _NOT_SYMPTOM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"같이|함께|병용|내\s*약|복용\s*중").expect("정규식 오류"));

// 술 이야기 ('술 마시고 잠 깨는 약') — 찾은 약 설명서의 음주 주의를 따로 알려 준다
// '술'은 낱말 앞에 올 때만 본다 — '수술·우회로술·기술'의 술이 아니게
/// 술 이야기 (질문용). `(?<![가-힣])술`을 직접 검사로 바꾼 동등 대체이다.
#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn _ALCOHOL(text: &str) -> bool {
    _alcohol_hit(text)
}

/// 위와 같은 것 (원본에서 `ALCOHOL_TALK = _ALCOHOL`).
#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn ALCOHOL_TALK(text: &str) -> bool {
    _alcohol_hit(text)
}

// 설명서 문장에서 술(음주) 이야기가 있는 첫 문장을 찾을 때 쓴다. 앞뒤 경계를 직접 검사로 바꾼 동등 대체이다.
static _ALCOHOL_KEYWORDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"음주|알코올|알콜").expect("정규식 오류"));

/// 한글인지 (원본의 `[가-힣]` 경계 검사와 같다).
fn _is_hangul(ch: char) -> bool {
    ('가'..='힣').contains(&ch)
}

/// 술 이야기가 있는지. 원본 `(?<![가-힣])술|술\s*(?:을|마시|먹|한\s*잔|자리|기운|김에)|음주|과음|숙취|해장`과 같게.
fn _alcohol_hit(text: &str) -> bool {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        // 두 글자 낱말 먼저 (경계 검사 없음 — 원본과 같게)
        let rest: String = chars[i..].iter().map(|(_, c)| *c).collect();
        if rest.starts_with("음주")
            || rest.starts_with("과음")
            || rest.starts_with("숙취")
            || rest.starts_with("해장")
        {
            return true;
        }
        if chars[i].1 == '술' {
            // ① 앞 경계: 바로 앞이 한글이 아닐 때
            let bare_ok = i == 0 || !_is_hangul(chars[i - 1].1);
            // ② 뒤 이어짐: '술' 뒤 공백을 뛴 자리에 조사·이어짐이 올 때 (원본 `술\s*(?:…)`와 같게)
            let mut j = i + 1;
            while j < chars.len() && chars[j].1.is_whitespace() {
                j += 1;
            }
            // '한\s*잔'은 '한' 뒤에 공백·'잔'이 와야 한다
            let mut after_ok = false;
            for tail in ["을", "마시", "먹", "자리", "기운", "김에"] {
                let tail_text: String = chars[j..].iter().map(|(_, c)| *c).collect();
                if tail_text.starts_with(tail) {
                    after_ok = true;
                    break;
                }
            }
            if !after_ok {
                let tail_text: String = chars[j..].iter().map(|(_, c)| *c).collect();
                if let Some(after_han) = tail_text.strip_prefix("한") {
                    let t = after_han.trim_start();
                    if t.starts_with("잔") {
                        after_ok = true;
                    }
                }
            }
            if bare_ok || after_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// 설명서 문장에 술(음주) 이야기가 있는지. 원본 `(?<![가-힣])술(?=[을이은과와에도\s·,)]|$)|음주|알코올|알콜`과 같게.
#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
pub fn _ALCOHOL_NOTE(text: &str) -> bool {
    if _ALCOHOL_KEYWORDS.is_match(text) {
        return true;
    }
    let chars: Vec<char> = text.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if ch != '술' {
            continue;
        }
        if i > 0 && _is_hangul(chars[i - 1]) {
            continue;
        }
        // 원본 뒤집기 목록: `[을이은과와에도\s·,)]` + 끝. 여는 괄호는 원본에 없으므로 뺀다.
        let ok = match chars.get(i + 1).copied() {
            None => true,
            Some(n) => {
                n == '을'
                    || n == '이'
                    || n == '은'
                    || n == '과'
                    || n == '와'
                    || n == '에'
                    || n == '도'
                    || n.is_whitespace()
                    || n == '·'
                    || n == ','
                    || n == ')'
            }
        };
        if ok {
            return true;
        }
    }
    false
}

// 설명서 문장 끝 ('…마십시오.이 약을'처럼 마침표 뒤에 띄어쓰기가 없어도 나눈다)
/// 설명서 문장을 나누는 자리인지 (직전이 마침표·느낌표·물음표이고, 지금이 공백·한글·줄바꿈).
fn _label_break(prev: Option<char>, ch: char) -> bool {
    if ch == '\n' {
        return true;
    }
    matches!(prev, Some('.' | '!' | '?')) && (ch.is_whitespace() || _is_hangul(ch))
}

/// 설명서 주의사항을 문장으로 나눈다 (원본 `_LABEL_SENTENCE.split`과 같게).
fn _split_label(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev: Option<char> = None;
    for (i, ch) in text.char_indices() {
        if _label_break(prev, ch) {
            let piece = text[start..i].trim();
            if !piece.is_empty() {
                out.push(piece);
            }
            // 한글 뒤잇기는 폭이 없어(원본 `(?=[가-힣])`) 다음 조각에 남기고, 공백·줄바꿈은 먹는다
            start = if ch.is_whitespace() {
                i + ch.len_utf8()
            } else {
                i
            };
            prev = None;
            continue;
        }
        prev = Some(ch);
    }
    let piece = text[start..].trim();
    if !piece.is_empty() {
        out.push(piece);
    }
    out
}

// 술을 마시고 아픈 데 먹는 해열진통제: 설명서마다 '매일 세 잔 이상 음주자는 상의'만 적혀 있어
// 무엇이 위험한지가 안 보인다. 해열진통제 종류별로 잘 알려진 위험을 규칙이 고정 문장으로 붙인다 (숫자·복용량 없음)
static _PAIN_TERMS: &[&str] = &[
    "두통",
    "편두통",
    "치통",
    "생리통",
    "근육통",
    "관절통",
    "신경통",
    "요통",
    "인후통",
    "통증",
    "발열",
    "열",
];
/// 술 마신 뒤 해열진통제 고정 안내.
pub const ALCOHOL_PAINKILLER_NOTE: &str = "술을 마신 뒤 해열진통제를 먹으면 몸에 부담이 커질 수 있어요. 아세트아미노펜(타이레놀 등)은 간에, \
아스피린·이부프로펜·나프록센 같은 소염진통제는 위에 부담을 줄 수 있으니 먹기 전에 약사에게 술을 마셨다고 꼭 말하세요.";

/// 도구 이름.
pub const SYMPTOM_TOOL: &str = "증상으로 약 찾기";
/// 한 번에 고르는 약 개수.
pub const SYMPTOM_PICK: usize = 5;

/// 되묻기 답.
pub const CLARIFY_REPLY: &str = "어디가 어떻게 불편한지 조금 더 알려 주세요.\n\
예를 들어 '머리가 지끈거려요', '속이 쓰려요', '콧물이 나요'처럼 말해 주시면 그 증상에 쓰는 약을 찾아볼게요.";
/// 약 목록 뒤에 붙는 상담 안내.
pub const SYMPTOM_CONSULT: &str = "어떤 약이 맞는지, 지금 드시는 약과 같이 먹어도 되는지는 약사나 의사에게 꼭 확인하세요. \
증상이 계속되거나 심해지면 병원에 가 보세요.\n\
궁금한 약 이름을 물어보시면 효능·용법·주의사항을 정리해 드릴게요.";

// 부위와 증상 사이에 끼는 꾸밈말 ('배가 너무 아파요', '머리가 계속 지끈거려')
/// 부위·증상 사이 꾸밈말.
pub static _INTENSIFIER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s*(?:너무|많이|좀|계속|자꾸|진짜|정말|살짝|조금|엄청|되게|갑자기)\s+")
        .expect("정규식 오류")
});

/// 질문 속 증상을 효능 검색 낱말로 (최대 3개, 질문에 나온 순서와 무관하게 SYMPTOMS 순서).
pub fn symptom_terms(text: &str) -> Vec<String> {
    let cleaned = _INTENSIFIER.replace_all(text, " ");
    let mut terms: Vec<String> = Vec::new();
    for (pattern, term) in SYMPTOMS.iter() {
        if pattern.is_match(&cleaned) && !terms.iter().any(|t| t == term) {
            terms.push(term.to_string());
        }
    }
    terms.truncate(SYMPTOM_TERM_MAX);
    terms
}

/// 증상으로 약을 찾아 달라는 질문이면 검색 낱말들 (흐릿한 증상이면 빈 목록 → 되묻기), 아니면 None.
///
/// clarified: 바로 앞 답이 되묻기(CLARIFY_REPLY)였다 — '머리가 지끈거려요'처럼 약 이야기 없이 증상만 말해도 찾는다.
pub fn symptom_request(text: &str, clarified: bool) -> Option<Vec<String>> {
    if _NOT_SYMPTOM.is_match(text) || ANIMAL_WORDS.is_match(text) || _ABOUT.is_match(text) {
        return None;
    }
    let terms = symptom_terms(text);
    let asked = clarified || _ASK_DRUG.is_match(text) || only_symptom(text);
    if !asked {
        return None;
    }
    if !terms.is_empty() {
        return Some(terms);
    }
    if _VAGUE.is_match(text) {
        Some(Vec::new())
    } else {
        None
    }
}

// 증상의 상태 ('심해', '나와', '생겼어')
/// 증상의 상태 말.
pub static _STATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"심해\S*|심하\S*|심한|나와\S*|나요|난다|나네\S*|생겼\S*|생겨\S*|생기\S*|올라와\S*")
        .expect("정규식 오류")
});
// 오래가는 증상 ('안 멈춰', '안 나아', '며칠째') — 약을 찾되 병원 안내를 붙인다
/// 오래가는 증상 말.
pub static _LASTING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"안\s*멈\S*|멈추지\s*않\S*|안\s*그(?:쳐|치)\S*|그치지\s*않\S*|안\s*나아\S*|안\s*낫\S*|낫지\s*않\S*|오래\S*|며칠\S*|몇\s*주\S*",
    )
    .expect("정규식 오류")
});
/// 오래가는 증상 안내.
pub const LASTING_NOTE: &str =
    "증상이 오래가거나 점점 심해지면 약으로 버티기보다 병원에서 원인을 확인하는 게 좋아요.";

/// 증상 표현 말고 다른 낱말(약 이름일 수 있음)이 없는지. '머리가 어지러워', '두통에 필요한 약' → True.
pub fn only_symptom(text: &str) -> bool {
    let mut rest = _INTENSIFIER.replace_all(text, " ").to_string();
    for (pattern, _) in SYMPTOMS.iter() {
        // 증상 표현이 걸린 낱말은 끝까지 지운다 ('어지러워'의 '워', '쓰려'의 '려'가 남지 않게)
        let word_re = Regex::new(&format!("(?:{})\\S*", pattern.as_str())).expect("정규식 오류");
        rest = word_re.replace_all(&rest, " ").to_string();
    }
    static STRIP_VAGUE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"아프\S*|아파\S*|아픈\S*|아플\S*|불편\S*|안\s*좋\S*|증상\S*")
            .expect("정규식 오류")
    });
    rest = STRIP_VAGUE.replace_all(&rest, " ").to_string();
    // 증상이 어떤지 말하는 표현 (실측: '기침이 안멈춰'의 '안멈춰'를 약 이름일 수 있다고 보고 일반 채팅으로 보냄)
    rest = _STATE
        .replace_all(_LASTING.replace_all(&rest, " ").as_ref(), " ")
        .to_string();
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[가-힣A-Za-z0-9]+").expect("정규식 오류"));
    let words: Vec<&str> = WORD.find_iter(&rest).map(|m| m.as_str()).collect();
    words.iter().all(|w| _FILLER_WORD.is_match(w)) && rest.trim() != text.trim()
}

/// 약 이름 없이 몸 상태·증상을 말한 질문 ('기침이 안 멈춰', '두통이 왜 생겨?').
///
/// 자료(설명서)를 못 찾았을 때 MedGemma가 자기 지식으로 일반 건강 정보를 답해도 되는 질문이다.
/// 약 이름일 수 있는 낱말이 남으면 아니다 — 약 정보는 근거 없이 답하지 않는다.
pub fn general_health_question(text: &str) -> bool {
    if _NOT_SYMPTOM.is_match(text) || ANIMAL_WORDS.is_match(text) {
        return false;
    }
    if symptom_terms(text).is_empty() && !_VAGUE.is_match(text) {
        return false;
    }
    only_symptom(&_ABOUT.replace_all(text, " "))
}

/// 찾은 약 하나 (식약처 설명서에서 꺼낸 값).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymptomDrug {
    pub name: String,
    pub efficacy: String,
    pub cautions: String,
}

impl SymptomDrug {
    /// 주의사항 없이 만든다.
    pub fn new(name: &str, efficacy: &str) -> Self {
        Self {
            name: name.to_string(),
            efficacy: efficacy.to_string(),
            cautions: String::new(),
        }
    }
}

/// 마침표·느낌표·물음표 뒤 공백 또는 줄바꿈에서 나누는 자리인지 (원본 `_FIRST_SENTENCE`의 후방탐색 대체).
fn _first_break(prev: Option<char>, ch: char) -> bool {
    ch == '\n' || (matches!(prev, Some('.' | '!' | '?')) && ch.is_whitespace())
}

// 번호 목록 머리 ('1. ', '1) ', '①') — 식약처 허가정보 효능은 '1. 다음 질병으로 인한 기침, 가래 …\n2. …' 모양이라
// 그대로 자르면 첫 문장이 '1.'만 남았음(2026-12-22 실측: 시네츄라시럽·에페리손 근거가 '"1."')
/// 번호 목록 머리.
pub static _LIST_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:\d{1,2}\s*[.)]|[\u2460-\u2473])\s*").expect("정규식 오류")
});

/// 설명서 효능 첫 문장 (원본 `_FIRST_SENTENCE.split(_LIST_HEAD.sub(text.strip()), maxsplit=1)[0]`과 같게).
fn _first_sentence(text: &str) -> String {
    let stripped = _LIST_HEAD.replace_all(text.trim(), "");
    let stripped: &str = stripped.as_ref();
    let mut prev: Option<char> = None;
    for (i, ch) in stripped.char_indices() {
        if _first_break(prev, ch) {
            return stripped[..i].trim().to_string();
        }
        prev = Some(ch);
    }
    stripped.trim().to_string()
}

// 낱말 앞에 원인이 붙음 ('멀미에 의한 어지러움·구토·두통') — 그 증상 자체에 쓰는 약이 아니다
/// 원인 붙음 말.
pub static _CAUSED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:에\s*의한|로\s*인한|에\s*따른)").expect("정규식 오류"));

/// 낱말이 증상 이름으로 나오는 위치. '발열성 소모성 질환'처럼 뒤에 '성'이 붙은 꾸밈말은 아니다. 없으면 -1.
/// (원본의 `(?!성)` 전방탐색을 직접 검사로 바꾼 것으로, 위치는 바이트 기준 — 순서 비교에만 쓴다.)
fn _term_at(text: &str, term: &str) -> i64 {
    let mut idx = 0;
    while let Some(rel) = text[idx..].find(term) {
        let s = idx + rel;
        let after = text[s + term.len()..].chars().next();
        if after != Some('성') {
            return s as i64;
        }
        idx = s + term.len();
    }
    -1
}

/// 그 증상에 맞춘 약을 먼저: 말한 증상을 많이 덮는 약 → 괄호 속(감기의 여러 증상(…두통…))·원인이 붙은 것('멀미에 의한
/// …두통')은 뒤로 → 나열이 짧은 약 → 낱말이 앞에 나오는 약.
fn _rank(drug: &SymptomDrug, terms: &[String]) -> (i64, bool, bool, usize, i64) {
    static COMMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[,·ㆍ]").expect("정규식 오류"));
    let first = _first_sentence(&drug.efficacy);
    let positions: Vec<i64> = terms
        .iter()
        .map(|t| _term_at(&first, t))
        .filter(|p| *p >= 0)
        .collect();
    let position = *positions.iter().min().unwrap_or(&-1);
    let before = if position >= 0 {
        &first[..position as usize]
    } else {
        ""
    };
    let in_paren =
        before.chars().filter(|c| *c == '(').count() > before.chars().filter(|c| *c == ')').count();
    (
        -(positions.len() as i64),
        in_paren,
        _CAUSED.is_match(before),
        COMMA.find_iter(&first).count(),
        position,
    )
}

/// 효능 첫 문장에 말한 증상이 있는 약을 _rank 순서로. 같은 제품의 함량만 다른 약·성분이 같은 약·효능 문장이 똑같은 약은 하나만.
/// found는 (낱말, 그 낱말로 찾은 약들) 차례대로 — 원본 dict의 넣은 순서를 살린 형태이다.
pub fn pick_drugs(found: &[(String, Vec<SymptomDrug>)], limit: usize) -> Vec<SymptomDrug> {
    let terms: Vec<String> = found.iter().map(|(t, _)| t.clone()).collect();
    // 같은 이름은 나중에 나온 설명서로 덮는다 (원본 `{d.name: d for ...}`와 같게).
    let mut pool: Vec<SymptomDrug> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (_, drugs) in found {
        for drug in drugs {
            if let Some(&pos) = index.get(drug.name.as_str()) {
                pool[pos] = drug.clone();
            } else {
                index.insert(drug.name.clone(), pool.len());
                pool.push(drug.clone());
            }
        }
    }
    let mut candidates: Vec<&SymptomDrug> = pool
        .iter()
        .filter(|d| {
            terms
                .iter()
                .any(|t| _term_at(&_first_sentence(&d.efficacy), t) >= 0)
        })
        .collect();
    candidates.sort_by_key(|a| _rank(a, &terms));
    static NUM_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d").expect("정규식 오류"));
    static SPACE_STRIP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s").expect("정규식 오류"));
    static PAREN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\([^)]*\)").expect("정규식 오류"));
    let mut picked: Vec<SymptomDrug> = Vec::new();
    let mut name_set: HashSet<String> = HashSet::new();
    let mut efficacy_set: HashSet<String> = HashSet::new();
    for drug in candidates {
        let no_paren = PAREN.replace_all(&drug.name, "");
        let squashed = SPACE_STRIP.replace_all(&no_paren, "");
        let base = NUM_SPLIT.split(&squashed).next().unwrap_or("").to_string();
        let efficacy = _first_sentence(&drug.efficacy);
        // 제품명 괄호 속 성분이 같은 약도 하나만 (원본의 `\((?!예시\))([^)]*)\)` 전방탐색을 직접 검사로 바꿈)
        let mut ingredient = String::new();
        let mut rest = drug.name.as_str();
        while let Some(open) = rest.find('(') {
            let after = &rest[open + 1..];
            if let Some(close) = after.find(')') {
                let inner = &after[..close];
                if !inner.starts_with("예시") {
                    ingredient = inner.to_string();
                    break;
                }
                rest = &after[close + 1..];
            } else {
                break;
            }
        }
        if name_set.contains(&base)
            || efficacy_set.contains(&efficacy)
            || (!ingredient.is_empty() && name_set.contains(&ingredient))
        {
            continue;
        }
        name_set.insert(base);
        if !ingredient.is_empty() {
            name_set.insert(ingredient);
        }
        efficacy_set.insert(efficacy);
        picked.push((*drug).clone());
        if picked.len() >= limit {
            break;
        }
    }
    picked
}

/// 근거: 설명서 효능 첫 문장 원문 (바꾸거나 줄이지 않는다).
pub fn efficacy_quote(drug: &SymptomDrug) -> String {
    _first_sentence(&drug.efficacy)
}

/// 근거: 설명서 주의사항·상호작용에서 술(음주) 이야기가 있는 첫 문장 원문. 없으면 빈 글.
pub fn alcohol_quote(drug: &SymptomDrug) -> String {
    _split_label(&drug.cautions)
        .into_iter()
        .find(|x| _ALCOHOL_NOTE(x))
        .unwrap_or("")
        .to_string()
}

/// 따옴표 + 받침에 맞춘 주격 조사 ("'졸음'이", "'피로'가").
pub fn _quoted_subject(word: &str) -> String {
    let last = word.chars().last().unwrap_or(' ');
    let particle = if ('가'..='힣').contains(&last) && !(last as u32 - 0xAC00).is_multiple_of(28)
    {
        "이"
    } else {
        "가"
    };
    format!("'{word}'{particle}")
}

// AI가 검색어에 적어도 증상 낱말이 아닌 말
static _NOT_TERM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:약|약품|증상|추천|효능|효과|치료|완화|관련|필요|좋은)$").expect("정규식 오류")
});
static _TERM_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[가-힣]{2,8}").expect("정규식 오류"));

/// AI가 적은 검색어를 구절 그대로 (예: '눈의 피로'). 사전 낱말만 뽑으면 '피로'가 되어 영양제가 나온다. 쓸 수 없으면 빈 글.
pub fn symptom_phrase(query: &str) -> String {
    static TRAIL_YAK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s*약$").expect("정규식 오류"));
    static HANGUL_SP: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[가-힣 ]+$").expect("정규식 오류"));
    let phrase = TRAIL_YAK.replace_all(query.trim(), "").to_string();
    let len = phrase.chars().count();
    if (2..=12).contains(&len) && !_NOT_TERM.is_match(&phrase) && HANGUL_SP.is_match(&phrase) {
        phrase
    } else {
        String::new()
    }
}

/// 도구의 검색 낱말: AI가 적은 검색어를 사전으로 바꾸고, 사전에 없으면 AI가 적은 낱말을 그대로 쓴다
/// (AI가 '눈이 침침해' → '눈의 피로'처럼 해석). 검색어가 비면 질문을 사전으로 본다.
///
/// AI가 엉뚱한 낱말을 적어도 식약처 효능에 그 낱말이 적힌 약만 나온다 (지어낸 약은 나올 수 없다).
pub fn symptom_query_terms(query: &str, question: &str) -> Vec<String> {
    let terms = symptom_terms(query);
    if !terms.is_empty() {
        return terms;
    }
    // AI가 사전에 없는 낱말('아픔')을 적었는데 질문에 사전 낱말(인후통·발열)이 있으면 질문을 쓴다.
    // 질문에도 없으면('눈이 침침' → AI 해석 '눈의 피로') AI가 적은 낱말을 그대로 쓴다
    if !symptom_terms(question).is_empty() {
        return symptom_terms(question);
    }
    // 몸 부위·꾸밈말('눈이', '너무')은 증상 낱말이 아니다 (원본 dict.fromkeys처럼 순서대로 중복을 뺀다)
    let mut terms: Vec<String> = Vec::new();
    for m in _TERM_WORD.find_iter(query) {
        let w = m.as_str().to_string();
        if !_NOT_TERM.is_match(&w) && !_FILLER_WORD.is_match(&w) && !terms.contains(&w) {
            terms.push(w);
        }
    }
    terms.truncate(SYMPTOM_TERM_MAX);
    if terms.is_empty() {
        symptom_terms(question)
    } else {
        terms
    }
}

/// '식약처 e약은요에서 효능에 '두통'이 적힌 약' / C 방식은 '…에서 효능 글이 '두통'과 잘 맞는 약'.
pub fn _found_what(
    where_: &str,
    section: &str,
    terms: &[String],
    shown: &str,
    matched: &str,
) -> String {
    if matched == "적힌" {
        return format!("{where_}에서 {section}에 {shown} 적힌 약");
    }
    let word = terms.join("·");
    let last = word.chars().last().unwrap_or('가');
    let josa = if ('가'..='힣').contains(&last) && !(last as u32 - 0xAC00).is_multiple_of(28) {
        "과"
    } else {
        "와"
    };
    format!("{where_}에서 {section} 글이 '{word}'{josa} 잘 맞는 약")
}

/// AI에게 넘길 도구 결과: 찾은 약과 효능 원문 (+ 술 이야기면 음주 주의 원문, 상담만 안내하는 증상의 안내).
pub fn symptom_observation(
    terms: &[String],
    drugs: &[SymptomDrug],
    question: &str,
    consult: &[String],
) -> String {
    symptom_observation_full(
        terms,
        drugs,
        question,
        consult,
        "식약처 e약은요",
        "효능",
        "적힌",
    )
}

/// AI에게 넘길 도구 결과 (C 방식 자리 옮김용): where·section·matched를 바꿔 쓴다.
///
/// where·section·matched: C 방식(우리 약 데이터의 그 항목 + 리랭커)이면 '우리 약 데이터 … 맞는' 식으로 바꿔 쓴다.
pub fn symptom_observation_full(
    terms: &[String],
    drugs: &[SymptomDrug],
    question: &str,
    consult: &[String],
    where_: &str,
    section: &str,
    matched: &str,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    if !terms.is_empty() {
        let shown = _quoted_subject(&terms.join("·"));
        if !drugs.is_empty() {
            lines.push(format!(
                "{} {}개:",
                _found_what(where_, section, terms, &shown, matched),
                drugs.len()
            ));
            for d in drugs {
                lines.push(format!("- {}: {}", d.name, efficacy_quote(d)));
            }
        } else {
            lines.push(format!("{where_}에서 {section}에 {shown} 적힌 약을 찾지 못함. 약 이름을 말하지 말고 약사 상담을 권한다."));
        }
    }
    if _ALCOHOL(question) {
        for d in drugs {
            let q = alcohol_quote(d);
            if !q.is_empty() {
                lines.push(format!("- {} 설명서의 음주 주의: {q}", d.name));
            }
        }
    }
    lines.extend(consult.iter().cloned());
    lines.join("\n")
}

/// AI 답 아래에 규칙이 붙이는 근거: 약마다 설명서 효능 원문, 고른 기준, 음주 주의 원문, 상담만 안내하는 증상의 안내.
///
/// AI가 약을 빠뜨리거나 효능을 바꿔 말해도 원문 근거는 그대로 보인다.
pub fn symptom_evidence(
    terms: &[String],
    drugs: &[SymptomDrug],
    question: &str,
    consult: &[String],
) -> String {
    symptom_evidence_full(
        terms,
        drugs,
        question,
        consult,
        "식약처 e약은요",
        "효능",
        "",
        "적힌",
        true,
        true,
    )
}

/// AI 답 아래에 규칙이 붙이는 근거 (C 방식 자리 옮김용): where·section·basis·matched·quotes·closing을 바꿔 쓴다.
///
/// quotes=false면 원문 목록 대신 약 이름 한 줄만 — 원문은 근거 카드에서 본다.
/// closing=false면 끝의 정해진 안내를 붙이지 않음 — 그 말은 AI가 답 지시대로 쓴다.
#[allow(clippy::too_many_arguments)]
pub fn symptom_evidence_full(
    terms: &[String],
    drugs: &[SymptomDrug],
    question: &str,
    consult: &[String],
    where_: &str,
    section: &str,
    basis: &str,
    matched: &str,
    quotes: bool,
    closing: bool,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !terms.is_empty() {
        let shown = _quoted_subject(&terms.join("·"));
        if !drugs.is_empty() {
            let found = _found_what(where_, section, terms, &shown, matched);
            let listed = if quotes {
                format!(
                    "**근거** {found}이에요. 따옴표 안은 설명서 원문이고, 고르는 건 약사와 상의하세요.\n"
                ) + &drugs
                    .iter()
                    .map(|d| format!("- **{}** — {section} 원문: “{}”", d.name, efficacy_quote(d)))
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                format!(
                    "**근거** {found}이에요: {}. {section} 원문은 근거 카드를 누르면 볼 수 있어요.",
                    drugs
                        .iter()
                        .map(|d| format!("**{}**", d.name))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            parts.push(listed);
            parts.push(if basis.is_empty() {
                format!(
                    "**고른 기준** 효능 첫 문장에 {shown} 직접 적힌 약 중 그 증상을 위한 약을 먼저 골랐어요\
                    (감기약처럼 여러 증상 중 하나이거나 원인이 붙은 약은 뒤로). 근거 카드를 누르면 설명서 전체를 볼 수 있어요."
                )
            } else {
                basis.to_string()
            });
        } else {
            parts.push(format!(
                "{where_}에서 {section}에 {shown} 적힌 약을 찾지 못했어요. \
                약국에서 약사에게 증상을 말하고 상담해 보세요. 증상이 계속되거나 심해지면 병원에 가 보세요."
            ));
        }
    }
    if !drugs.is_empty() && _ALCOHOL(question) {
        // 같은 주의 문장('매일 세 잔 이상 …')은 약 이름을 묶어 한 번만 보인다 (띄어쓰기만 다른 것도 같은 문장)
        static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s").expect("정규식 오류"));
        let mut grouped: HashMap<String, (Vec<String>, String)> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        for d in drugs {
            let q = alcohol_quote(d);
            if q.is_empty() {
                continue;
            }
            let key = WS.replace_all(&q, "").to_string();
            if !grouped.contains_key(&key) {
                order.push(key.clone());
            }
            let entry = grouped.entry(key).or_insert((Vec::new(), q.clone()));
            entry.0.push(d.name.clone());
        }
        let mut note = "술을 마신 상태라면 약을 먹기 전에 약사에게 먼저 물어보세요.".to_string();
        if terms.iter().any(|t| _PAIN_TERMS.contains(&t.as_str())) {
            note = ALCOHOL_PAINKILLER_NOTE.to_string();
        }
        if !grouped.is_empty() {
            let cited: Vec<String> = order
                .iter()
                .map(|k| {
                    let (names, q) = &grouped[k];
                    format!("- **{}** — 주의 원문: “{q}”", names.join("·"))
                })
                .collect();
            note = format!("{note}\n**설명서의 술(음주) 주의**\n{}", cited.join("\n"));
        }
        // 술 이야기는 근거 목록보다 먼저 보인다 (약 목록을 보고 바로 먹지 않도록)
        parts.insert(0, note);
    }
    parts.extend(consult.iter().cloned());
    if _LASTING.is_match(question) {
        parts.push(LASTING_NOTE.to_string());
    }
    if !drugs.is_empty() && closing {
        parts.push(SYMPTOM_CONSULT.to_string());
    }
    parts.join("\n\n")
}

// 먹으라고 권하는 말 ('A, B 등을 복용해 보세요', 'A 중 하나를 드셔 보세요') — 증상 답은 소개만 한다
/// 먹으라고 권하는 말.
pub static _TRY_IT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\s*(?:중\s*(?:에서\s*)?하나를|등을|을|를)\s*(?:복용|사용|구입|구매)?\s*(?:해|하여|드셔|먹어|사용해|드시거나)?\s*(?:보세요|보시는\s*(?:것도|걸)\s*좋아요|볼\s*수\s*있어요|드세요|복용하세요|사용하세요)",
    )
    .expect("정규식 오류")
});

// 약 이름 없이 먹으라고 권하는 문장 (실측: '약사와 상담 후 복용해 보세요.', '의사 또는 약사와 상의 후 복용하는 것이 좋습니다.')
static _URGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:복용|사용|드셔|먹어)\s*(?:해\s*)?보(?:세요|시는|시길|시기)|복용하세요|드세요|드시면\s*돼요|드셔도\s*돼요|(?:복용|사용)하(?:는\s*(?:것이|게)|시는\s*(?:것이|게))\s*좋|(?:먹|드시)는\s*(?:것이|게)\s*좋|(?:상의|상담)\s*(?:후|하고|하신\s*뒤)\s*(?:복용|드|드셔|먹)",
    )
    .expect("정규식 오류")
});
// 찾은 약 중 하나를 골라 주는 문장 (실측: LFM3 '이 중 두통이나 열이 있는 경우 크로낙정이나 아나리바정이 좋을 것 같아요').
// 제품명과 함께 있을 때만 본다. '어떤 약이 적합한지 약사와 상담해 보세요'처럼 약사·의사에게 넘기는 문장은 그대로
static _PICK_BASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"좋을\s*것\s*같|좋습니다|추천|적합|괜찮을\s*것\s*같|나을\s*것\s*같|낫습니다|나아요")
        .expect("정규식 오류")
});
static _PICK_LIKE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s좋아요").expect("정규식 오류"));
static _ASK_EXPERT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"약사|의사|상의|상담").expect("정규식 오류"));

/// 약을 고르는 말인지. '좋아요' 앞 글자가 '는·게'이면(약사·의사에게 넘기는 문장) 고르는 말로 보지 않는다
/// (원본 `(?<![는게])\s좋아요`의 후방탐색을 직접 검사로 바꿈).
fn _pick_hit(sentence: &str) -> bool {
    if _PICK_BASE.is_match(sentence) {
        return true;
    }
    for m in _PICK_LIKE.find_iter(sentence) {
        let before = sentence[..m.start()].chars().next_back();
        if before != Some('는') && before != Some('게') {
            return true;
        }
    }
    false
}

fn _picks_drug(sentence: &str) -> bool {
    _pick_hit(sentence) && _PRODUCT_WORD_HIT(sentence) && !_ASK_EXPERT.is_match(sentence)
}

/// 증상으로 찾은 약은 소개만 하고 권하지 않는다.
///
/// 'A, B 등을 복용해 보세요' → 'A, B 등이 있어요'. 약 이름 없이 권하기만 하는 문장('상담 후 복용해 보세요'),
/// 찾은 약 중 하나를 골라 주는 문장('크로낙정이나 아나리바정이 좋을 것 같아요')은 뺀다.
pub fn to_introduction(reply: &str) -> String {
    let reply = _TRY_IT
        .replace_all(reply, " 등이 있어요")
        .to_string()
        .replace("등 등이", "등이");
    let mut kept = String::new();
    for (sentence, gap) in _split_gap(&reply) {
        if !_URGE.is_match(&sentence) && !_picks_drug(&sentence) {
            kept.push_str(&sentence);
            kept.push_str(&gap);
        }
    }
    static MANY_NL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").expect("정규식 오류"));
    MANY_NL.replace_all(&kept, "\n\n").trim().to_string()
}

/// 문장·뒤 구분(띄어쓰기·문단 줄바꿈)을 나눈 뒤, 빼는 문장은 구분째 뺀다 (문단이 한 줄로 붙지 않게).
/// 원본 `re.split(r"((?<=[.!?])[ \t]+|\n+)", …)`의 후방탐색을 직접 검사로 바꾼 것이다.
fn _split_gap(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut sent_start = 0;
    let mut prev: Option<char> = None;
    let mut i = 0;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut k = 0;
    while k < chars.len() {
        let (pos, ch) = chars[k];
        let is_break =
            ch == '\n' || (matches!(prev, Some('.' | '!' | '?')) && (ch == ' ' || ch == '\t'));
        if is_break {
            // 구분 끝까지 묶는다 (공백 묶음 또는 개행 묶음 — 원본 `[ \t]+|\n+`과 같게)
            let mut end = pos + ch.len_utf8();
            let mut t = k + 1;
            while t < chars.len()
                && ((ch != '\n' && (chars[t].1 == ' ' || chars[t].1 == '\t'))
                    || (ch == '\n' && chars[t].1 == '\n'))
            {
                end = chars[t].0 + chars[t].1.len_utf8();
                t += 1;
            }
            k = t;
            out.push((
                text[sent_start..pos].to_string(),
                text[pos..end].to_string(),
            ));
            sent_start = end;
            prev = None;
            i = end;
            continue;
        }
        prev = Some(ch);
        k += 1;
    }
    out.push((text[sent_start..].to_string(), String::new()));
    let _ = i;
    out
}

// 제품명처럼 보이는 낱말 (제형으로 끝남). 목록에 없는 약을 AI가 말하면 그 문장을 뺀다
static _PRODUCT_WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"([가-힣A-Za-z0-9]{2,}(?:정|캡슐|시럽|액|산|과립|환|연고|크림|겔|패취|패치|좌약))(?:은|는|이|가|을|를|도|와|과|의|에|으로|로|이나|나|만)?",
    )
    .expect("정규식 오류")
});

/// 제품명처럼 보이는 낱말들. 뒤에 한글이 오면 제품명이 아니다 (원본 `(?![가-힣])` 전방탐색 대체).
fn _product_words(sentence: &str) -> Vec<String> {
    let mut out = Vec::new();
    for cap in _PRODUCT_WORD.captures_iter(sentence) {
        let whole_end = cap.get(0).unwrap().end();
        if sentence[whole_end..].chars().next().is_some_and(_is_hangul) {
            continue;
        }
        out.push(cap[1].to_string());
    }
    out
}

#[allow(non_snake_case)] // Python 이름 그대로 (계약 동결)
fn _PRODUCT_WORD_HIT(sentence: &str) -> bool {
    !_product_words(sentence).is_empty()
}

/// 찾은 약 목록에 없는 제품명이 든 문장을 뺀다 (AI가 결과 밖의 약을 권하지 않게).
pub fn drop_unlisted_drugs(reply: &str, names: &[String]) -> String {
    let squashed: Vec<String> = names
        .iter()
        .map(|n| n.split_whitespace().collect())
        .collect();
    let listed = |word: &str| {
        squashed
            .iter()
            .any(|n| n.contains(word) || n.starts_with(word))
    };
    // 문장과 그 뒤 구분(띄어쓰기·문단 줄바꿈)을 짝으로 두고, 빼는 문장은 구분째 뺀다 (문단이 한 줄로 붙지 않게)
    let mut out = String::new();
    for (sentence, gap) in _split_gap(reply) {
        let words = _product_words(&sentence);
        // 제품명이 하나도 없는 문장은 all()이 True라 그대로 둔다 (원본과 같게)
        if !sentence.trim().is_empty() && words.iter().all(|w| listed(w)) {
            out.push_str(&sentence);
            out.push_str(&gap);
        } else if gap.contains('\n')
            && !out.is_empty()
            && !out.chars().rev().take(2).any(|c| c == '\n')
        {
            out = out.trim_end_matches([' ', '\t']).to_string() + &gap; // 뺀 문장이 문단 끝이었으면 문단 나눔은 남긴다
        }
    }
    out.trim().to_string()
}

// ---------- 할 수 있는 일을 묻는 질문 ----------
// 약 이름도 증상도 없이 서비스가 무엇을 도와주는지 묻는 말이다. 도구를 부르지 않고 정해진 안내로 답한다.

/// 할 수 있는 일 안내 답.
pub const CAPABILITY_REPLY: &str = "U-Fill은 약 이름이나 성분을 물어보시면 효능·용법·부작용·주의사항을 설명서 기준으로 정리해 드려요. \
같이 먹어도 되는 약인지 확인하고, 내 약 목록과 복용 기록 조회, 약 봉투 사진으로 약 찾기, 증상에 쓰는 약 찾기도 도와드려요. \
동물 약은 사람 약과 달라 수의사 상담을 안내해 드려요. \
궁금한 약이 있으면 '○○ 효능 알려줘'처럼 물어봐 주세요.";
// AI 비서·서비스를 가리키는 말
static _CAPABILITY_SELF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(^|[\s.,?!])(너|넌|니|당신|자네|U-?Fill|유필|어시스턴트|비서|챗봇|이\s*앱|이\s*서비스)",
    )
    .expect("정규식 오류")
});
// 앱 자체를 가리키는 말
static _CAPABILITY_APP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"U-?Fill|유필|이\s*앱|이\s*서비스").expect("정규식 오류"));
// 할 수 있는 일을 묻는 말 ('도와줘' 단독 포함 — 약·증상 질문은 아래에서 먼저 거른다)
static _CAPABILITY_VERB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"할\s*수\s*있|도와줘|도와줄|도울|해줄\s*수|자기\s*소개|소개해|어떻게\s*(써|사용|이용|물어)|물어봐")
        .expect("정규식 오류")
});
// '기능'은 문장 맨 앞·서비스 지칭과 함께 있을 때만 할 수 있는 일 질문으로 본다
static _CAPABILITY_FUNC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"기능").expect("정규식 오류"));
static _CAPABILITY_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(뭘|뭐|무엇|어떤|어떻게|도와|기능)").expect("정규식 오류"));
// '이 약 기능 알려줘'처럼 앞 대화를 잇는 약 지칭 — 약 질문이지 할 수 있는 일 질문이 아니다
static _CAPABILITY_PRONOUN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(이|그|저)\s*(약|거|것|게)\b").expect("정규식 오류"));

/// 서비스가 할 수 있는 일을 묻는 질문인지. 약·증상·동물 이야기가 있으면 아니다.
pub fn capability_question(text: &str) -> bool {
    if _CAPABILITY_PRONOUN.is_match(text) {
        return false;
    }
    if _NOT_SYMPTOM.is_match(text)
        || ANIMAL_WORDS.is_match(text)
        || _VAGUE.is_match(text)
        || !symptom_terms(text).is_empty()
    {
        return false;
    }
    static HELPS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"도와주는|도움").expect("정규식 오류"));
    if HELPS.is_match(text) {
        return false;
    }
    static APP_WHAT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"뭐야|뭐니|뭔데|기능|할\s*수\s*있|도와|소개").expect("정규식 오류")
    });
    if _CAPABILITY_APP.is_match(text) && APP_WHAT.is_match(text) {
        return true;
    }
    // 영어 기능 질문 ('what can you do?' — 한국어 낱말이 없어 관련 없음으로 빠지지 않게)
    static EN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)what\s+can\s+you\s+do|what\s+do\s+you\s+do|how\s+(do\s+i|to)\s+use\s+(you|this|the\s+app|ufill)")
            .expect("정규식 오류")
    });
    if EN.is_match(text) {
        return true;
    }
    let has_verb = _CAPABILITY_VERB.is_match(text);
    static FUNC_START: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*(기능|뭘|뭐|무엇|어떤|어떻게)").expect("정규식 오류"));
    let has_func = _CAPABILITY_FUNC.is_match(text)
        && (FUNC_START.is_match(text)
            || _CAPABILITY_SELF.is_match(text)
            || _CAPABILITY_APP.is_match(text));
    if _CAPABILITY_SELF.is_match(text) {
        static SELF_Q: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"뭐하는|몇\s*살").expect("정규식 오류"));
        return has_verb || has_func || SELF_Q.is_match(text);
    }
    _CAPABILITY_START.is_match(text) && (has_verb || has_func)
}

// 앱 사용법을 묻는 질문 ('어떻게 등록해?') — 약 질문이 아니라 서비스 기능 쓰는 법을 묻는 말이다.
// 약 이름이 있어도 사용법 안내가 답이다 ('타이레놀 어떻게 등록해?'도 등록 방법이 답 — 약 검색으로 가면 사용법을 놓친다).
// '어떻게 먹어?'처럼 먹는 법(약 용법)을 묻는 말은 약 질문이라 걸리지 않는다.
/// 앱에 넣는 말.
pub static _USAGE_VERB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"등록|추가|넣기|넣어|올리기|올려").expect("정규식 오류"));
/// 방법을 묻는 말.
pub static _USAGE_HOW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"어떻게|어떡해|방법|어디서|어디에").expect("정규식 오류"));
// 영어 사용법 질문 ('how to add my pill?' — 한국어 낱말이 없어 관련 없음으로 빠지지 않게)
static _USAGE_VERB_EN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)add|register|registration|save|upload|enroll").expect("정규식 오류")
});
static _USAGE_HOW_EN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)how\s+(to|do\s+i|can\s+i)|where\s+(do\s+i|can\s+i|to)").expect("정규식 오류")
});

/// 앱 기능 쓰는 법을 묻는 질문인지. 약·증상·동물 이야기가 있으면 아니다.
pub fn usage_question(text: &str) -> bool {
    if _CAPABILITY_PRONOUN.is_match(text) {
        return false;
    }
    // '내 약'은 빼지 않는다 ('내 약 어떻게 등록해?'도 사용법 질문이다)
    if ANIMAL_WORDS.is_match(text) || _VAGUE.is_match(text) || !symptom_terms(text).is_empty() {
        return false;
    }
    if _USAGE_HOW_EN.is_match(text) && _USAGE_VERB_EN.is_match(text) {
        return true;
    }
    _USAGE_VERB.is_match(text) && _USAGE_HOW.is_match(text)
}

// AI가 '관련 없음(none)'으로 봤고, 아래 낱말이 하나도 없고, 우리 약 DB에도 그 이름의 약이 없을 때만 검색 없이 안내한다.
// 낱말 목록은 넉넉하게 잡는다 — 걸리면 예전처럼 약 정보를 찾을 뿐이라 틀려도 안전한 쪽
static _HEALTH_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"약|먹|마시|마셔|복용|부작용|효능|효과|용법|용량|처방|병원|의사|약사|진료|진단|증상|통증|열|기침|감기|임신|임산|수유|알레르기|건강|몸|병|치료|수술|주사|혈압|혈당|당뇨|영양|비타민|피|잠|수면|다이어트|살|술|음식|성분|캡슐|정제|시럽|연고|파스|안약|백신|접종|검사|흡연|담배|운동|스트레스|우울|불안",
    )
    .expect("정규식 오류")
});
// 앞 대화를 잇는 말 ('그럼 어떻게 해야 돼?') — 앞 답변이 약 이야기였을 수 있다
static _FOLLOW_UP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"그럼|그러면|그거|그건|그게|그걸|이거|이건|이게|이걸|그\s*약|아까|위에|방금|그래서|왜|어떻게|어때|다시")
        .expect("정규식 오류")
});
/// 관련 없음 안내 답.
pub const OFF_TOPIC_REPLY: &str = "U-Fill은 약과 건강 정보만 도와드릴 수 있어요. \
약 이름을 물으신 거라면 '○○ 효능 알려줘'처럼 다시 물어봐 주세요. 몸 상태를 말씀해 주셔도 찾아 드릴게요.";

/// 약·건강 낱말이 하나도 없는 질문 (규칙의 1차 판단 — AI 판단·우리 약 DB 확인과 함께 쓴다).
///
/// first: 대화의 첫 질문인지. 이어지는 질문이면 '그럼·왜' 같은 잇는 말이 있을 때 아니라고 본다.
pub fn off_topic_question(text: &str, first: bool) -> bool {
    if _HEALTH_WORDS.is_match(text)
        || ANIMAL_WORDS.is_match(text)
        || _VAGUE.is_match(text)
        || !symptom_terms(text).is_empty()
    {
        return false;
    }
    first || !_FOLLOW_UP.is_match(text)
}

// 진료정보(심평원 PDF)를 내 정보에 넣고 싶다는 요청: 채팅에서 가져오지 않고 가져오기 화면으로 안내한다.
// 파일 비밀번호(생년월일)는 브라우저에서만 쓰고 민감정보 동의도 사용자가 직접 해야 해서 AI가 대신할 수 없다.
/// 가져오기 화면 안내 답.
pub const RECORD_IMPORT_REPLY: &str = "약이나 진료 기록은 채팅이 아니라 '내 정보' 화면에서 넣을 수 있어요. \
약을 직접 적으려면 '내 정보', 심평원 '내 진료정보 열람' PDF를 넣으려면 '진료정보 가져오기'를 눌러 주세요. \
PDF 파일과 생년월일은 브라우저에서만 쓰고 서버로 보내지 않아요.\n\n\
넣은 뒤에는 채팅에서 '내 약 알려줘', '최근에 받은 약은 언제 받았어?'처럼 물어보시면 돼요.";
// 무엇을 넣는지: 진료·처방 기록, 심평원, PDF
static _RECORD_SOURCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)진료\s*(?:정보|기록|내역)|기본\s*진료|처방\s*(?:조제|기록|내역)|투약\s*(?:기록|내역)|심평원|심사평가원|pdf")
        .expect("정규식 오류")
});
// 넣는 말 ('저장된·등록된'처럼 이미 된 것은 뺌)
const _PUT_IN: &str = r"넣(?:고|을|어|으|는)|저장\s*(?:하|해|할)|올리|올려|올릴|등록\s*(?:하|해|할)|추가\s*(?:하|해|할)";
static _RECORD_PUT: LazyLock<Regex> = LazyLock::new(|| Regex::new(_PUT_IN).expect("정규식 오류"));
static _RECORD_FETCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"가져\s*(?:오|와|올)|불러\s*(?:오|와|올)").expect("정규식 오류"));
// 내 정보'에' 넣는다 — '내 정보에 있는 약'처럼 읽는 질문은 넣는 말이 없어 걸리지 않는다
static _MY_INFO_PUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"내\s*정보\s*(?:에|로)\s*(?:\S+\s*)?(?:{_PUT_IN})"
    ))
    .expect("정규식 오류")
});
// 이미 넣은 기록을 묻는 말 ('진료 기록 가져와서 언제 갔는지 알려줘')
static _RECORD_ASK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"알려|보여|언제|무슨|뭐|어떤|있어|있나|확인").expect("정규식 오류")
});

/// 진료정보를 내 정보에 넣고 싶다는 요청이면 True. 기록 내용을 묻는 질문은 False (내 기록 도구가 답함).
pub fn wants_record_import(text: &str) -> bool {
    if _MY_INFO_PUT.is_match(text) {
        return true;
    }
    if !_RECORD_SOURCE.is_match(text) {
        return false;
    }
    if _RECORD_PUT.is_match(text) {
        return true;
    }
    _RECORD_FETCH.is_match(text) && !_RECORD_ASK.is_match(text)
}

static _KEYWORD_SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[,\s·/]+").expect("정규식 오류"));

/// 설명서 글에서 찾을 말(AI가 질문 정리로 정한 낱말)이 나온 곳만 앞뒤 width글자씩 원문 그대로 (최대 limit곳).
///
/// 부작용·주의사항 질문에 약마다 글 전체를 넘기면 AI가 수십 개 부작용 목록을 통째로 옮기다 답 한도에서 끊겼음.
/// 무엇을 찾을지는 AI가 정하고 코드는 그 말이 있는 곳만 잘라 준다. 없으면 빈 목록.
pub fn keyword_excerpts(text: &str, keywords: &str, width: usize, limit: usize) -> Vec<String> {
    let words: Vec<Vec<char>> = _KEYWORD_SPLIT
        .split(keywords)
        .filter(|w| w.chars().count() >= 2)
        .map(|w| w.chars().collect())
        .collect();
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    // 원본은 글자 자리(char 기준)로 자른다 (`m.start() - width`).
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for word in &words {
        let mut i = 0;
        while i + word.len() <= n && spans.len() < limit {
            if chars[i..i + word.len()] == word[..] {
                let s = i.saturating_sub(width);
                let e = (i + word.len() + width).min(n);
                // 겹치는 곳은 건너뛴다 (원본은 바로 앞 구간하고만 견준다).
                if spans.last().is_none_or(|last| s > last.1) {
                    spans.push((s, e));
                }
            }
            i += 1;
        }
        if spans.len() >= limit {
            break;
        }
    }
    spans.sort();
    spans
        .iter()
        .map(|(s, e)| {
            let body: String = chars[*s..*e].iter().collect();
            let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
            format!(
                "{}{}{}",
                if *s > 0 { "…" } else { "" },
                body,
                if *e < n { "…" } else { "" }
            )
        })
        .collect()
}

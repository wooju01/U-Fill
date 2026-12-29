//! 말투: 목록·굵은 글씨 풀기, 해요체 바꾸기, 문단 나누기.
//!
//! `backend/app/rules/chat_guard/tone.py`를 그대로 옮긴다.
//
// REGEX-NOTE: `regex`는 게으른 수량자·전방탐색을 못 써서 아래 패턴은 뜻을 살려 바꿨다.
// - `_BOLD`: 게으른 `(.+?)` 대신 별표·줄바꿈을 뺀 `([^*\n]+)`을 쓴다.
// - 경계용 전방탐색(`_END`·`_SENT_END`): 경계 글자까지 함께 묶어 매치한 뒤 되붙인다
//   (`_ENDINGS`·`_IPNIDA`·`_BANMAL_*`·`_PLAIN_DA`·`_PLAIN_MORE`). `_END`·`_SENT_END`
//   상수 자체는 파이썬 원문 그대로 둔다.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::text::{_has_batchim, _sentence_parts, mentions_name};

// 줄 앞의 목록 기호 (*, -, •, 1.) 와 굵은 글씨 표시
pub static _LIST_MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[*\-•]|\d+[.)])\s+").unwrap());
pub static _BOLD: LazyLock<Regex> = LazyLock::new(|| {
    // 줄바꿈은 파이썬 `.`과 같이 빼고 본다.
    Regex::new("\\*\\*([^*\\n]+)\\*\\*").unwrap()
});
// 굵은 글씨·목록을 정리하고도 남은 별표 (기울임 '*…*', 문장으로 나뉘어 짝을 잃은 별표).
// 실측: LFM3가 '*설명서에는 … 적혀 있어요.*'처럼 기울임을 써서 별표가 그대로 보임
pub static _STRAY_STAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*+").unwrap());
// 문장이 이미 끝났는지 (마침표·물음표·느낌표, 닫는 괄호·따옴표 뒤도)
pub static _SENTENCE_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[.!?。][)\]"'”’]*$"#).unwrap());

/// 목록·굵은 글씨로 된 답변을 이어진 문장으로 바꾼다. 목록이 없으면 그대로 돌려준다.
pub fn flatten_markdown(reply: &str) -> String {
    let text = _BOLD.replace_all(reply, "$1").into_owned();
    let lines: Vec<String> = text.lines().map(|line| line.trim().to_string()).collect();
    if !lines.iter().any(|line| _LIST_MARK.is_match(line)) {
        return _STRAY_STAR.replace_all(&text, "").into_owned();
    }
    let lines: Vec<String> = lines.into_iter().filter(|line| !line.is_empty()).collect();
    let mut parts = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let is_item = _LIST_MARK.is_match(line);
        let mut line = _LIST_MARK.replace_all(line, "").trim().to_string();
        // '다음과 같습니다:'처럼 목록을 여는 문장의 콜론은 마침표로
        if line.ends_with(':') {
            line.pop();
            line.push('.');
        } else if is_item && !_SENTENCE_END.is_match(&line) {
            // 끝맺지 않은 목록 항목: 다음 줄도 항목이면 쉼표, 아니면 마침표로 닫는다.
            // 그냥 이어 붙이면 항목들과 다음 문장이 한 문장이 되어 나열 검사가 문장째 뺀다
            // (실측 LFM3: '- 타론캡슐(…)' 줄들 뒤의 '추가 정보가…'까지 한 문장 → 약 목록이 통째로 빠짐)
            let following = lines.get(i + 1).map(|s| s.as_str()).unwrap_or("");
            if _LIST_MARK.is_match(following) {
                line.push(',');
            } else {
                line.push('.');
            }
        }
        parts.push(line);
    }
    _STRAY_STAR.replace_all(&parts.join(" "), "").into_owned()
}

// '~습니다'체 → '~요'체. 흔하고 바꿔도 뜻이 같은 어미만 바꾼다 (다릅니다·높습니다처럼 불규칙한 것은 그대로)
pub const _ENDINGS: &[(&str, &str)] = &[
    ("하시기 바랍니다", "하세요"),
    ("시기 바랍니다", "세요"),
    ("십시오", "세요"),
    ("있습니다", "있어요"),
    ("없습니다", "없어요"),
    ("않습니다", "않아요"),
    ("좋습니다", "좋아요"),
    // 실측: '술을 마시고 머리가 아플 때 먹는 약은 다음과 같습니다.'
    ("같습니다", "같아요"),
    ("겠습니다", "겠어요"),
    ("했습니다", "했어요"),
    ("였습니다", "였어요"),
    ("었습니다", "었어요"),
    ("았습니다", "았어요"),
    ("받습니다", "받아요"),
    ("드립니다", "드려요"),
    ("됩니다", "돼요"),
    ("합니다", "해요"),
    ("줍니다", "줘요"),
    ("납니다", "나요"),
];
// 전방탐색 원문 그대로 (러스트 이식에서는 경계 글자까지 묶어 되붙인다).
pub const _END: &str = r"(?=[\s.,!?)]|$)";
pub static _IPNIDA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([가-힣])입니다([\s.,!?)]|$)").unwrap());

// 반말로 끝난 문장 ('~약이야.', '~있어.') — 반말로 물으면 4B가 따라서 반말로 답한다 (실측: '나프록센 성분의 약이야.')
// 물음표로 끝난 말은 되묻는 말이라 그대로 둔다 ('마셔도 돼?'를 '마셔도 돼요?'로 바꾸면 단정 문장처럼 보인다)
pub const _SENT_END: &str = r"(?=[.!]|\s*$)";
pub static _BANMAL_IYA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)([가-힣])이야([.!]|\s*$)").unwrap());
pub static _BANMAL_YA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)([가-힣])야([.!]|\s*$)").unwrap());
pub static _BANMAL_EO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)(있어|없어|돼|해|좋아|않아|같아|봐|줘)([.!]|\s*$)").unwrap());
// '~다'로 끝난 평서문 (실측: 프롬프트의 '확인된 경고가 없다'를 그대로 베껴 '확인된 경고가 없다.'로 답함)
pub static _PLAIN_DA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)(없|있|된|않|좋|한)다([.!]|\s*$)").unwrap());
pub const _PLAIN_DA_TO: &[(&str, &str)] = &[
    ("없", "없어요"),
    ("있", "있어요"),
    ("된", "돼요"),
    ("않", "않아요"),
    ("좋", "좋아요"),
    ("한", "해요"),
];

// 설명서 말투 '~었다·~는다' (실측: AI가 허가정보를 그대로 옮겨 '…입증되었다.', '…병용하지 않는다.', '…영향을 미친다.')
fn _more_ssieot(m: &Captures) -> String {
    let head: &str = &m[1];
    let tail: &str = &m[2];
    let ch = head.chars().next().unwrap();
    // ㅆ 받침 + 다 ('되었다·했다·갔다·그랬다') → '~어요'
    if (ch as i32 - 0xAC00).rem_euclid(28) == 20 {
        format!("{head}어요{tail}")
    } else {
        format!("{head}다{tail}")
    }
}

// 아래 `_more_*` 함수들은 고정 바꿀말이라 경계만 되붙인다.
fn _more_haeyo(m: &Captures) -> String {
    format!("해요{}", &m[1])
}

fn _more_anaayo(m: &Captures) -> String {
    format!("않아요{}", &m[1])
}

fn _more_eopseoyo(m: &Captures) -> String {
    format!("없어요{}", &m[1])
}

fn _more_michyeoyo(m: &Captures) -> String {
    format!("미쳐요{}", &m[1])
}

fn _more_natanayo(m: &Captures) -> String {
    format!("나타나요{}", &m[1])
}

fn _more_saenggyeoyo(m: &Captures) -> String {
    format!("생겨요{}", &m[1])
}

fn _more_geollyeoyo(m: &Captures) -> String {
    format!("걸려요{}", &m[1])
}

fn _more_jwoyo(m: &Captures) -> String {
    format!("줘요{}", &m[1])
}

fn _more_geoyeyo(m: &Captures) -> String {
    format!("거예요{}", &m[1])
}

fn _more_yeoyo(m: &Captures) -> String {
    let head: &str = &m[1];
    let tail: &str = &m[2];
    format!("{head}여요{tail}")
}

fn _more_kyeoyo(m: &Captures) -> String {
    format!("{}켜요{}", &m[1], &m[2])
}

fn _more_ida(m: &Captures) -> String {
    let head: &str = &m[1];
    let tail: &str = &m[2];
    let ch = head.chars().next().unwrap();
    if _has_batchim(ch) {
        format!("{head}이에요{tail}")
    } else {
        format!("{head}예요{tail}")
    }
}

/// 다듬기 규칙 한 줄 (패턴·바꾸기).
type PlainRule = (Regex, fn(&Captures) -> String);

pub static _PLAIN_MORE: LazyLock<Vec<PlainRule>> = LazyLock::new(|| {
    vec![
        (
            Regex::new(r"(?m)([가-힣])다([.!]|\s*$)").unwrap(),
            _more_ssieot as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)하다([.!]|\s*$)").unwrap(),
            _more_haeyo as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)않는다([.!]|\s*$)").unwrap(),
            _more_anaayo as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)없는다([.!]|\s*$)").unwrap(),
            _more_eopseoyo as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)미친다([.!]|\s*$)").unwrap(),
            _more_michyeoyo as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)나타난다([.!]|\s*$)").unwrap(),
            _more_natanayo as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)생긴다([.!]|\s*$)").unwrap(),
            _more_saenggyeoyo as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)([높늘줄])인다([.!]|\s*$)").unwrap(),
            _more_yeoyo as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)([시걸])킨다([.!]|\s*$)").unwrap(),
            _more_kyeoyo as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)걸린다([.!]|\s*$)").unwrap(),
            _more_geollyeoyo as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)준다([.!]|\s*$)").unwrap(),
            _more_jwoyo as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)것이다([.!]|\s*$)").unwrap(),
            _more_geoyeyo as fn(&Captures) -> String,
        ),
        (
            Regex::new(r"(?m)([가-힣])이다([.!]|\s*$)").unwrap(),
            _more_ida as fn(&Captures) -> String,
        ),
    ]
});
// '해야.', '먹어야.'처럼 '야'가 '~해야'의 끝인 말은 바꾸지 않는다
pub const _NOT_YA: &[char] = &['해', '어', '아', '워', '와', '려'];

fn _plain_da_to(word: &str) -> &str {
    _PLAIN_DA_TO
        .iter()
        .find(|(k, _)| *k == word)
        .map(|(_, v)| *v)
        .unwrap_or(word)
}

/// 경계 글자까지 묶은 어미 바꾸기 (전방탐색 대신 경계를 되붙인다).
fn _sub_boundary(reply: &str, pattern: &str, old: &str, new: &str) -> String {
    let re = Regex::new(&format!("{}(?:{})", regex::escape(old), pattern)).unwrap();
    re.replace_all(reply, format!("{new}$1")).into_owned()
}

pub fn _soften_banmal(reply: &str) -> String {
    let mut reply = _BANMAL_IYA
        .replace_all(reply, |m: &Captures| format!("{}이에요{}", &m[1], &m[2]))
        .into_owned();
    reply = _BANMAL_YA
        .replace_all(&reply, |m: &Captures| {
            let head: &str = &m[1];
            let tail: &str = &m[2];
            let ch = head.chars().next().unwrap();
            if _NOT_YA.contains(&ch) || _has_batchim(ch) {
                format!("{head}야{tail}")
            } else {
                format!("{head}예요{tail}")
            }
        })
        .into_owned();
    for (pattern, new) in _PLAIN_MORE.iter() {
        reply = pattern
            .replace_all(&reply, |m: &Captures| new(m))
            .into_owned();
    }
    reply = _PLAIN_DA
        .replace_all(&reply, |m: &Captures| {
            format!("{}{}", _plain_da_to(&m[1]), &m[2])
        })
        .into_owned();
    _BANMAL_EO
        .replace_all(&reply, |m: &Captures| format!("{}요{}", &m[1], &m[2]))
        .into_owned()
}

/// '~습니다', '~십시오'·반말로 끝난 말을 친근한 '~요'로 바꾼다 (MedGemma가 해요체 지시를 자주 어김).
pub fn soften_endings(reply: &str) -> String {
    let mut reply = reply.to_string();
    for (old, new) in _ENDINGS {
        reply = _sub_boundary(&reply, r"([\s.,!?)]|$)", old, new);
    }
    // '입니다'는 앞 글자 받침에 따라 '이에요'/'예요' ('약입니다' → '약이에요', '해열제입니다' → '해열제예요')
    reply = _IPNIDA
        .replace_all(&reply, |m: &Captures| {
            let head: &str = &m[1];
            let tail: &str = &m[2];
            let ch = head.chars().next().unwrap();
            if _has_batchim(ch) {
                format!("{head}이에요{tail}")
            } else {
                format!("{head}예요{tail}")
            }
        })
        .into_owned();
    _soften_banmal(&reply)
}

// 문단 나누기: 4B가 답을 한 덩어리로 붙여 써서 읽기 힘들다. 문장의 주제가 바뀌거나 한 문단이 길어지면 줄을 띄운다.
// 앞에서부터 처음 맞는 주제를 쓴다 (상담 안내가 가장 먼저 — '부작용이 나타나면 의사와 상의하세요'는 상담 문단)
pub static _TOPICS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    vec![
        ("상담", Regex::new(r"의사|약사|상담|상의").unwrap()),
        ("상호작용", Regex::new(r"함께|같이|병용|상호작용").unwrap()),
        (
            "부작용",
            Regex::new(r"부작용|이상반응|나타날\s*수").unwrap(),
        ),
        (
            "주의",
            Regex::new(
                r"(?:투여|복용|사용|드시|먹으)(?:하)?(?:면|해서는)\s*안|금기|신중|주의|피하",
            )
            .unwrap(),
        ),
        (
            "효능",
            Regex::new(r"효능|효과|치료|완화|사용(?:돼|되|해|합)").unwrap(),
        ),
    ]
});
pub const PARAGRAPH_MAX_SENTENCES: usize = 3;
pub const PARAGRAPH_GAP: &str = "\n\n";

pub fn sentence_topic(sentence: &str) -> Option<&'static str> {
    _TOPICS
        .iter()
        .find(|(_, re)| re.is_match(sentence))
        .map(|(name, _)| *name)
}

/// 문장을 하나씩 받아 그 문장 앞에 넣을 사이 글자('', ' ', 줄 띄움)를 정한다. 스트리밍과 최종 답변이 같이 쓴다.
///
/// names를 주면(여러 약 질문) 주제 대신 약 이름이 바뀔 때 문단을 나눈다 (약마다 한 문단).
pub struct ParagraphBreaker {
    names: Vec<String>,
    topic: Option<String>,
    count: usize,
}

impl ParagraphBreaker {
    pub fn new(names: &[&str]) -> Self {
        Self {
            names: names.iter().map(|s| s.to_string()).collect(),
            topic: None,
            count: 0,
        }
    }

    pub fn gap_before(&mut self, sentence: &str) -> &'static str {
        let topic: Option<String> = if self.names.is_empty() {
            sentence_topic(sentence).map(|s| s.to_string())
        } else {
            self.names
                .iter()
                .find(|n| mentions_name(sentence, n))
                .cloned()
        };
        let gap = if self.count == 0 {
            ""
        } else if self.count >= PARAGRAPH_MAX_SENTENCES
            || (topic.is_some() && self.topic.is_some() && topic != self.topic)
        {
            PARAGRAPH_GAP
        } else {
            " "
        };
        if gap == PARAGRAPH_GAP {
            self.topic = None;
            self.count = 0;
        }
        if self.topic.is_none() {
            self.topic = topic;
        }
        self.count += 1;
        gap
    }
}

/// 답변을 주제별(여러 약이면 약별) 짧은 문단(최대 3문장)으로 나눈다.
pub fn paragraphize(reply: &str, names: &[&str]) -> String {
    let mut breaker = ParagraphBreaker::new(names);
    let sentences: Vec<String> = _sentence_parts(reply)
        .into_iter()
        .step_by(2)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    sentences
        .iter()
        .map(|s| format!("{}{}", breaker.gap_before(s), s))
        .collect()
}

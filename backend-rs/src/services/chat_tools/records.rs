//! 내 약·내 기록(날짜 목록, 날짜별 약·진찰·메모).
//!
//! Python `services/chat_tools/records.py`의 대응이다.
//!
//! 달라진 점: 효능을 식약처에서 찾을 때 파이썬은 스레드풀로 동시에 부르고
//! 전체 8초까지 기다린다. 여기는 순차로 부르되, 8초가 지나면 더 찾지 않는다.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use chrono::Local;
use regex::Regex;

use crate::rules::chat_guard::drug_link;
use crate::schemas::care_visits::CareVisit;
use crate::schemas::chat::RecordSource;
use crate::schemas::date_memos::DateMemo;
use crate::schemas::medications::Medication;

use super::base::{ToolContext, ToolResult, loose_rules};
use super::labels::narcotic_label;

// 약마다 붙이는 효능 한 줄의 최대 길이 (약이 많아도 결과가 너무 길어지지 않게).
const _EFFICACY_LIMIT: usize = 60;

// 효능을 식약처에서 찾을 때 전체 기다리는 시간 (약마다 순차로 부른다).
const _EFFICACY_WAIT: Duration = Duration::from_secs(8);
static _PAREN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("\\s*\\([^()]*\\)").expect("고정 정규식"));
static _STRENGTH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "(?i)\\s*\\d+(?:\\.\\d+)?\\s*(?:mg|밀리그람|밀리그램|그람|그램|g|mL|ml|밀리리터|mcg|마이크로그램|%)\\s*$",
    )
    .expect("고정 정규식")
});

/// 괄호 속(성분·규격)을 뺀 이름 ('타론캡슐(티로프라미드염산염)' → '타론캡슐').
///
/// 괄호가 겹쳐도 다 뗀다. 짝이 안 맞아 남은 괄호도 그 뒤를 뗀다.
pub fn _plain_name(name: &str) -> String {
    let mut text = name.to_string();
    loop {
        let stripped = _PAREN.replace_all(&text, "").to_string();
        if stripped == text {
            break;
        }
        text = stripped;
    }
    static TRAIL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("\\s*[()].*$").expect("고정 정규식"));
    TRAIL.replace_all(&text, "").trim().to_string()
}

/// 찾기에 쓸 이름: 괄호와 끝의 함량을 뺀다 ('넥시메졸정20mg(…)' → '넥시메졸정').
pub fn _core_name(name: &str) -> String {
    _STRENGTH
        .replace_all(&_plain_name(name), "")
        .trim()
        .to_string()
}

/// 답 아래 근거 카드: 이 목록이 내 정보 기록에서 왔다.
pub fn _record_source(days: &[String], med_count: usize) -> Vec<RecordSource> {
    if med_count == 0 {
        return Vec::new();
    }
    let mut days = days.to_vec();
    days.sort();
    if days.is_empty() {
        // 조제일자 없는 직접 등록 약만 있을 때.
        return vec![RecordSource {
            title: "내 정보 · 내 약".to_string(),
            detail: format!("약 {med_count}개"),
        }];
    }
    if days.len() == 1 {
        let when = _pretty_day(&days[0])
            .split(" (")
            .next()
            .unwrap_or("")
            .to_string();
        return vec![RecordSource {
            title: "내 정보 · 약 받은 기록".to_string(),
            detail: format!("{when} · 약 받은 날 1번 · 약 {med_count}개"),
        }];
    }
    let first = _pretty_day(&days[0])
        .split(" (")
        .next()
        .unwrap_or("")
        .to_string();
    let last = _pretty_day(&days[days.len() - 1])
        .split(" (")
        .next()
        .unwrap_or("")
        .to_string();
    vec![RecordSource {
        title: "내 정보 · 약 받은 기록".to_string(),
        detail: format!(
            "{first} ~ {last} · 약 받은 날 {}번 · 약 {med_count}개",
            days.len()
        ),
    }]
}

/// 효능 한 항목을 짧게: 번호·'이 약은'·'다음 질환에 사용할 수 있다.'·괄호·
/// '~에 사용합니다'를 뗀다.
fn _short_item(line: &str) -> String {
    static HEAD_NUM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^\\d+\\s*[.)]\\s*").expect("고정 정규식"));
    static HEAD_MAIN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^주\\s*효능\\s*[·ㆍ]?\\s*효과\\s*").expect("고정 정규식"));
    static USE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^이\\s*약은\\s*").expect("고정 정규식"));
    static USEABLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new("^다음\\s*질환에\\s*(?:사용할\\s*수\\s*있다|사용한다|사용합니다)\\.?\\s*")
            .expect("고정 정규식")
    });
    static SYMPTOM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^다음\\s*증상을\\s*수반하는\\s*").expect("고정 정규식"));
    static DISEASE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new("^다음\\s*(?:질환|증상)(?:에서의|에\\s*의한|에\\s*대한|의|에)\\s*")
            .expect("고정 정규식")
    });
    static NUM_ITEM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("\\s\\d+\\)\\s").expect("고정 정규식"));
    static TAIL_USE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new("\\s*(?:에|의)\\s*(?:사용합니다|사용한다|사용됩니다|쓰입니다)\\.?$")
            .expect("고정 정규식")
    });
    static COLON_SP: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("\\s*:\\s*").expect("고정 정규식"));
    let mut line = HEAD_NUM.replace(line, "").to_string();
    line = HEAD_MAIN.replace(&line, "").to_string();
    line = USE.replace(&line, "").to_string();
    line = USEABLE.replace(&line, "").to_string();
    line = SYMPTOM.replace(&line, "").to_string();
    line = DISEASE.replace(&line, "").to_string();
    line = _PAREN.replace_all(&line, "").to_string();
    if let Some(at) = line.find('(') {
        // 닫히지 않은 괄호는 그 앞까지.
        line = line[..at].to_string();
    }
    // 첫 문장만 ('뇌전증 1) 단독요법: …' → '뇌전증').
    if let Some(at) = _sentence_end(&line) {
        line = line[..at].to_string();
    }
    if let Some(m) = NUM_ITEM.find(&line) {
        line = line[..m.start()].to_string();
    }
    line = TAIL_USE.replace(&line, "").to_string();
    COLON_SP
        .replace_all(&line, ": ")
        .trim()
        .trim_matches(|c| c == ' ' || c == ',' || c == '.' || c == ':')
        .to_string()
}

/// 첫 문장이 끝나는 바이트 위치 (끝맺음 글자까지). 없으면 `None`.
fn _sentence_end(line: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    for (n, (at, c)) in chars.iter().enumerate() {
        if matches!(c, '.' | '!' | '?' | '。') {
            let next = chars.get(n + 1).map(|(_, c)| *c);
            if next.is_none_or(|c| c.is_whitespace()) {
                return Some(at + c.len_utf8());
            }
        }
    }
    None
}

/// 설명서 효능 글을 한 줄로 짧게.
///
/// 항생제처럼 '○ 유효균종 …' 다음 '○ 적응증 - 중이염 …'으로 적힌 글은 적응증
/// 줄들을 쓴다 (균 이름은 효능이 아님). 번호 항목이 여럿이면 앞 3개까지 잇고,
/// ':'로 끝난 줄은 다음 줄과 잇는다.
pub fn _short_efficacy(body: &str) -> String {
    static ADAPT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^○?\\s*적응증").expect("고정 정규식"));
    static GERM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^○?\\s*유효균종").expect("고정 정규식"));
    static NUMBERED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^\\d+\\s*[.)]").expect("고정 정규식"));
    let lines: Vec<String> = body
        .lines()
        .map(|ln| ln.trim().to_string())
        .filter(|ln| !ln.is_empty())
        .collect();
    let mut joined: Vec<String> = lines;
    for (n, ln) in joined.clone().iter().enumerate() {
        if ADAPT.is_match(ln) {
            let mut rest: Vec<String> = vec![ADAPT.replace(ln, "").trim().to_string()];
            rest.extend(
                joined[n + 1..]
                    .iter()
                    .filter(|x| !x.starts_with('○'))
                    .map(|x| {
                        x.strip_prefix('-')
                            .map(|s| s.trim().to_string())
                            .unwrap_or_else(|| x.clone())
                    }),
            );
            joined = vec![
                rest.into_iter()
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
                    .join(", "),
            ];
            break;
        }
    }
    joined.retain(|ln| !GERM.is_match(ln));
    let mut glued: Vec<String> = Vec::new();
    for ln in joined {
        if glued
            .last()
            .is_some_and(|last: &String| last.ends_with(':'))
        {
            let last = glued.pop().unwrap();
            glued.push(format!("{last} {ln}"));
        } else {
            glued.push(ln);
        }
    }
    let numbered: Vec<String> = glued
        .iter()
        .filter(|ln| NUMBERED.is_match(ln))
        .cloned()
        .collect();
    let first_is_numbered = glued.first().is_some_and(|f| numbered.contains(f));
    let items: Vec<String> = if numbered.len() > 1 && first_is_numbered {
        numbered.iter().take(3).map(|ln| _short_item(ln)).collect()
    } else {
        glued
            .first()
            .map(|ln| vec![_short_item(ln)])
            .unwrap_or_default()
    };
    let line = items
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if line.chars().count() <= _EFFICACY_LIMIT {
        return line;
    }
    let cut: String = line.chars().take(_EFFICACY_LIMIT - 1).collect();
    let head = match cut.rfind(' ') {
        Some(at) => cut[..at].to_string(),
        None => cut,
    };
    head.trim_end_matches([',', '·', ':']).to_string() + "…"
}

/// 약마다 효능 한 줄 (키는 찾기 이름). 우리 약 데이터(약 번호 → 이름) → 없으면
/// 식약처 설명서를 순차로 찾는다.
///
/// `ids`를 주면 우리 약 데이터에서 찾은 약 번호를 담는다 (목록의 약 이름 링크,
/// 식약처에서 방금 찾은 약은 아직 번호가 없음). `narcotics`를 주면 마약류 구분을
/// 담는다.
pub fn _efficacies(
    ctx: &ToolContext,
    meds: &[Medication],
    ids: &mut HashMap<String, i64>,
    narcotics: &mut HashMap<String, String>,
) -> HashMap<String, String> {
    let mut out: HashMap<String, String> = HashMap::new();
    let repo = ctx.drug_repo();
    let mut missing: Vec<String> = Vec::new();
    for med in meds {
        let key = _core_name(&_med_name(med));
        if key.is_empty() || out.contains_key(&key) || missing.contains(&key) {
            continue;
        }
        let mut body = String::new();
        let mut drug_id = med.drug_id;
        if drug_id.is_none()
            && let Some(repo) = &repo
            && let Some(hit) = repo
                .search_drugs("human", &key)
                .into_iter()
                .find(|d| _core_name(&d.product_name) == key)
        {
            drug_id = Some(hit.id);
        }
        if let Some(id) = drug_id {
            ids.insert(key.clone(), id);
            if let Some(repo) = &repo
                && let Some(detail) = repo.get_drug(id)
            {
                if let Some(kind) = detail.narcotic_kind.as_deref()
                    && !kind.is_empty()
                {
                    narcotics.insert(key.clone(), kind.to_string());
                }
                body = detail
                    .sections
                    .iter()
                    .find(|s| s.section_type == "효능")
                    .map(|s| s.body.clone())
                    .unwrap_or_default();
            }
        }
        if body.is_empty() {
            missing.push(key);
        } else {
            out.insert(key, _short_efficacy(&body));
        }
    }
    if !missing.is_empty() {
        let start = Instant::now();
        for key in missing {
            // 늦은 조회는 기다리지 않는다 (파이썬 스레드풀 8초와 같다).
            if start.elapsed() >= _EFFICACY_WAIT {
                break;
            }
            let labels = ctx.label.lookup(&key, 1, &[]);
            let hit = labels.labels.iter().find(|lb| {
                let name = _core_name(&lb.product_name);
                name.starts_with(&key) || key.starts_with(&name)
            });
            if let Some(hit) = hit {
                if let Some(kind) = hit.narcotic.as_deref()
                    && !kind.is_empty()
                {
                    narcotics.insert(key.clone(), kind.to_string());
                }
                let efficacy = hit.section("효능");
                if !efficacy.is_empty() {
                    out.insert(key.clone(), _short_efficacy(&efficacy));
                    ctx.found_labels
                        .lock()
                        .expect("잠금 오류")
                        .push(hit.clone());
                }
            }
        }
    }
    out
}

fn _efficacy_of(med: &Medication, efficacies: &HashMap<String, String>) -> String {
    efficacies
        .get(&_core_name(&_med_name(med)))
        .cloned()
        .unwrap_or_default()
}

fn _with_efficacy(name: String, efficacy: &str) -> String {
    // 효능 문장에 쉼표가 있어도(약 목록 쉼표와 섞이지 않게 괄호로 묶는다.
    if efficacy.is_empty() {
        name
    } else {
        format!("{name} (효능: {efficacy})")
    }
}

/// 약 이름 + 마약류 표시. 마약류가 아니거나 모르면 이름만.
pub fn _marked(med: &Medication, narcotics: &HashMap<String, String>) -> String {
    let name = _plain_name(&_med_name(med));
    let label = narcotic_label(
        narcotics
            .get(&_core_name(&_med_name(med)))
            .map(|s| s.as_str()),
    );
    if label.is_empty() {
        name
    } else {
        format!("{name} [{label}]")
    }
}

/// '[지금 먹는 약 중 마약류 2개: …]'. 없으면 빈 글.
///
/// 마약류인지와 개수만 코드가 센다(식약처 허가정보 값). 같이 먹을 때 위험한지는
/// AI가 판단한다.
pub fn _narcotic_summary(
    title: &str,
    meds: &[Medication],
    narcotics: &HashMap<String, String>,
) -> String {
    let mut found: HashMap<String, String> = HashMap::new();
    for m in meds {
        let label = narcotic_label(
            narcotics
                .get(&_core_name(&_med_name(m)))
                .map(|s| s.as_str()),
        );
        if !label.is_empty() {
            found
                .entry(_plain_name(&_med_name(m)))
                .or_insert_with(|| label.trim_start_matches("마약류").to_string());
        }
    }
    if found.is_empty() {
        return String::new();
    }
    let mut names: Vec<String> = found.keys().cloned().collect();
    names.sort();
    format!(
        "[{title} 중 마약류 {}개: {}]",
        found.len(),
        names
            .iter()
            .map(|n| format!("{n}{}", found[n]))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// 답 아래에 붙일 약 한 줄: 괄호 속을 뺀 이름 + 효능.
///
/// 우리 약 데이터의 번호를 알면 이름을 링크로 (화면이 누르면 약 상세 창).
pub fn _list_line(
    med: &Medication,
    efficacies: &HashMap<String, String>,
    ids: &HashMap<String, i64>,
    narcotics: &HashMap<String, String>,
) -> String {
    let efficacy = _efficacy_of(med, efficacies);
    let mut name = drug_link(
        &_plain_name(&_med_name(med)),
        ids.get(&_core_name(&_med_name(med))).copied(),
    );
    let label = narcotic_label(
        narcotics
            .get(&_core_name(&_med_name(med)))
            .map(|s| s.as_str()),
    );
    if !label.is_empty() {
        name = format!("{name} · {label}");
    }
    if efficacy.is_empty() {
        format!("- **{name}**")
    } else {
        format!("- **{name}** — {efficacy}")
    }
}

fn _day_heading(day: &str) -> String {
    // 화면은 markdown의 굵은 글씨·목록을 보여 준다 (코드가 만든 목록만 markdown,
    // AI 글은 평문).
    format!(
        "**{}년 {}월 {}일에 받은 약**",
        day[..4].parse::<i64>().unwrap_or(0),
        day[4..6].parse::<i64>().unwrap_or(0),
        day[6..8].parse::<i64>().unwrap_or(0)
    )
}

// 지난 약은 최근 조제일 몇 날짜까지만 넘긴다 (심평원 PDF를 넣으면 몇 년 치 처방이
// 쌓여 AI가 통째로 옮겨 적음).
const _PAST_DATES_LIMIT: usize = 3;

/// 보여 줄 약 이름. 가져온 이름 끝의 규격은 떼고 보여 준다.
pub fn _med_name(med: &Medication) -> String {
    let name = if med.drug_name.is_empty() {
        med.product_name.clone()
    } else {
        med.drug_name.clone()
    };
    let name = name.trim().to_string();
    static SPEC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("\\s*_\\([^()]*\\)$").expect("고정 정규식"));
    SPEC.replace_all(&name, "")
        .replace('_', " ")
        .trim()
        .to_string()
}

/// 보여 준 약을 `ctx`에 남긴다 (이름, 우리 약 번호). 같은 약은 한 번만.
/// 증상 도구가 '내 약 중 ○○' 질문에서 이 약들만 보게 한다.
pub fn _remember_my_drugs(ctx: &ToolContext, meds: &[Medication], ids: &HashMap<String, i64>) {
    let mut seen: HashMap<String, Option<i64>> = HashMap::new();
    for m in meds {
        let name = _plain_name(&_med_name(m));
        if name.is_empty() || seen.contains_key(&name) {
            continue;
        }
        let id = m
            .drug_id
            .or_else(|| ids.get(&_core_name(&_med_name(m))).copied());
        seen.insert(name, id);
    }
    *ctx.my_drugs.lock().expect("잠금 오류") = seen.into_iter().collect();
}

/// 내가 등록한 복약 목록. 오늘 먹는 약과 지난 약(최근 조제일 순, 날짜별로 묶음)을
/// 나눈다.
pub fn get_my_meds(ctx: &ToolContext) -> ToolResult {
    if ctx.user_id.is_empty() {
        return ToolResult::new(
            "- 로그인하지 않아 내 약 목록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 약을 등록하면 확인할 수 있어요.",
        );
    }
    let meds: Vec<Medication> = ctx.my_meds.list(&ctx.user_id);
    if meds.is_empty() {
        return ToolResult::new("- 등록된 약이 없습니다.");
    }
    let today = Local::now().date_naive();
    let current: Vec<Medication> = meds
        .iter()
        .filter(|m| crate::services::summary::is_current(m, today))
        .cloned()
        .collect();
    let past: Vec<Medication> = meds
        .iter()
        .filter(|m| {
            !crate::services::summary::is_current(m, today)
                && _parse_day(&m.dispense_date).is_some()
        })
        .cloned()
        .collect();
    let past_days: Vec<String> = {
        let mut days: Vec<String> = past
            .iter()
            .filter_map(|m| _parse_day(&m.dispense_date))
            .collect();
        days.sort();
        days.dedup();
        days.into_iter().rev().collect()
    };
    let shown_past: Vec<Medication> = past
        .iter()
        .filter(|m| {
            _parse_day(&m.dispense_date)
                .is_some_and(|d| past_days.iter().take(_PAST_DATES_LIMIT).any(|x| x == &d))
        })
        .cloned()
        .collect();
    let mut ids: HashMap<String, i64> = HashMap::new();
    let mut narcotics: HashMap<String, String> = HashMap::new();
    let efficacies = _efficacies(
        ctx,
        &[current.clone(), shown_past.clone()].concat(),
        &mut ids,
        &mut narcotics,
    );

    let mut lines = vec![format!("[지금 먹는 약 · {}개]", current.len())];
    for m in &current {
        let day = _parse_day(&m.dispense_date);
        let mut parts: Vec<String> = Vec::new();
        if !m.time_slots.is_empty() {
            parts.push(m.time_slots.join(", "));
        }
        if let Some(d) = &day {
            parts.push(format!("{} 조제", _pretty_day(d)));
        }
        if !m.dose_once.is_empty() {
            parts.push(format!("1회 {}", m.dose_once));
        }
        if !m.doses_daily.is_empty() {
            parts.push(format!("1일 {}회", m.doses_daily));
        }
        if !m.days_total.is_empty() {
            parts.push(format!("{}일분", m.days_total));
        }
        if let Some(memo) = &m.memo
            && !memo.is_empty()
        {
            parts.push(format!("메모: {memo}"));
        }
        let head = _with_efficacy(_marked(m, &narcotics), &_efficacy_of(m, &efficacies));
        lines.push(format!(
            "- {head}{}",
            if parts.is_empty() {
                String::new()
            } else {
                format!(" ({})", parts.join(" · "))
            }
        ));
    }
    if current.is_empty() {
        lines.push("- 오늘이 복용 기간인 약은 없어요".to_string());
    } else {
        let summary = _narcotic_summary("지금 먹는 약", &current, &narcotics);
        if !summary.is_empty() {
            lines.push(summary);
        }
    }

    // 답 아래에 규칙이 붙일 약 목록.
    let mut listing: Vec<String> = Vec::new();
    if !current.is_empty() {
        listing.push(format!(
            "**지금 먹는 약**\n{}",
            current
                .iter()
                .map(|m| _list_line(m, &efficacies, &ids, &narcotics))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    if !past.is_empty() {
        let mut by_day: HashMap<String, Vec<String>> = HashMap::new();
        for m in &past {
            if let Some(d) = _parse_day(&m.dispense_date) {
                by_day.entry(d).or_default().push(_with_efficacy(
                    _marked(m, &narcotics),
                    &_efficacy_of(m, &efficacies),
                ));
            }
        }
        let days = past_days.clone();
        lines.push(format!(
            "[지난 약 · 약을 받은 날 {}번 중 가장 최근 {}번]",
            days.len(),
            days.len().min(_PAST_DATES_LIMIT)
        ));
        for day in days.iter().take(_PAST_DATES_LIMIT) {
            lines.push(format!(
                "- {} 조제: {}",
                _pretty_day(day),
                by_day.get(day).map(|v| v.join(" / ")).unwrap_or_default()
            ));
            listing.push(format!(
                "{}\n{}",
                _day_heading(day),
                past.iter()
                    .filter(|m| _parse_day(&m.dispense_date).as_deref() == Some(day.as_str()))
                    .map(|m| _list_line(m, &efficacies, &ids, &narcotics))
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
        }
        // 지난 약의 마약류도 센다.
        let summary = _narcotic_summary("지난 약(지금 먹는 약 아님)", &shown_past, &narcotics);
        if !summary.is_empty() {
            lines.push(summary);
        }
        if days.len() > _PAST_DATES_LIMIT {
            lines.push(format!(
                "- 그 전 {}일치 기록은 '내 정보'에서 볼 수 있어요",
                days.len() - _PAST_DATES_LIMIT
            ));
            listing.push(format!(
                "그 전 {}일치 기록은 '내 정보'에서 볼 수 있어요.",
                days.len() - _PAST_DATES_LIMIT
            ));
        }
    }
    // 증상 도구가 '내 약 중 ○○' 질문에서 이 약들만 보게 (지금 먹는 약이 있으면
    // 그것만, 없으면 보여 준 지난 약).
    if current.is_empty() {
        _remember_my_drugs(ctx, &shown_past, &ids);
    } else {
        _remember_my_drugs(ctx, &current, &ids);
    }
    let mut shown = current;
    shown.extend(shown_past);
    let mut shown_days: Vec<String> = shown
        .iter()
        .filter_map(|m| _parse_day(&m.dispense_date))
        .collect();
    shown_days.sort();
    shown_days.dedup();
    let mut record_names: Vec<String> = Vec::new();
    for m in &shown {
        let n = _plain_name(&_med_name(m));
        if !record_names.contains(&n) {
            record_names.push(n);
        }
    }
    ToolResult {
        observation: lines.join("\n"),
        appendix: listing.join("\n\n"),
        record_names,
        record_sources: _record_source(&shown_days, shown.len()),
        ..Default::default()
    }
}

// 날짜는 YYYYMMDD 8자리 실제 날짜만 받는다.
pub static _DAY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^\\d{8}$").expect("고정 정규식"));

/// 숫자만 남겨 YYYYMMDD 실제 날짜면 돌려준다. 아니면 `None`.
pub fn _parse_day(digits: &str) -> Option<String> {
    let digits: String = digits.chars().filter(|c| c.is_ascii_digit()).collect();
    if !_DAY_RE.is_match(&digits) {
        return None;
    }
    let year: i32 = digits[..4].parse().ok()?;
    let month: u32 = digits[4..6].parse().ok()?;
    let day: u32 = digits[6..8].parse().ok()?;
    chrono::NaiveDate::from_ymd_opt(year, month, day)?;
    Some(digits)
}

/// YYYYMMDD → '2026년 12월 10일 (20261210)'.
///
/// AI는 답에 '12월 10일'처럼 쓰는데, 근거에 '20261210'만 있으면 숫자 검사가
/// 2026·12·10을 모두 근거 없는 숫자로 보고 문장을 뺀다. 그래서 읽는 모양을 함께
/// 적는다. 다음 단계 검색어로 쓰도록 8자리도 남긴다.
pub fn _pretty_day(day: &str) -> String {
    format!(
        "{}년 {}월 {}일 ({day})",
        day[..4].parse::<i64>().unwrap_or(0),
        day[4..6].parse::<i64>().unwrap_or(0),
        day[6..8].parse::<i64>().unwrap_or(0)
    )
}

// 검색어에서 날짜를 찾는 모양 (20260725, 2026-07-25, 2026년 7월 25일, 26년 7월 25일).
// `regex`는 전후방탐색을 못 써서 파이썬의 `(?<!\d)`·`(?!\d)` 자리는
// `_prev_is_digit`·뒤 글자 확인으로 직접 검사한다.
static _DATE_FULL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(\\d{4}|\\d{2})\\s*년\\s*(\\d{1,2})\\s*월\\s*(\\d{1,2})\\s*일")
        .expect("고정 정규식")
});
static _DATE_DASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(\\d{4})[-./](\\d{1,2})[-./](\\d{1,2})").expect("고정 정규식"));
static _DATE_PLAIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(\\d{8})").expect("고정 정규식"));
// 연도 없이 '6월 13일'만 쓴 날짜 (위 모양에 걸린 자리는 빼고 찾는다).
static _MONTH_DAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(\\d{1,2})\\s*월\\s*(\\d{1,2})\\s*일").expect("고정 정규식"));

fn _prev_is_digit(text: &str, at: usize) -> bool {
    text[..at]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_ascii_digit())
}

/// 글에서 날짜(YYYYMMDD)를 순서대로 뽑는다. 실제 달력에 있는 날짜만, 최대 개수.
///
/// 두 자리 연도('26년')는 2000년대로, 연도가 없으면('6월 13일') 올해(아직 안 온
/// 날이면 작년)로 본다.
pub fn _parse_dates(text: &str, limit: usize) -> Vec<String> {
    let text = text.to_string();
    let mut found: Vec<String> = Vec::new();
    let mut rest = text.clone();
    // `(?<!\d)` 자리는 직접 확인한다 (`regex`는 후방탐색을 못 쓴다).
    for m in _DATE_FULL.find_iter(&text) {
        if _prev_is_digit(&text, m.start()) {
            continue;
        }
        let caps = _DATE_FULL.captures(m.as_str()).unwrap();
        let year_raw = caps.get(1).unwrap().as_str();
        let year: i32 = year_raw.parse().unwrap_or(0) + if year_raw.len() == 2 { 2000 } else { 0 };
        let digits = format!(
            "{year:04}{:02}{:02}",
            caps.get(2).unwrap().as_str().parse::<u32>().unwrap_or(0),
            caps.get(3).unwrap().as_str().parse::<u32>().unwrap_or(0)
        );
        if let Some(day) = _parse_day(&digits)
            && !found.contains(&day)
        {
            found.push(day);
        }
        rest = rest.replacen(m.as_str(), " ", 1);
        if found.len() >= limit {
            return found;
        }
    }
    for m in _DATE_DASH.find_iter(&text) {
        if _prev_is_digit(&text, m.start()) {
            continue;
        }
        let caps = _DATE_DASH.captures(m.as_str()).unwrap();
        let digits = format!(
            "{:04}{:02}{:02}",
            caps.get(1).unwrap().as_str().parse::<i32>().unwrap_or(0),
            caps.get(2).unwrap().as_str().parse::<u32>().unwrap_or(0),
            caps.get(3).unwrap().as_str().parse::<u32>().unwrap_or(0)
        );
        if let Some(day) = _parse_day(&digits)
            && !found.contains(&day)
        {
            found.push(day);
        }
        rest = rest.replacen(m.as_str(), " ", 1);
        if found.len() >= limit {
            return found;
        }
    }
    for m in _DATE_PLAIN.find_iter(&text) {
        // 앞뒤에 숫자가 붙으면 8자리 날짜가 아니다.
        if _prev_is_digit(&text, m.start())
            || text[m.end()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        {
            continue;
        }
        let caps = _DATE_PLAIN.captures(m.as_str()).unwrap();
        if let Some(day) = _parse_day(caps.get(1).unwrap().as_str())
            && !found.contains(&day)
        {
            found.push(day);
        }
        rest = rest.replacen(m.as_str(), " ", 1);
        if found.len() >= limit {
            return found;
        }
    }
    let today = Local::now().date_naive();
    let this_year: i32 = today.format("%Y").to_string().parse().unwrap_or(2000);
    for m in _MONTH_DAY.find_iter(&rest) {
        if _prev_is_digit(&rest, m.start()) {
            continue;
        }
        let caps = _MONTH_DAY.captures(m.as_str()).unwrap();
        let month: u32 = caps.get(1).unwrap().as_str().parse().unwrap_or(0);
        let dd: u32 = caps.get(2).unwrap().as_str().parse().unwrap_or(0);
        for year in [this_year, this_year - 1] {
            let digits = format!("{year:04}{month:02}{dd:02}");
            if let Some(day) = _parse_day(&digits) {
                let date = chrono::NaiveDate::parse_from_str(&day, "%Y%m%d").unwrap();
                if date <= today && !found.contains(&day) {
                    found.push(day);
                    break;
                }
            }
        }
        if found.len() >= limit {
            break;
        }
    }
    found
}

// 날짜 없이 달만 말한 것 ('4월에 받은 약', '26년 4월') — 뒤에 '○일'이 붙으면
// 날짜라 뺀다. `(?<!\d)` 자리는 호출 쪽에서 직접 확인한다.
static _MONTH_ONLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?:(\\d{4}|\\d{2})\\s*년\\s*)?(\\d{1,2})\\s*월").expect("고정 정규식")
});

fn _month_only_tail_ok(text: &str, end: usize) -> bool {
    static TAIL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^\\s*\\d{1,2}\\s*일").expect("고정 정규식"));
    !TAIL.is_match(&text[end..])
}

/// 파이썬 `_NOT_MONTH` 자리: 연도 뒤에 날짜·달이 오면 기간이 아니다
/// (`(?!\\d)(?!\\s*년?\\s*\\d{1,2}\\s*월)(?![./-]\\d)`).
fn _not_month_after(tail: &str) -> bool {
    let mut rest = tail.trim_start();
    if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return false;
    }
    if rest.starts_with("년") {
        rest = rest["년".len()..].trim_start();
    }
    // '○월'이 오면 달을 말한 것이지 연도가 아니다.
    let mut digits = String::new();
    for c in rest.chars() {
        if c.is_ascii_digit() && digits.len() < 2 {
            digits.push(c);
        } else {
            break;
        }
    }
    if !digits.is_empty() && rest[digits.len()..].trim_start().starts_with('월') {
        return false;
    }
    if let Some(c) = tail.chars().next()
        && (c == '.' || c == '/' || c == '-')
        && tail[1..].chars().next().is_some_and(|d| d.is_ascii_digit())
    {
        return false;
    }
    true
}

/// 달만 말했으면 그 달에 기록이 있는 날들(최근 해, 최근 날 먼저)과 '2026년 4월'
/// 표시. 없으면 (`[]`, `''`).
pub fn _month_days(text: &str, days: &[String]) -> (Vec<String>, String) {
    let Some(m) = _MONTH_ONLY.find(text) else {
        return (Vec::new(), String::new());
    };
    if _prev_is_digit(text, m.start()) || !_month_only_tail_ok(text, m.end()) {
        return (Vec::new(), String::new());
    }
    let caps = _MONTH_ONLY.captures(m.as_str()).unwrap();
    let month: u32 = caps.get(2).unwrap().as_str().parse().unwrap_or(0);
    if !(1..=12).contains(&month) {
        return (Vec::new(), String::new());
    }
    let year_raw = caps.get(1).map(|c| c.as_str().to_string());
    let year = year_raw.map(|y| {
        let n: i32 = y.parse().unwrap_or(0);
        format!("{:04}", n + if y.len() == 2 { 2000 } else { 0 })
    });
    let month_s = format!("{month:02}");
    let mut in_month: Vec<String> = days
        .iter()
        .filter(|d| d[4..6] == month_s && year.as_ref().is_none_or(|y| &d[..4] == y))
        .cloned()
        .collect();
    in_month.sort();
    in_month.dedup();
    in_month.reverse();
    if in_month.is_empty() {
        let label = match &year {
            Some(y) => format!("{}년 {month}월", y.parse::<i64>().unwrap_or(0)),
            None => format!("{month}월"),
        };
        return (Vec::new(), label);
    }
    let latest_year = in_month[0][..4].to_string();
    let picked: Vec<String> = in_month
        .into_iter()
        .filter(|d| d[..4] == latest_year)
        .collect();
    (
        picked,
        format!("{}년 {month}월", latest_year.parse::<i64>().unwrap_or(0)),
    )
}

// 날짜 목록에 보여 줄 최대 날짜 수.
pub const _RECORD_DATES_LIMIT: usize = 30;

/// 내 정보에 기록이 있는 날짜 목록 (약·진찰·메모). 날짜를 정해 기록을 볼 때 먼저
/// 쓴다.
pub fn list_my_record_dates(ctx: &ToolContext) -> ToolResult {
    if ctx.user_id.is_empty() {
        return ToolResult::new(
            "- 로그인하지 않아 내 기록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 기록을 저장하면 확인할 수 있어요.",
        );
    }
    let mut counts: HashMap<String, (i64, i64, bool)> = HashMap::new();
    let mut mark = |day: &str, kind: &str| {
        if _parse_day(day).is_none() {
            return;
        }
        let slot = counts.entry(day.to_string()).or_insert((0, 0, false));
        match kind {
            "med" => slot.0 += 1,
            "visit" => slot.1 += 1,
            _ => slot.2 = true,
        }
    };
    for med in ctx.my_meds.list(&ctx.user_id) {
        mark(&med.dispense_date.clone(), "med");
    }
    if let Some(repo) = &ctx.care_visits {
        for visit in repo.list(&ctx.user_id) {
            mark(&visit.visit_date.clone(), "visit");
        }
    }
    if let Some(repo) = &ctx.date_memos {
        for memo in repo.list(&ctx.user_id) {
            if !memo.memo_date.is_empty() {
                mark(&memo.memo_date.clone(), "memo");
            }
        }
    }
    if counts.is_empty() {
        return ToolResult::new("- 내 정보에 저장된 기록이 없습니다.");
    }
    let mut days: Vec<String> = counts.keys().cloned().collect();
    days.sort();
    days.reverse();
    let mut lines: Vec<String> = Vec::new();
    for day in days.iter().take(_RECORD_DATES_LIMIT) {
        let (med, visit, memo) = counts[day];
        let mut parts: Vec<String> = Vec::new();
        // 약이 없는 날도 적는다.
        parts.push(if med > 0 {
            format!("약 {med}개")
        } else {
            "약 없음".to_string()
        });
        if visit > 0 {
            parts.push(format!("진찰 {visit}개"));
        }
        if memo {
            parts.push("메모 있음".to_string());
        }
        lines.push(format!("- {}: {}", _pretty_day(day), parts.join(" · ")));
    }
    if days.len() > _RECORD_DATES_LIMIT {
        lines.push(format!(
            "- 그 외 {}개 날짜",
            days.len() - _RECORD_DATES_LIMIT
        ));
    }
    ToolResult::new(format!("[내 기록 날짜]\n{}", lines.join("\n")))
}

/// 날짜별 조회에 보여 줄 약 한 줄.
pub fn _med_record_line(
    med: &Medication,
    efficacy: &str,
    narcotics: &HashMap<String, String>,
) -> String {
    let name = _with_efficacy(_marked(med, narcotics), efficacy);
    let mut parts: Vec<String> = Vec::new();
    if !med.dose_once.is_empty() {
        parts.push(format!("1회 {}", med.dose_once));
    }
    if !med.doses_daily.is_empty() {
        parts.push(format!("1일 {}회", med.doses_daily));
    }
    if !med.days_total.is_empty() {
        parts.push(format!("{}일분", med.days_total));
    }
    let route = [med.prescriber.as_str(), med.dispenser.as_str()]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("→");
    if !route.is_empty() {
        parts.push(route);
    }
    if parts.is_empty() {
        format!("- 약: {name}")
    } else {
        format!("- 약: {name} ({})", parts.join(" "))
    }
}

/// 날짜별 조회에 보여 줄 진찰 한 줄.
pub fn _visit_record_line(visit: &CareVisit) -> String {
    let where_ = [
        visit.institution.as_str(),
        visit.department.as_str(),
        visit.visit_type.as_str(),
    ]
    .into_iter()
    .filter(|p| !p.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    let disease = if visit.disease_name.is_empty() {
        "상병명 없음"
    } else {
        visit.disease_name.as_str()
    };
    if where_.is_empty() {
        format!("- 진찰: {disease}")
    } else {
        format!("- 진찰: {disease} ({where_})")
    }
}

// 기간으로 물었을 때 보여 줄 최대 날짜 수.
const _PERIOD_DAYS_LIMIT: usize = 20;

// 기간. '2025-01-01~2025-12-31'·'20250101~20251231', 연도 '2025'·'2023~2026'.
static _PERIOD_DAYS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "(\\d{4})[-./]?(\\d{1,2})[-./]?(\\d{1,2})\\s*(?:~|부터|-{1,2}\\s)\\s*(\\d{4})[-./]?(\\d{1,2})[-./]?(\\d{1,2})",
    )
    .expect("고정 정규식")
});

static _PERIOD_YEARS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(20\\d{2})\\s*년?\\s*(?:~|부터|-)\\s*(20\\d{2})").expect("고정 정규식")
});
static _YEAR_ONLY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(20\\d{2})").expect("고정 정규식"));

/// 글에서 기간(시작, 끝 YYYYMMDD)을 읽는다. 날짜 하나·달만 말한 것은 기간이
/// 아니다.
pub fn _parse_period(text: &str) -> Option<(String, String)> {
    for m in _PERIOD_DAYS.find_iter(text) {
        if _prev_is_digit(text, m.start()) {
            continue;
        }
        // `(?!\d)` 자리: 뒤에 숫자가 오면 기간이 아니다.
        if text[m.end()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
        {
            continue;
        }
        let caps = _PERIOD_DAYS.captures(m.as_str()).unwrap();
        let y1: i32 = caps.get(1).unwrap().as_str().parse().unwrap_or(0);
        let m1: u32 = caps.get(2).unwrap().as_str().parse().unwrap_or(0);
        let d1: u32 = caps.get(3).unwrap().as_str().parse().unwrap_or(0);
        let y2: i32 = caps.get(4).unwrap().as_str().parse().unwrap_or(0);
        let m2: u32 = caps.get(5).unwrap().as_str().parse().unwrap_or(0);
        let d2: u32 = caps.get(6).unwrap().as_str().parse().unwrap_or(0);
        let start = _parse_day(&format!("{y1:04}{m1:02}{d1:02}"))?;
        let end = _parse_day(&format!("{y2:04}{m2:02}{d2:02}"))?;
        return Some(if start <= end {
            (start, end)
        } else {
            (end, start)
        });
    }
    for m in _PERIOD_YEARS.find_iter(text) {
        if _prev_is_digit(text, m.start()) {
            continue;
        }
        let caps = _PERIOD_YEARS.captures(m.as_str()).unwrap();
        let y1 = caps.get(1).unwrap();
        let y2 = caps.get(2).unwrap();
        // 두 연도 뒤에 날짜·달이 오면('2026년 6월', '2026-06-13'의 앞자리)
        // 기간이 아니다 (파이썬 `_NOT_MONTH`와 같다).
        if !_not_month_after(&text[y1.end()..]) || !_not_month_after(&text[m.end()..]) {
            continue;
        }
        let (first, last) = if y1.as_str() <= y2.as_str() {
            (y1.as_str(), y2.as_str())
        } else {
            (y2.as_str(), y1.as_str())
        };
        return Some((format!("{first}0101"), format!("{last}1231")));
    }
    let mut years: Vec<String> = Vec::new();
    for m in _YEAR_ONLY.find_iter(text) {
        let at = m.start();
        // `(?<![\d./-])` 자리.
        if text[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_digit() || c == '.' || c == '/' || c == '-')
        {
            continue;
        }
        if !_not_month_after(&text[m.end()..]) {
            continue;
        }
        years.push(m.as_str().to_string());
    }
    if years.len() == 1 {
        return Some((format!("{}0101", years[0]), format!("{}1231", years[0])));
    }
    None
}

// 날짜를 말하지 않았을 때 보여 줄 최근 날짜 수.
const _RECENT_DAYS: usize = 3;

// 한 번에 불러올 최대 날짜 수.
pub const _RECORD_DATES_QUERY_LIMIT: usize = 10;

/// 고른 날짜(YYYYMMDD)의 복약·진찰·메모. 날짜 목록은 '내 기록 날짜 목록'으로
/// 먼저 확인한다.
///
/// `period`(시작, 끝 YYYYMMDD)를 주면 그 기간에 약을 받거나 진찰한 날을 모두
/// 보여 준다(최대 `_PERIOD_DAYS_LIMIT`번).
pub fn get_my_records_by_dates(ctx: &ToolContext, period: Option<(String, String)>) -> ToolResult {
    if ctx.user_id.is_empty() {
        return ToolResult::new(
            "- 로그인하지 않아 내 기록을 볼 수 없습니다. 로그인한 뒤 '내 정보'에 기록을 저장하면 확인할 수 있어요.",
        );
    }
    let meds: Vec<Medication> = ctx.my_meds.list(&ctx.user_id);
    let visits: Vec<CareVisit> = match &ctx.care_visits {
        Some(repo) => repo.list(&ctx.user_id),
        None => Vec::new(),
    };
    let memos: Vec<DateMemo> = match &ctx.date_memos {
        Some(repo) => repo.list(&ctx.user_id),
        None => Vec::new(),
    };
    let mut note = String::new();
    let mut limit = _RECORD_DATES_QUERY_LIMIT;
    let dates: Vec<String> = if let Some((start, end)) = period {
        let label = format!(
            "{}부터 {}까지",
            _pretty_day(&start).split(" (").next().unwrap_or(""),
            _pretty_day(&end).split(" (").next().unwrap_or("")
        );
        let mut in_period: Vec<String> = {
            let mut days: Vec<String> = meds
                .iter()
                .filter_map(|m| _parse_day(&m.dispense_date))
                .chain(visits.iter().filter_map(|v| _parse_day(&v.visit_date)))
                .collect();
            days.sort();
            days.dedup();
            days.into_iter().rev().collect()
        };
        in_period.retain(|d| start <= *d && *d <= end);
        if in_period.is_empty() {
            return ToolResult::new(format!(
                "- {label}({start}~{end})에는 내 정보에 저장된 약·진찰 기록이 없어요."
            ));
        }
        let total = in_period.len();
        let dates: Vec<String> = in_period.into_iter().take(_PERIOD_DAYS_LIMIT).collect();
        limit = _PERIOD_DAYS_LIMIT;
        note = format!("({label}({start}~{end}) 기록이 있는 날 {total}번");
        if total > limit {
            note += &format!(" 중 가장 최근 {limit}번, 나머지는 '내 정보'에서 볼 수 있어요)\n");
        } else {
            note += ")\n";
        }
        dates
    } else {
        let mut dates = _parse_dates(&ctx.search_text, 10);
        if dates.is_empty() {
            dates = _parse_dates(&format!("{} {}", ctx.question, ctx.last_question), 10);
        }
        dates
    };
    let mut dates = dates;
    if dates.is_empty() {
        // 달만 말했으면('4월에 받은 약') 그 달에 기록이 있는 날들.
        let record_days: Vec<String> = meds
            .iter()
            .filter_map(|m| _parse_day(&m.dispense_date))
            .chain(visits.iter().filter_map(|v| _parse_day(&v.visit_date)))
            .filter(|d| !d.is_empty())
            .collect();
        let (month_days, month_label) = _month_days(
            &format!(
                "{} {}",
                ctx.search_text,
                if ctx.last_question.is_empty() {
                    ctx.question.clone()
                } else {
                    ctx.last_question.clone()
                }
            ),
            &record_days,
        );
        if !month_days.is_empty() {
            dates = month_days;
            note = format!("({month_label}에 기록이 있는 날 {}일)\n", dates.len());
        } else if !month_label.is_empty() {
            return ToolResult::new(format!(
                "- {month_label}에는 내 정보에 저장된 약·진찰 기록이 없어요."
            ));
        }
    }
    if dates.is_empty() {
        // 날짜를 말하지 않았으면 약을 받은 가장 최근 날짜를 보여 준다.
        let mut days: Vec<String> = meds
            .iter()
            .filter_map(|m| _parse_day(&m.dispense_date))
            .collect();
        days.sort();
        days.dedup();
        days.reverse();
        if days.is_empty() {
            return ToolResult::default();
        }
        dates = days.into_iter().take(_RECENT_DAYS).collect();
        note = format!(
            "(날짜를 말하지 않아 약을 받은 가장 최근 {}번을 보여 줘요)\n",
            dates.len()
        );
    }
    let dates: Vec<String> = dates.into_iter().take(limit).collect();
    let shown: Vec<Medication> = meds
        .iter()
        .filter(|m| dates.contains(&m.dispense_date))
        .cloned()
        .collect();
    let mut ids: HashMap<String, i64> = HashMap::new();
    let mut narcotics: HashMap<String, String> = HashMap::new();
    let efficacies = _efficacies(ctx, &shown, &mut ids, &mut narcotics);
    // 약을 물었으면 진찰·메모는 넘기지 않는다 — 진찰·기록·병원을 물었거나 약
    // 이야기가 없을 때만.
    let asked = if ctx.last_question.is_empty() {
        ctx.question.clone()
    } else {
        ctx.last_question.clone()
    };
    let with_visits = _ASKS_VISITS.is_match(&asked) || !asked.contains('약');
    let mut blocks: Vec<String> = Vec::new();
    let mut listing: Vec<String> = Vec::new();
    for day in &dates {
        let day_meds: Vec<&Medication> = meds.iter().filter(|m| &m.dispense_date == day).collect();
        let mut lines: Vec<String> = day_meds
            .iter()
            .map(|m| _med_record_line(m, &_efficacy_of(m, &efficacies), &narcotics))
            .collect();
        if with_visits {
            lines.extend(
                visits
                    .iter()
                    .filter(|v| &v.visit_date == day)
                    .map(_visit_record_line),
            );
            lines.extend(
                memos
                    .iter()
                    .filter(|m| &m.memo_date == day && !m.text.is_empty())
                    .map(|m| format!("- 메모: {}", m.text)),
            );
        }
        blocks.push(format!(
            "[{}]\n{}",
            _pretty_day(day),
            if lines.is_empty() {
                "- 기록 없음".to_string()
            } else {
                lines.join("\n")
            }
        ));
        if !day_meds.is_empty() {
            listing.push(format!(
                "{}\n{}",
                _day_heading(day),
                day_meds
                    .iter()
                    .map(|m| _list_line(m, &efficacies, &ids, &narcotics))
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
        }
    }
    let summary = _narcotic_summary("이 기록의 약", &shown, &narcotics);
    if !summary.is_empty() {
        blocks.push(summary);
    }
    let mut record_names: Vec<String> = Vec::new();
    for m in &shown {
        let n = _plain_name(&_med_name(m));
        if !record_names.contains(&n) {
            record_names.push(n);
        }
    }
    // 날짜별 기록에서 보여 준 약도 증상 도구가 '내 약 중 ○○' 질문에서 보게 한다.
    _remember_my_drugs(ctx, &shown, &ids);
    let mut shown_days: Vec<String> = shown
        .iter()
        .filter_map(|m| _parse_day(&m.dispense_date))
        .collect();
    shown_days.sort();
    shown_days.dedup();
    ToolResult {
        observation: note + &blocks.join("\n"),
        appendix: listing.join("\n\n"),
        record_names,
        record_sources: _record_source(&shown_days, shown.len()),
        ..Default::default()
    }
}

static _ASKS_DATES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("언제|날짜|며칠|기간").expect("고정 정규식"));
static _ASKS_VISITS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("진찰|진료|병원|메모|기록|내역").expect("고정 정규식"));
static _ASKS_RECENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("최근|지난|받은|받았|처방|먹었|먹은|복용했|복용한").expect("고정 정규식")
});
static _ASKS_NOW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("지금|현재|요즘|오늘").expect("고정 정규식"));

/// 내 약·내 기록: 날짜를 말했으면 그날 기록, '언제'를 물으면 날짜 목록, 진찰·
/// 기록을 물으면 최근 기록, 아니면 내 약 목록.
pub fn get_my_records(ctx: &ToolContext) -> ToolResult {
    let text = format!("{} {} {}", ctx.search_text, ctx.question, ctx.last_question);
    // 기간은 날짜 하나보다 먼저 본다 — AI 검색어 먼저, 없으면 질문.
    let period = _parse_period(&ctx.search_text).or_else(|| {
        _parse_period(if ctx.last_question.is_empty() {
            &ctx.question
        } else {
            &ctx.last_question
        })
    });
    // '총·전체·지금까지'는 AI가 검색어에 '전체'로 적는다 → 기록 전체.
    let mut period = period;
    if period.is_none()
        && loose_rules()
        && (ctx.search_text.contains("전체") || ctx.search_text.contains("지금까지"))
    {
        let today = Local::now().date_naive();
        period = Some(("19000101".to_string(), today.format("%Y%m%d").to_string()));
    }
    if let Some(period) = period {
        return get_my_records_by_dates(ctx, Some(period));
    }
    let month_asked = if ctx.last_question.is_empty() {
        &ctx.question
    } else {
        &ctx.last_question
    };
    // 달만 말했는지는 정규식의 전후방탐색 자리가 맞는 첫 후보로 본다.
    let mut month_found = false;
    for m in _MONTH_ONLY.find_iter(month_asked) {
        if _prev_is_digit(month_asked, m.start()) {
            continue;
        }
        if _month_only_tail_ok(month_asked, m.end()) {
            month_found = true;
            break;
        }
    }
    if !_parse_dates(&text, 10).is_empty() || month_found {
        return get_my_records_by_dates(ctx, None);
    }
    let asked = if ctx.last_question.is_empty() {
        ctx.question.clone()
    } else {
        ctx.last_question.clone()
    };
    if _ASKS_DATES.is_match(&asked) {
        return list_my_record_dates(ctx);
    }
    // '최근에 먹은 약'은 약을 받은 최근 날짜의 기록, '지금 먹는 약'·'내 약'은 내 약
    // 목록. '오늘 말고 내가 복용했던 약'의 '오늘'은 지금 먹는 약을 묻는 말이 아니다.
    static NOT_NOW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new("(?:오늘|지금)\\s*(?:말고|빼고|아니고|이\\s*아니라)").expect("고정 정규식")
    });
    let now_asked = NOT_NOW.replace_all(&asked, "");
    let now = _ASKS_NOW.is_match(&now_asked);
    if _ASKS_VISITS.is_match(&asked) || (_ASKS_RECENT.is_match(&asked) && !now) {
        if loose_rules() {
            // 날짜를 말하지 않으면 최근 1년을 보여 준다.
            let today = Local::now().date_naive();
            let year_ago = today - chrono::Duration::days(365);
            let year = get_my_records_by_dates(
                ctx,
                Some((
                    year_ago.format("%Y%m%d").to_string(),
                    today.format("%Y%m%d").to_string(),
                )),
            );
            if year.observation.starts_with("- ") && year.observation.contains("기록이 없어요")
            {
                // 최근 1년에 기록이 없으면 그 전 기록이라도 보여 준다.
                return get_my_records_by_dates(
                    ctx,
                    Some(("19000101".to_string(), today.format("%Y%m%d").to_string())),
                );
            }
            return year;
        }
        return get_my_records_by_dates(ctx, None);
    }
    get_my_meds(ctx)
}

//! 도구 목록(TOOLS)과 실행(run_tool). DB를 쓰는 도구는 한 번에 하나씩.
//!
//! Python `services/chat_tools/registry.py`의 대응이다.

use std::collections::HashMap;
use std::sync::LazyLock;

use super::base::{ToolContext, ToolResult};
use super::interactions::check_interactions;
use super::labels::{lookup_drug_label, search_encyclopedia};
use super::our_drugs::search_our_drugs;
use super::records::get_my_records;
use super::symptom::find_drugs_by_symptom;

#[derive(Clone, Copy)]
pub struct Tool {
    pub name: &'static str,
    /// 화면에 보여 줄 이름.
    pub label: &'static str,
    /// AI가 도구를 고를 때 읽는 설명.
    pub description: &'static str,
    pub run: fn(&ToolContext) -> ToolResult,
}

pub static TOOLS: LazyLock<HashMap<&'static str, Tool>> = LazyLock::new(|| {
    [
        Tool {
            name: "search_our_drugs",
            label: "우리 약 정보 검색",
            description: "Drug information registered in our service (efficacy, usage, cautions, side effects). Use first for questions about a drug.",
            run: search_our_drugs,
        },
        Tool {
            name: "lookup_drug_label",
            label: "식약처 약 설명서",
            description: "Official Korean drug labels (e약은요 and permit data). Includes side effects, interactions, and cautions (including alcohol and food). Use when our drug data lacks the answer or when asked about taking with alcohol or food.",
            run: lookup_drug_label,
        },
        Tool {
            name: "search_encyclopedia",
            label: "백과사전 검색",
            description: "Naver encyclopedia and Wikipedia summaries (unverified information). Use only when the official labels have nothing.",
            run: search_encyclopedia,
        },
        Tool {
            name: "get_my_records",
            label: "내 약·내 기록",
            description: "The user's own drugs and records: 'my drugs', 'drugs I took recently', 'drugs I was prescribed', 'drugs I take now', dated records, checkups, memos. Use this even without a drug name. Put dates in the query when given; for a period (last year, the past 3 years, last month) put a date range like 2025-01-01~2025-12-31. If the user asks about all their records ever (총, 전체, 지금까지), put 전체. Without any time, leave dates out (the last year is shown).",
            run: get_my_records,
        },
        Tool {
            name: "check_interactions",
            label: "같이 먹어도 되는지 확인",
            description: "Whether several drugs may be taken together and whether any overlap (decided by rules, not by the model).",
            run: check_interactions,
        },
        Tool {
            name: "find_drugs_by_symptom",
            label: "증상으로 약 찾기",
            description: "When symptoms (headache, sleepiness, heartburn, etc.) are described without a drug name and the user looks for a drug to take. Drugs whose label efficacy mentions the symptom.",
            run: find_drugs_by_symptom,
        },
    ]
    .into_iter()
    .map(|t| (t.name, t))
    .collect()
});

// 우리 DB(약 데이터·내 약 목록)를 읽는 도구. 식약처·백과사전은 DB를 쓰지 않아
// 동시에 돌아도 된다.
pub const DB_TOOLS: &[&str] = &["search_our_drugs", "check_interactions", "get_my_records"];

/// 도구 하나를 실행한다. DB를 쓰는 도구는 요청 안에서 한 번에 하나씩
/// (`ctx.db_lock`).
///
/// 모르는 이름이면 panic (파이썬은 `KeyError`를 낸다).
pub fn run_tool(action: &str, ctx: &ToolContext) -> ToolResult {
    let tool = TOOLS
        .get(action)
        .unwrap_or_else(|| panic!("알 수 없는 도구: {action}"));
    if DB_TOOLS.contains(&action) {
        let _guard = ctx.db_lock.lock().expect("잠금 오류");
        (tool.run)(ctx)
    } else {
        (tool.run)(ctx)
    }
}

// 약 자체에 대한 질문을 찾는 순서.
pub const SEARCH_CHAIN: &[&str] = &[
    "search_our_drugs",
    "lookup_drug_label",
    "search_encyclopedia",
];

// 도구가 필요 없는 인사·감사·잡담.
pub const NO_TOOL: &str = "none";
// 모은 결과로 답하기.
pub const ANSWER: &str = "answer";

"""도구 목록(TOOLS)과 실행(run_tool). DB를 쓰는 도구는 한 번에 하나씩."""

from collections.abc import Callable
from dataclasses import dataclass

from app.services.chat_tools.base import ToolContext, ToolResult
from app.services.chat_tools.labels import lookup_drug_label, search_encyclopedia
from app.services.chat_tools.our_drugs import search_our_drugs
from app.services.chat_tools.records import get_my_records
from app.services.chat_tools.interactions import check_interactions
from app.services.chat_tools.symptom import find_drugs_by_symptom

@dataclass(frozen=True)
class Tool:
    name: str
    label: str  # 화면에 보여 줄 이름
    description: str  # AI가 도구를 고를 때 읽는 설명
    run: Callable[[ToolContext], ToolResult]


TOOLS: dict[str, Tool] = {
    t.name: t
    for t in (
        Tool("search_our_drugs", "우리 약 정보 검색", "Drug information registered in our service (efficacy, usage, cautions, side effects). Use first for questions about a drug.", search_our_drugs),
        Tool(
            "lookup_drug_label",
            "식약처 약 설명서",
            "Official Korean drug labels (e약은요 and permit data). Includes side effects, interactions, and cautions (including alcohol and food). Use when our drug data lacks the answer or when asked about taking with alcohol or food.",
            lookup_drug_label,
        ),
        Tool("search_encyclopedia", "백과사전 검색", "Encyclopedia and official drug-info summaries (unverified information). Use only when the official labels have nothing.", search_encyclopedia),
        Tool(
            "get_my_records",
            "내 약·내 기록",
            "The user's own drugs and records: 'my drugs', 'drugs I took recently', 'drugs I was prescribed', "
            "'drugs I take now', dated records, checkups, memos. Use this even without a drug name. "
            "Put dates in the query when given; for a period (last year, the past 3 years, last month) "
            "put a date range like 2025-01-01~2025-12-31. "
            # (2026-12-18) 날짜를 말하지 않으면 코드가 최근 1년을 보여 준다. '총·전체·지금까지'는 AI가 '전체'로 적는다
            "If the user asks about all their records ever (총, 전체, 지금까지), put 전체. "
            "Without any time, leave dates out (the last year is shown).",
            get_my_records,
        ),
        Tool("check_interactions", "같이 먹어도 되는지 확인", "Whether several drugs may be taken together and whether any overlap (decided by rules, not by the model).", check_interactions),
        Tool(
            "find_drugs_by_symptom",
            "증상으로 약 찾기",
            "When symptoms (headache, sleepiness, heartburn, etc.) are described without a drug name and the user looks for a drug to take. Drugs whose label efficacy mentions the symptom.",
            find_drugs_by_symptom,
        ),
    )
}

# 우리 DB(약 데이터·내 약 목록)를 읽는 도구. 식약처·백과사전은 DB를 쓰지 않아 동시에 돌아도 된다
# (식약처 결과 저장은 응답 뒤 백그라운드에서 따로 세션을 열어 한다)
DB_TOOLS = frozenset(
    {"search_our_drugs", "check_interactions", "get_my_records"}
)


def run_tool(action: str, ctx: ToolContext) -> ToolResult:
    """도구 하나를 실행한다. DB를 쓰는 도구는 요청 안에서 한 번에 하나씩 (ctx.db_lock)."""
    if action in DB_TOOLS:
        with ctx.db_lock:
            return TOOLS[action].run(ctx)
    return TOOLS[action].run(ctx)


# 약 자체에 대한 질문을 찾는 순서 (AI에게 알려 주고, AI가 결과 없이 멈추면 규칙이 이 순서로 이어 간다)
SEARCH_CHAIN = ("search_our_drugs", "lookup_drug_label", "search_encyclopedia")

# 도구가 필요 없는 인사·감사·잡담
NO_TOOL = "none"
# 모은 결과로 답하기
ANSWER = "answer"

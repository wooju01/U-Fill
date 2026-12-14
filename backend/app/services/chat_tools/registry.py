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
        Tool("search_our_drugs", "우리 약 정보 검색", "우리 서비스에 등록된 약 정보(효능·사용법·주의사항·부작용). 약 질문이면 가장 먼저 쓴다", search_our_drugs),
        Tool(
            "lookup_drug_label",
            "식약처 약 설명서",
            "식약처 공식 약 설명서(e약은요·허가정보). 부작용·상호작용·주의사항(술·음식 주의 포함)이 있다. 우리 약 정보에 없거나 술·음식과 같이 먹어도 되는지 물을 때",
            lookup_drug_label,
        ),
        Tool("search_encyclopedia", "백과사전 검색", "네이버 지식백과·위키백과 요약(확인되지 않은 정보). 식약처 약 설명서에도 없을 때만 쓴다", search_encyclopedia),
        Tool(
            "get_my_records",
            "내 약·내 기록",
            "사용자 자신의 약·기록을 물을 때: '내 약', '최근에 먹은 약', '내가 받은 약', '지금 먹는 약', 날짜를 말한 기록, 진찰·메모. "
            "약 이름이 없어도 이 도구. 날짜가 있으면 검색어에 적는다",
            get_my_records,
        ),
        Tool("check_interactions", "같이 먹어도 되는지 확인", "여러 약을 같이 먹어도 되는지, 겹치는 약이 있는지 (규칙으로 판정)", check_interactions),
        Tool(
            "find_drugs_by_symptom",
            "증상으로 약 찾기",
            "약 이름 없이 증상(두통·졸음·속쓰림 등)을 말하며 쓸 약을 찾을 때. 식약처 설명서 효능에 그 증상이 적힌 약",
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

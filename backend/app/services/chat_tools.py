"""F07 AI 채팅 에이전트가 쓰는 도구.

도구는 기존 기능(검색·내 약·DUR 규칙·음식 주의)을 그대로 부르고, 결과를 AI가 읽을 글(observation)로 바꾼다.
판정(병용금기·효능군 중복)은 rules/가 하고, AI는 그 결과를 설명만 한다.
FastAPI·DB에 의존하지 않는다 — 필요한 것은 ToolContext로 받는다.
"""

import re
from collections.abc import Callable
from dataclasses import dataclass, field

from app.providers.public_data.base import PublicDataClient
from app.providers.web_search.base import WebSearchProvider
from app.rag.retriever import Retriever
from app.repositories.my_meds import MyMedsRepository
from app.rules.interaction_rules import MedItem, find_contraindications, find_efficacy_duplicates
from app.schemas.chat import ChatSource, WebSource
from app.schemas.search import SearchHit


@dataclass(frozen=True)
class ToolContext:
    """도구 실행에 필요한 것. 검색어와 질문 벡터는 미리 한 번만 만든다 (모델 교체 줄이기)."""

    retriever: Retriever
    web: WebSearchProvider
    client: PublicDataClient
    my_meds: MyMedsRepository
    profile_id: str
    search_text: str
    query_vector: list[float]
    top_k: int = 3
    web_max_results: int = 3


@dataclass
class ToolResult:
    # AI에게 넘길 도구 결과 글. 비어 있으면 근거 없음
    observation: str
    sources: list[ChatSource] = field(default_factory=list)
    web_sources: list[WebSource] = field(default_factory=list)
    # 백과사전(웹 보충)을 찾아봤는지 — 0건이어도 화면의 "사용한 도구"에 보여 준다
    web_tried: bool = False

    @property
    def from_web(self) -> bool:
        return bool(self.web_sources)


def _search(ctx: ToolContext) -> list[SearchHit]:
    return ctx.retriever.search(ctx.search_text, ctx.query_vector, None, ctx.top_k)


def _to_sources(hits: list[SearchHit]) -> list[ChatSource]:
    return [
        ChatSource(drug_id=h.drug_id, kind=h.kind, product_name=h.product_name, section_type=h.section_type, source=h.source)
        for h in hits
    ]


def search_drug_info(ctx: ToolContext) -> ToolResult:
    """약 정보 검색. 우리 데이터 먼저, 없으면 백과사전(네이버 지식백과·위키백과) 검색으로 보충한다."""
    hits = _search(ctx)
    if hits:
        text = "\n".join(f"- {h.product_name} / {h.section_type}: {h.snippet}" for h in hits)
        return ToolResult(text, sources=_to_sources(hits))

    results = ctx.web.search(ctx.search_text, ctx.web_max_results)
    if not results:
        return ToolResult("", web_tried=True)
    text = "\n".join(f"- {r.title}: {r.snippet}" for r in results)
    return ToolResult(text, web_sources=[WebSource(title=r.title, url=r.url) for r in results], web_tried=True)


def get_my_meds(ctx: ToolContext) -> ToolResult:
    """내가 등록한 복약 목록 (F01)."""
    meds = ctx.my_meds.list(ctx.profile_id)
    if not meds:
        return ToolResult("- 등록된 약이 없습니다.")
    lines = [
        f"- {m.drug_name}: {', '.join(m.time_slots)}" + (f" (메모: {m.memo})" if m.memo else "")
        for m in meds
    ]
    return ToolResult("[내 복약 목록]\n" + "\n".join(lines))


def check_interactions(ctx: ToolContext) -> ToolResult:
    """내 약 + 질문에 나온 약을 DUR 규칙으로 확인한다 (F08 병용금기, F09 효능군 중복). 판정은 규칙이 한다."""
    drug_ids = [m.drug_id for m in ctx.my_meds.list(ctx.profile_id)]
    drug_ids += [h.drug_id for h in _search(ctx)]
    drugs = [d for i in dict.fromkeys(drug_ids) if (d := ctx.client.get_drug(i))]
    if len(drugs) < 2:
        return ToolResult("- 확인할 약이 2개 이상 필요합니다. 내 약을 등록하거나 약 이름을 함께 적어 주세요.")

    items = [MedItem(d.product_name, tuple(d.ingredients), d.efficacy_group) for d in drugs]
    rules = ctx.client.get_dur_rules()
    lines = [f"[확인한 약] {', '.join(d.product_name for d in drugs)}"]
    lines += [
        f"- 병용금기: {h.item_a} + {h.item_b} ({h.ingredient_a}·{h.ingredient_b}) — {h.description}"
        for h in find_contraindications(items, rules)
    ]
    lines += [
        f"- 효능군 중복: {h.efficacy_group} ({', '.join(h.item_names)}) — {h.description}"
        for h in find_efficacy_duplicates(items, rules)
    ]
    if len(lines) == 1:
        lines.append("- 등록된 규칙에서 확인된 경고가 없습니다. (경고가 없다고 안전하다는 뜻은 아닙니다)")
    else:
        lines.append("- 위에 없는 조합은 등록된 규칙에 해당하지 않을 뿐, 안전하다는 뜻은 아닙니다.")
    return ToolResult("\n".join(lines))


# "내 약", "내가 먹는" 처럼 사용자 자신의 약을 가리키는 말
_MY_MEDS_WORDS = re.compile(r"내\s*약|내가\s*(먹는|먹고|복용)|복용\s*중")


def get_food_cautions(ctx: ToolContext) -> ToolResult:
    """약·음식 주의 정보 (F10). 질문의 약을 찾고, '내 약'을 말했을 때만 내 약도 확인한다.

    질문의 약을 못 찾았다고 내 약으로 대신 답하면, 다른 약(예: 타이레놀) 이야기처럼 보이므로 하지 않는다.
    """
    drug_ids = [h.drug_id for h in _search(ctx)]
    if _MY_MEDS_WORDS.search(ctx.search_text):
        drug_ids += [m.drug_id for m in ctx.my_meds.list(ctx.profile_id)]
    lines: list[str] = []
    for drug_id in dict.fromkeys(drug_ids):
        drug = ctx.client.get_drug(drug_id)
        if drug is None:
            continue
        cautions = ctx.client.get_food_cautions(drug_id)
        lines += [f"- {drug.product_name} + {c.food}: {c.caution}" for c in cautions]
        if not cautions:
            lines.append(f"- {drug.product_name}: 등록된 음식 주의 정보가 없습니다.")
    return ToolResult("\n".join(lines))


@dataclass(frozen=True)
class Tool:
    name: str
    label: str  # 화면에 보여 줄 이름
    description: str  # AI가 도구를 고를 때 읽는 설명
    run: Callable[[ToolContext], ToolResult]


TOOLS: dict[str, Tool] = {
    t.name: t
    for t in (
        Tool("search_drug_info", "약 정보 검색", "약의 효능·사용법·주의사항·부작용 등 약 자체에 대한 질문", search_drug_info),
        Tool("get_my_meds", "내 복약 목록", "사용자가 등록한 '내 약', 복용 중인 약, 복용 시간에 대한 질문", get_my_meds),
        Tool("check_interactions", "같이 먹어도 되는지 확인", "여러 약을 같이 먹어도 되는지, 겹치는 약이 있는지에 대한 질문", check_interactions),
        Tool("get_food_cautions", "음식 주의 정보", "약과 음식·술·음료를 같이 먹어도 되는지에 대한 질문", get_food_cautions),
    )
}

# 도구가 필요 없는 인사·감사·잡담
NO_TOOL = "none"

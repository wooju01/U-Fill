"""증상으로 약 찾기.

먼저 C 방식(2026-12-22 시험): AI가 질문을 정리(종류·찾을 낱말·제형) → 우리 약 데이터의 그 항목 조각을 의미 검색 →
리랭커로 거른 위 5개. 약을 찾는 질문이 아니면(음식·응급·잡담) 약을 찾지 않았다는 사실만 넘긴다.
C로 못 찾으면(LLM·임베딩·리랭커가 없거나, 형식이 틀리거나, 리랭커 점수가 기준선 밑) 예전 방식:
식약처 e약은요 효능 검색 → 규칙이 약 고르기.
"""

import logging
import re
from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor, wait
from dataclasses import dataclass, replace
from typing import NamedTuple

from app.core.exceptions import AppError, error_stage
from app.prompts.symptom_search import REWRITE, REWRITE_SCHEMA
from app.providers.drug_label.base import DrugLabel
from app.providers.llm.base import ChatTurn
from app.rules.symptoms import (
    mentions_medicine,
    ALCOHOL_TALK,
    _found_what,
    _quoted_subject,
    CONSULT_ONLY,
    SymptomDrug,
    alcohol_quote,
    efficacy_quote,
    keyword_excerpts,
    pick_drugs,
    symptom_evidence,
    symptom_observation,
    symptom_phrase,
    symptom_query_terms,
)
from app.schemas.chat import ChatSource, LabelSource
from app.services.chat_tools.base import ToolContext, ToolResult
from app.services.chat_tools import base as switch
from app.services.chat_tools.labels import (
    caution_fields as _caution_fields,
    card_section as _card_section,
)

logger = logging.getLogger(__name__)

# C 방식 설정 (scripts/rag_eval.py C와 같은 값)
C_SECTION = {"symptom": "효능", "side_effect": "부작용", "caution": "주의사항", "interaction": "상호작용"}
C_FORM_WORDS = {"바르는": ("연고", "크림", "겔", "로션", "외용", "스프레이", "패치", "플라스타", "카타플라스마"),
                "어린이": ("어린이", "키즈", "시럽", "현탁액", "소아")}
C_POOL, C_POOL_FORM, C_RERANK, C_PICK = 60, 400, 30, 5
# 증상(효능) 질문은 리랭커 위 3개만 카드로 (2026-12-24, 사용자 결정) — 약 5개를 견주는 일이 작은 모델에게 너무 커서
# 지시를 놓치고 답 한도에서 끊겼음(chat-0901·0928). 부작용·주의·병용 질문은 약마다 한 줄이라 그대로 5개
C_CARD_PICK = 3
# (2026-12-31) 증상 답 뒤 누가 먹을지만 말했을 때('7살 아이가 먹을 건데') 같은 증상 약을 다시 찾아 넘기는 수.
# 앞 답의 3개만으로는 아이가 먹을 수 있는 약을 말할 수 없었음 (실측: 속쓰림 약 3개 모두 15세 이상, DB에는 8세부터인 약이 있음).
# 1등과 점수 차이로 거르지 않는다 (C_RELATIVE를 쓰지 않음) — 그 사람이 먹을 수 있는지는 약마다 AI가 카드로 정한다
C_PERSON_PICK = 6
# 앞 답의 증상 낱말 — 증상 답의 '고른 기준' 줄 ('AI가 질문을 '속쓰림'(으)로 정리하고…')
PREVIOUS_SYMPTOM = re.compile(r"질문을 '([^']+)'\(으\)로 정리")
C_DOC_CHARS = 500  # 리랭커에 넘기는 약 하나의 글 길이
# 리랭커 1등 점수가 이보다 낮으면 맞는 약이 없다고 보고, 2등부터는 1등 점수의 C_RELATIVE[종류]배 밑이면 뺀다
# (2026-12-23 시험, 0.001에서 올림). 실측(chat-1115): 기준 0.001이면 5개가 늘 채워져 잠 질문에 카페인 약('졸음에 사용'),
# 콧물약 졸림 질문에 졸피뎀(넘어간 글은 빈도 기준 머리말뿐)이 섞임. 리랭커 점수는 설명서 말이면 0.6~0.9대, 엉뚱하면 0.01 안팎
C_THRESHOLD = 0.01
# (2026-12-23) 상대 기준은 증상 질문에만 0.7. 실측(rerank_cmp): '불면에 쓰는 약' 1등 0.888, 카페인 약('졸음에 사용') 0.532(60%)
# — 30%로는 못 거름. 속쓰림·복통은 위 5개가 1등의 85% 이상이라 0.7이면 그대로. 부작용 질문은 설명서 머리말
# ('이상반응 … 위약과 비슷')이 1등(0.52)을 차지하고 정작 '졸음'이 적힌 지르텍이 0.14라, 상대 기준을 걸면 맞는 약이 빠져서 안 씀
C_RELATIVE = {"symptom": 0.7}
# (2026-12-24 시험) 약 종류의 부작용·주의·병용 질문('감기약 먹고 운전해도 돼?')은 먼저 효능 글을 '{종류}에 쓰는 약'으로 리랭커에
# 보내 1등의 30% 밑을 뺀 뒤, 남은 약에서 그 항목을 찾는다. 효능 글자만 보면 '감기로 인한 발열'이 적힌 이부프로펜도 감기약으로
# 통과해 위 5개 중 4개가 이부프로펜이었음(chat-1226·1329). 처음 30%로 했더니 이부프로펜(효능이 '관절염…'으로 시작, 0.26~0.37)이
# 1등(0.892)의 30%를 넘어 30개 중 29개가 남았고, 졸음 점수는 모두 0.002~0.064라 이부프로펜이 다시 위로 옴(실측) →
# 50%로 올리고, 남은 약은 두 점수를 곱한 순서로 고른다 (사용자 결정)
C_TYPE_RELATIVE = 0.5
# 리랭커에 보내는 질문 모양 (2026-12-23 시험). 낱말 하나('불면')만 보내면 '불면을 고치는 약'이라는 방향이 없어
# 같은 주제의 반대 약('졸음에 사용')도 가깝게 봄. 실측: '속쓰림' 1등 0.64 → '속쓰림에 쓰는 약' 0.94
C_QUERY = {
    "symptom": "{}에 쓰는 약",
    # 부작용은 낱말 그대로 (2026-12-23 되돌림 — 실측 chat-1150: '졸림 부작용이 나타날 수 있는 약'으로 보내자
    # 이름에 '졸'이 든 졸리민정·마그네슘약이 끌려와 콧물약 졸림 질문이 더 나빠짐)
    "side_effect": "{}",
    "caution": "{}일 때 주의해야 하는 약",
    "interaction": "{}와 함께 먹을 때 주의해야 하는 약",
}
C_WHERE = "우리 약 데이터(식약처 설명서)"
# 질문 정리 전에 생각할 토큰 (2026-12-23 시험). 생각을 끄면 사용자 말을 그대로 옮겨 '명치 쓰림'·'입안 헐음'처럼
# 설명서에 없는 말로 찾았고, 생각 256이면 '속쓰림'·'구내염'으로 바꿨지만 한 번에 2~4초 → 15초 (실측)
C_THINK = 128
# AI가 질문을 '응급'으로 정리하면 코드가 답 맨 앞에 붙이는 안내 (판단은 AI, 안내 문장은 코드 — 2026-12-22 사용자 결정)
EMERGENCY_NOTE = "지금 상황이 위급할 수 있어요. 바로 119에 전화하거나 가까운 응급실로 가세요."
# 약을 찾는 질문이 아니라고 AI가 정했을 때 넘기는 사실 (무엇을 말할지는 AI가 정한다)
C_NOT_DRUG = {
    # (2026-12-29) '일반 건강 상식으로 답할 수 있는 질문'이라고 적었더니 AI가 그 말을 답 첫 문장으로 옮기거나
    # '자료가 없어 답할 수 없다'고만 함(실측 chat-1046·1353) → 무엇을 답하면 되는지만 적는다
    "food": "[질문 분류: 음식·생활] 약이 아니라 음식·음료·생활 습관이 괜찮은지 묻는 질문이라 약 자료는 찾지 않았음. "
    "그 음식·습관이 사용자가 말한 병·상황(혈당·혈압·간·위·임신·수유 등)에 어떤지를 일반 건강 지식으로 바로 답하면 됨.",
    "emergency": "[질문 분류: 응급] 지금 생명이 위험할 수 있는 상황으로 보여 약을 찾지 않았음.",
    "none": "[질문 분류: 약·건강과 관계없음] 약을 찾지 않았음.",
    # (2026-12-22) 이름을 말한 약이 무엇인지 묻는 질문 — 우리 DB에 없는 이름이면 잡담으로 빠져 도구 없이 짐작해 답했음
    # (실측 chat-1627·1723: '알레그라는 무슨 약이야?'). 바로가기 없이 계획으로 가고, 계획이 증상 도구를 골라도 이 사실만 준다
    "drug": "[질문 분류: 약 이름 질문] 증상이 아니라 이름을 말한 약을 묻는 질문이라 증상으로는 찾지 않았음. "
    "그 이름으로 우리 약 검색·식약처 약 설명서를 찾을 수 있음.",
    # (2026-12-22) 앞 답의 약끼리 비교·고르기 — 증상으로 새로 찾으면 엉뚱한 약이 근거로 붙었음
    # (실측 chat-1535: '그중에 위에 부담이 덜한 건?'을 '위장약'으로 찾아 위장약 5개가 근거로 붙음). 계획이 설명서를 찾게 사실만 준다
    "previous": "[질문 분류: 앞 답의 약 비교] 새 약은 찾지 않았음. 앞 답에서 보여 준 약을 비교하려면 "
    "그 약 이름으로 설명서(부작용·주의사항 등)를 찾아 견줄 수 있음.",
}


@dataclass(frozen=True)
class _Plan:
    kind: str
    keywords: str
    form: str
    drug_type: str = ""  # 약 종류가 쓰이는 증상 ('콧물약' → 콧물). 부작용·주의·병용 질문에서 효능으로 먼저 거른다


def question_kind(ctx: ToolContext) -> str | None:
    """질문 종류(symptom·side_effect·caution·interaction·food·emergency·none). C를 쓸 수 없거나 실패하면 None.
    정리 결과는 ctx에 담아 두어 같은 질문에서 증상 도구가 다시 묻지 않는다."""
    if not (ctx.llm and ctx.embedder and ctx.reranker):
        return None
    try:
        plan = _c_plan(ctx)
    except AppError as exc:
        logger.warning("질문 정리 실패: %s", exc.code)
        return None
    return plan.kind if plan else None


def _c_plan(ctx: ToolContext) -> _Plan | None:
    """AI가 질문을 정리한다. 지원하지 않거나 형식이 틀리면 None."""
    if "plan" in ctx.question_plan:
        return ctx.question_plan["plan"]
    plan = _ask_plan(ctx)
    ctx.question_plan["plan"] = plan
    return plan


def _plan_text(value) -> str:
    """질문 정리 칸 글자. 형식 강제 없이 받은 답은 목록(["두통", "발열"])일 수 있어 쉼표로 잇는다."""
    if isinstance(value, list):
        value = ", ".join(str(v) for v in value)
    return re.sub(r"\s+", " ", str(value or "")).strip()


def _ask_plan(ctx: ToolContext) -> _Plan | None:
    last = ctx.last_question or ctx.asked
    earlier = ctx.question.replace(last, "").strip() if ctx.question else ""
    content = f"앞 질문: {earlier}\n지금 질문: {last}" if earlier else last
    with error_stage("증상 질문 정리"):
        raw = ctx.llm.chat_json_plan(REWRITE, [ChatTurn("user", content)], REWRITE_SCHEMA, C_THINK)
    if not raw or raw.get("kind") not in (*C_SECTION, *C_NOT_DRUG):
        return None
    # 어댑터 요청은 형식 강제 없이 받으므로(2026-12-30) 스키마가 막던 제형 값도 여기서 거른다 — 목록 밖이면 빈칸
    form = str(raw.get("form", ""))
    if form not in REWRITE_SCHEMA["properties"]["form"]["enum"]:
        form = ""
    plan = _Plan(raw["kind"], _plan_text(raw.get("keywords")), form, _plan_text(raw.get("drug_type")))
    # (2026-12-30) 약 종류를 채운 병용인데 지금 질문에 약을 가리키는 말이 없으면 앞뒤가 안 맞는 결과 — 약 없이 증상과 술만
    # 물은 것('머리가 아픈데 술 마시면 괜찮겠지')이라 food로 본다. 실측: 어댑터가 '두통약 먹은 날 술' 학습 문장을 따라
    # interaction·두통으로 정리해 두통약 상호작용 글에서 '술'을 찾고 약마다 '술 낱말 없음'만 답했음
    if switch.PLAN_FIXES and plan.kind == "interaction" and plan.drug_type and not mentions_medicine(last):
        logger.info("질문 정리: 약 없는 병용 → food")
        plan = _Plan("food", "", plan.form, "")
    return plan


def emergency_result() -> ToolResult:
    """응급 문장 규칙(chat_guard.EMERGENCY_PATTERNS)에 걸린 질문의 결과 — AI 질문 정리 없이 같은 사실과 119 안내."""
    return ToolResult(C_NOT_DRUG["emergency"], notices=(EMERGENCY_NOTE,))


def _c_find(ctx: ToolContext, question: str, person_for: str = "") -> ToolResult | None:
    """C 방식. None이면 예전 방식으로 찾는다. person_for면 질문 정리 대신 그 증상 낱말로 다시 찾는다 (누가 먹을지 질문)."""
    if not (ctx.llm and ctx.embedder and ctx.reranker):
        return None
    try:
        plan = _Plan("symptom", person_for, "") if person_for else _c_plan(ctx)
        if plan is None:
            return None
        if plan.kind in C_NOT_DRUG:
            notices = (EMERGENCY_NOTE,) if plan.kind == "emergency" else ()
            return ToolResult(C_NOT_DRUG[plan.kind], notices=notices)
        # (2026-12-24 시험) 약 종류의 부작용을 통째로 물으면('감기약 부작용이 뭐야', 찾을 말 없음) 그 종류에 맞는 약을
        # 효능으로 찾아 증상 질문처럼 카드로 넘긴다 — 카드에 부작용 칸이 있고 답은 약마다 따로 쓴다
        # (같은 날) 약 종류의 주의 질문('임신 중인데 진통제 먹어도 돼?')도 같은 길 — 질문 정리가 사람 칸(임부)을 자주 비우거나
        # 칸을 뒤바꿔서(실측: 찾을 말 '통증'·종류 '진통제') 찾을 말에 기대지 않고, 약마다 쓰는 AI가 사용자 말을 보고 카드에서 찾는다
        type_only = bool(plan.drug_type) and (
            (plan.kind == "side_effect" and not plan.keywords) or plan.kind == "caution"
        )
        if not plan.keywords and not type_only:
            return None
        as_cards = plan.kind == "symptom" or type_only
        rank_kind = "symptom" if as_cards else plan.kind
        section = "효능" if type_only else C_SECTION[plan.kind]
        # 약 종류를 말했으면('콧물약 먹으면 졸려?') 효능에 그 낱말이 적힌 약 중에서만 찾는다. 증상 질문은 찾을 말이 곧 효능이라 안 씀
        # 끝의 '약·제'는 뗀다 — 질문 정리가 종류에 '진통제'를 적으면 효능 글에 그 글자가 거의 없다
        type_words = [] if plan.kind == "symptom" else [
            w for w in (re.sub(r"(?<=..)[약제]$", "", x) for x in re.split(r"[,\s·/]+", plan.drug_type)) if len(w) >= 2
        ]
        word = (" ".join(type_words) or plan.drug_type) if type_only else plan.keywords
        with error_stage("증상 낱말 임베딩"):
            vector = ctx.embedder.embed([word])[0]
        with ctx.db_lock:
            # 증상에 먹을 약을 소개할 때는 일반의약품만 (2026-12-23 사용자 결정 — 실측: '명치 쓰림·메스꺼움'에
            # 효능에 '구역·구토'가 적힌 정신과 약(클로르프로마진)·항암제가 나옴). 약 종류('감기약')를 물을 때도 일반의약품만
            # (2026-12-24 사용자 결정 — 사람들이 말하는 '감기약'은 약국에서 사는 약). 제품을 말하지 않은 부작용·주의·병용 질문만 모든 약
            hits = ctx.retriever.search_section(
                vector, section, C_POOL_FORM if plan.form else C_POOL, otc_only=plan.kind == "symptom" or bool(type_words),
                efficacy_words=type_words,
            )
        if plan.form in C_FORM_WORDS:
            narrowed = [h for h in hits if any(w in h.product_name for w in C_FORM_WORDS[plan.form])]
            hits = narrowed or hits
        hits = hits[:C_RERANK]
        if not hits and type_words:
            # 그 종류의 약은 있는데 그 항목이 맞는 약이 없음 — 다른 약으로 채우지 않고 사실만 넘긴다 (말은 AI가)
            what = "" if type_only else f"{section}에 '{plan.keywords}'와(과) 맞는 "
            return ToolResult(f"[찾은 결과] 우리 약 데이터의 일반의약품에서 효능에 '{plan.drug_type}'이(가) 적힌 약 중 "
                              f"{what}약을 찾지 못했음.")
        type_scores: dict[int, float] = {}
        if type_words and not type_only and hits:
            hits, type_scores = _type_filter(ctx, plan.drug_type, hits)
        if not hits:
            return None
        with error_stage("증상 약 리랭커"):
            scores = ctx.reranker.rerank(
                C_QUERY[rank_kind].format(word),
                [f"{h.product_name} · {section}: {h.snippet[:C_DOC_CHARS]}" for h in hits],
            )
        # 약 종류 질문이면 '그 종류다운 정도 × 그 항목이 맞는 정도'로 순서를 정한다 (기준 검사는 항목 점수 그대로)
        ranked = sorted(
            zip(hits, scores, strict=True), key=lambda x: -x[1] * type_scores.get(x[0].drug_id, 1.0)
        )[:C_PERSON_PICK if person_for else C_PICK]
        best = max(score for _, score in ranked)
        logger.info("증상 C 방식: %s · %s%s · 리랭커 1등 %.3f", plan.kind, section,
                    f" · {plan.form}" if plan.form else "", best)
        if best < C_THRESHOLD:
            return None
        floor = C_THRESHOLD if person_for else max(C_THRESHOLD, best * C_RELATIVE.get(rank_kind, 0.0))
        picked = [h for h, score in ranked if score >= floor]
        if as_cards:
            picked = picked[:C_PERSON_PICK if person_for else C_CARD_PICK]
        with ctx.db_lock:
            details = {h.drug_id: ctx.drug_repo.get_drug(h.drug_id) for h in picked}
        if as_cards:
            _fill_ingredients(ctx, details)
    except AppError as exc:
        # C가 실패해도 예전 방식으로 찾는다 (리랭커를 처음 받는 중·시간 초과 등)
        logger.warning("증상 C 방식 실패 → 예전 방식: %s", exc.code)
        return None

    def cautions(drug_id: int) -> str:
        d = details.get(drug_id)
        return "\n".join(s.body for s in d.sections if s.section_type in ("주의사항", "상호작용")) if d else ""

    drugs = [SymptomDrug(h.product_name, h.snippet, cautions(h.drug_id)) for h in picked]
    terms = [word]
    among = f"효능에 '{plan.drug_type}'이(가) 적힌 일반의약품의 " if type_words and not type_only else ""
    basis = (f"**고른 기준** AI가 질문을 '{word}'(으)로 정리하고, 우리 약 데이터에서 {among}{section} 글 중 "
             "그 말과 가장 잘 맞는 약을 리랭커로 골랐어요. 근거 카드를 누르면 약 정보를 볼 수 있어요.")
    if person_for:
        basis = (f"**고른 기준** 앞 질문을 '{word}'(으)로 정리한 약을 우리 약 데이터에서 다시 찾아, 약마다 설명서에 "
                 "말씀하신 분이 먹을 수 있는지 적혀 있는지 봤어요. 근거 카드를 누르면 약 정보를 볼 수 있어요.")
    if type_only:
        basis = (f"**고른 기준** 약 종류 '{word}'에 쓰는 일반의약품을 우리 약 데이터의 효능 글로 찾아 리랭커로 골랐어요. "
                 "부작용은 제품마다 달라 예로 보여 드려요. 근거 카드를 누르면 약 정보를 볼 수 있어요.")
    sources = [
        ChatSource(drug_id=h.drug_id, kind=h.kind, product_name=h.product_name, section_type=section, source=h.source)
        for h in picked
    ]
    cards: list[list[str]] = []
    if as_cards:
        shown = _quoted_subject("·".join(terms))
        cards = _cards(_c_card_drugs(picked, details))
        observation = _card_observation(
            _found_what(C_WHERE, "효능", terms, shown, "맞는"), len(picked), cards, drugs, question,
        )
    else:
        observation = _keyword_observation(plan, section, picked, details)
    return ToolResult(
        observation,
        sources=sources,
        appendix=symptom_evidence(
            terms, drugs, question, [], where=C_WHERE, section=section, basis=basis, matched="맞는", quotes=False, closing=False
        ),
        drug_names=tuple(d.name for d in drugs),
        symptom_section="" if as_cards else section,
        # 부작용·주의·병용 질문은 카드가 없음 (약마다 따로 쓰지 않음)
        symptom_cards=_one_card_each(cards, drugs, question) if cards else (),
        symptom_focus=f"person:{word}" if person_for else (f"{plan.kind}:{word}" if type_only else ""),
    )


def find_for_person(ctx: ToolContext, previous_answer: str) -> ToolResult | None:
    """(2026-12-31) 증상 답 바로 뒤에 누가 먹을지만 말한 질문 — 앞 답의 증상 낱말로 약을 넓게 다시 찾는다.
    앞 답이 증상 답이 아니거나(고른 기준 줄 없음) 찾지 못하면 None (그때는 앞 답 약 비교로)."""
    m = PREVIOUS_SYMPTOM.search(previous_answer or "")
    if not m:
        return None
    return _c_find(ctx, ctx.last_question or ctx.asked, person_for=m.group(1))


# 증상 질문 카드: 약마다 넘기는 항목과 한 항목 길이 (2026-12-23 시험 — 300은 시험값)
CARD_SECTIONS = ("사용법", "부작용", "주의사항")  # 보관법·상호작용은 증상 질문에 넣지 않음
# 항목 길이(CARD_WHOLE)·주의사항 나누기는 labels.py (비교 질문 자료도 같이 씀, 2026-12-24)


CARD_INGREDIENT_WAIT = 6  # 성분이 빈 약을 식약처에서 받을 때 기다리는 최대 초 (늦은 건 버림)


def _fetch_ingredients(ctx: ToolContext, codes: list[str]) -> dict[str, list[str]]:
    """품목기준코드마다 성분을 식약처 허가정보 → DUR로 동시에 받는다. 최대 CARD_INGREDIENT_WAIT초, 늦거나 실패한 코드는 뺀다."""
    fetch = getattr(ctx.label, "ingredients_of", None)
    codes = list(dict.fromkeys(c for c in codes if c))
    if fetch is None or not codes:
        return {}
    pool = ThreadPoolExecutor(max_workers=len(codes))
    futures = {pool.submit(fetch, code): code for code in codes}
    done, late = wait(futures, timeout=CARD_INGREDIENT_WAIT)
    # 늦은 조회는 기다리지 않고, 끝나면 DB에 저장해 다음 질문부터 쓴다 (2026-12-23 실측: 허가정보 10초·시간 초과 뒤 DUR 49초)
    if ctx.save_ingredients is not None:
        for future in late:
            future.add_done_callback(lambda f, code=futures[future]: _save_late(ctx, code, f))
    pool.shutdown(wait=False)
    found: dict[str, list[str]] = {}
    for future in done:
        try:
            names = future.result()
        except Exception:
            logger.warning("증상 카드 성분 조회 실패")
            continue
        if names:
            found[futures[future]] = list(names)
    if late:
        logger.info("증상 카드 성분: %d개는 %d초 안에 못 받아 성분 없이 씀", len(late), CARD_INGREDIENT_WAIT)
    return found


def _save_late(ctx: ToolContext, code: str, future) -> None:
    try:
        if names := future.result():
            ctx.save_ingredients(code, list(names))
    except Exception:
        logger.warning("증상 카드 성분: 늦은 조회 실패")


def _fill_ingredients(ctx: ToolContext, details: dict) -> None:
    """C 방식 카드에 넣을 약 중 성분이 빈 약(e약은요에는 성분 칸이 없음)만 식약처에서 받아 채우고 DB에 저장한다.

    늦거나 실패한 약은 카드에 '확인하지 못함'으로 쓴다. (2026-12-23 사용자 결정 — 파모콤푸츄정처럼 성분이 비면 AI가 약끼리
    성분 차이를 말할 수 없었음)"""
    empty = [d for d in details.values() if d is not None and not d.ingredients and d.item_code and d.kind == "human"]
    found = _fetch_ingredients(ctx, [d.item_code for d in empty])
    save = getattr(ctx.drug_repo, "set_ingredients", None)
    for d in empty:
        if not (names := found.get(d.item_code)):
            continue
        details[d.id] = d.model_copy(update={"ingredients": names})
        try:
            if ctx.save_ingredients is not None:
                ctx.save_ingredients(d.item_code, names)
            elif save is not None:
                with ctx.db_lock:
                    save(d.id, names)
        except Exception:
            logger.warning("증상 카드 성분 저장 실패")


def _fill_label_ingredients(ctx: ToolContext, labels: list[DrugLabel]) -> list[DrugLabel]:
    """예전 방식(e약은요 효능 검색)으로 찾은 설명서의 빈 성분을 채운다. 응답 뒤 DB에 저장할 때 성분도 함께 들어간다."""
    found = _fetch_ingredients(ctx, [label.item_code for label in labels if not label.ingredients])
    return [
        replace(label, ingredients=tuple(found[label.item_code]))
        if not label.ingredients and label.item_code in found else label
        for label in labels
    ]


class _CardDrug(NamedTuple):
    """카드에 넣을 약 하나: 이름·성분·항목 글을 꺼내는 함수(항목 이름 → 글)·효능이 없을 때 쓸 글."""

    name: str
    ingredients: Sequence[str]
    section_of: Callable[[str], str]
    efficacy_fallback: str = ""


def _card_fields(d: _CardDrug) -> list[tuple[str, str]]:
    """약 한 장의 칸: 성분(못 찾았으면 그렇다고 — AI가 성분을 짐작하지 않게)·효능(통째로)·사용법·부작용·주의사항."""
    fields = [("성분", ", ".join(d.ingredients) if d.ingredients else "설명서에서 확인하지 못함"),
              ("효능", d.section_of("효능").strip() or d.efficacy_fallback.strip())]
    for section in CARD_SECTIONS:
        if not (body := d.section_of(section)).strip():
            continue
        if section == "주의사항":
            fields += _caution_fields(body)
        else:
            fields.append((section, _card_section(body)))
    return fields


def _cards(drugs: list[_CardDrug]) -> list[list[str]]:
    """약마다 카드 한 장.

    (2026-12-24) 효능이 같은 약을 한 장으로 묶던 것은 뺌 — 증상 답을 리랭커 위 3개로 줄여 견줄 일이 적어졌고,
    묶은 줄에서 약마다 다른 주의('상의'와 '금지')를 섞어 말했음(chat-0928 베루본에스정). 무엇을 말할지는 AI"""
    return [[f"[{d.name}]"] + [f"- {label}: {text}" for label, text in _card_fields(d)] for d in drugs]


def _card_observation(header: str, drugs_in_cards: int, cards: list[list[str]], drugs: list, question: str,
                      consult=()) -> str:
    """증상(효능) 질문: 약마다 성분·효능·사용법·부작용·주의사항을 한 장으로 넘긴다 (C 방식·예전 방식 공통).

    효능 첫 문장만 넘기면 효능이 비슷한 약(에스코판정·싸이베린정)이 AI에게 똑같아 보여 같은 말을 되풀이했음
    (2026-12-23 실측). 무엇을 골라 말할지는 AI가 정한다. 술 이야기면 음주 주의 원문은 그대로 붙인다."""
    lines = [f"{header} {drugs_in_cards}개 (약마다 설명서 요점):"]
    for card in cards:
        lines += card
    if ALCOHOL_TALK.search(question):
        lines += [f"- {d.name} 설명서의 음주 주의: {q}" for d in drugs if (q := alcohol_quote(d))]
    lines += list(consult)
    return "\n".join(lines)


def _one_card_each(cards: list[list[str]], drugs: list, question: str) -> tuple[tuple[str, str], ...]:
    """답을 약마다 따로 쓸 때 줄 카드: (약 이름, 그 약 카드 글). 술 이야기면 그 약의 음주 주의 원문도 그 카드에."""
    out = []
    for card, drug in zip(cards, drugs, strict=True):
        lines = list(card[1:])
        if ALCOHOL_TALK.search(question) and (quote := alcohol_quote(drug)):
            lines.append(f"- 설명서의 음주 주의: {quote}")
        out.append((drug.name, "\n".join(lines)))
    return tuple(out)


def _c_card_drugs(picked: list, details: dict) -> list[_CardDrug]:
    out = []
    for h in picked:
        d = details.get(h.drug_id)
        if d is None:
            out.append(_CardDrug(h.product_name, (), lambda _s: "", h.snippet))
            continue
        out.append(_CardDrug(
            h.product_name, d.ingredients,
            lambda name, d=d: "\n".join(s.body for s in d.sections if s.section_type == name), h.snippet,
        ))
    return out


def _keyword_observation(plan: "_Plan", section: str, picked: list, details: dict) -> str:
    """부작용·주의사항·상호작용 질문: 약마다 그 항목 글 전체 대신 찾을 말이 적힌 곳만 원문으로 넘긴다.

    적혀 있지 않으면 그 사실만 (리랭커가 비슷한 글로 골랐을 뿐). 어느 약이 해당되는지 말하는 건 AI.
    (2026-12-23, 실측 chat-1356: 부작용 목록을 통째로 옮기다 답이 끊기고, '졸음'이 없는 약도 졸음 약처럼 나열됨)"""
    lines = [f"[찾은 결과] {C_WHERE}의 {section} 글이 '{plan.keywords}'와(과) 가까운 약 {len(picked)}개 "
             f"(약마다 그 말이 적힌 곳만 원문으로 옮김):"]
    for h in picked:
        d = details.get(h.drug_id)
        text = "\n".join(s.body for s in d.sections if s.section_type == section) if d else h.snippet
        found = keyword_excerpts(text, plan.keywords)
        if found:
            lines.append(f"- {h.product_name}: {section}에 적혀 있음 — " + " / ".join(f'"{x}"' for x in found))
        else:
            lines.append(f"- {h.product_name}: {section} 글에 '{plan.keywords}' 낱말은 없음")
    return "\n".join(lines)


def _type_filter(ctx: ToolContext, drug_type: str, hits: list) -> tuple[list, dict[int, float]]:
    """약 종류 질문: 효능 글이 '{종류}에 쓰는 약'과 1등의 C_TYPE_RELATIVE배 이상 맞는 약만 남기고, 그 점수(약 번호별)도 준다."""
    with ctx.db_lock:
        details = {h.drug_id: ctx.drug_repo.get_drug(h.drug_id) for h in hits}

    def efficacy(h) -> str:
        d = details.get(h.drug_id)
        return "\n".join(sec.body for sec in d.sections if sec.section_type == "효능") if d else ""

    with error_stage("약 종류 리랭커"):
        scores = ctx.reranker.rerank(
            C_QUERY["symptom"].format(drug_type),
            [f"{h.product_name} · 효능: {efficacy(h)[:C_DOC_CHARS]}" for h in hits],
        )
    floor = max(C_THRESHOLD, max(scores, default=0.0) * C_TYPE_RELATIVE)
    kept = [(h, score) for h, score in zip(hits, scores, strict=True) if score >= floor]
    logger.info("약 종류 거르기: '%s' %d개 → %d개 (1등 %.3f)", drug_type, len(hits), len(kept), max(scores, default=0.0))
    return [h for h, _ in kept], {h.drug_id: score for h, score in kept}


# 내 약에서 찾을 때 볼 항목: 졸음 같은 부작용은 주의사항('운전 금지')에도 적혀 있다
_MY_SECTIONS = {
    "side_effect": ("부작용", "주의사항"),
    "caution": ("주의사항",),
    "interaction": ("상호작용", "주의사항"),
}
_MY_DRUGS_LIMIT = 20


def _my_drugs_check(ctx: ToolContext) -> ToolResult:
    """내 약·내 기록에 나온 약마다 설명서에 찾을 말이 적혀 있는지 원문 그대로 (어느 약이 해당되는지 말하는 건 AI)."""
    plan = None
    if ctx.llm and ctx.embedder and ctx.reranker:
        try:
            plan = _c_plan(ctx)
        except AppError as exc:
            logger.warning("질문 정리 실패: %s", exc.code)
    keywords = (plan.keywords if plan else "") or symptom_phrase(ctx.search_text) or ctx.search_text
    sections = _MY_SECTIONS.get(plan.kind if plan else "", ("부작용", "주의사항"))
    drugs = ctx.my_drugs["items"][:_MY_DRUGS_LIMIT]
    if not drugs:
        return ToolResult("[내 약에서 찾음] 내 약·내 기록에 확인할 약이 없음.")
    where = "·".join(sections)
    lines = [f"[내 약에서 찾음] 위 '내 약·내 기록'에 나온 약의 설명서({where})에서만 '{keywords}'을(를) 찾았음 — 다른 약은 찾지 않았음."]
    found, missing = [], []
    repo = ctx.drug_repo
    for name, drug_id in drugs:
        detail = None
        if drug_id is not None:
            try:
                with ctx.db_lock:
                    detail = repo.get_drug(drug_id)
            except Exception:  # 한 약을 못 읽어도 나머지는 본다
                logger.warning("내 약 설명서 읽기 실패: 약 번호 %s", drug_id)
        texts = {sec.section_type: sec.body for sec in (detail.sections if detail else []) if sec.section_type in sections}
        if not texts:
            missing.append(name)
            continue
        hits = keyword_excerpts("\n".join(texts.values()), keywords) if keywords else []
        if hits:
            found.append(name)
            lines.append(f"- {name}: 적혀 있음 — " + " / ".join(f'"{x}"' for x in hits))
        else:
            lines.append(f"- {name}: {where}에 '{keywords}' 낱말은 없음 (같은 뜻을 다른 말로 적었을 수는 있음)")
    if missing:
        lines.append(f"- 우리 약 데이터에 설명서가 없어 확인하지 못한 약: {', '.join(missing)}")
    logger.info("내 약에서 찾기: %d개 중 적힘 %d · 설명서 없음 %d", len(drugs), len(found), len(missing))
    return ToolResult("\n".join(lines))


def find_drugs_by_symptom(ctx: ToolContext) -> ToolResult:
    """증상 → 식약처 e약은요 효능 검색. AI는 검색어에 증상 낱말을 적고, 약은 규칙이 고른다(효능 첫 문장에 그 증상이 있는 약).

    AI가 사전에 없는 표현을 해석해 적은 구절('눈의 피로')을 먼저 찾고, 없으면 사전 낱말로 찾는다.
    어지러움처럼 원인이 여러 가지인 증상은 찾지 않고 상담 안내만 넘긴다.
    """
    question = ctx.last_question or ctx.asked
    if "items" in ctx.my_drugs:
        # 이번 질문에서 내 약을 봤으면('내가 먹는 약 중에 졸리게 하는 거 있어?') 우리 약 데이터 전체가 아니라 내 약 설명서에서만 찾는다
        # (2026-12-24 실측 chat-1611: 내 약 목록을 보고도 DB 전체를 찾아 내 약이 아닌 알레그라·지르텍이 근거로 붙음)
        return _my_drugs_check(ctx)
    if (c_result := _c_find(ctx, question)) is not None:
        return c_result
    plan = ctx.question_plan.get("plan")
    if plan is not None and plan.kind in ("side_effect", "caution", "interaction") and plan.drug_type:
        # 약 종류 질문인데 C가 못 찾음 — 예전 방식(e약은요 효능 검색)은 증상 질문용이라 증상 답이 되어 버린다. 사실만 넘긴다
        return ToolResult(f"[찾은 결과] 우리 약 데이터에서 '{plan.drug_type}'에 쓰는 약 중 질문에 맞는 약을 찾지 못했음.")
    terms = symptom_query_terms(ctx.search_text, question)
    consult = [CONSULT_ONLY[t] for t in terms if t in CONSULT_ONLY]
    terms = [t for t in terms if t not in CONSULT_ONLY]
    found: dict[str, list[DrugLabel]] = {}
    phrase = symptom_phrase(ctx.search_text)
    # AI 구절은 사전 낱말을 품을 때만 쓴다 ('눈의 피로'는 피로를 품음. '아픔'처럼 질문의 증상과
    # 동떨어진 구절은 사전 낱말로 찾는다 — 실측 E4B가 '아픔'으로 찾아 치질 연고를 소개함)
    if (
        phrase
        and phrase not in terms
        and phrase not in CONSULT_ONLY
        and (not terms or any(t in phrase for t in terms))
        and (labels := ctx.label.find_by_efficacy(phrase))
    ):
        found = {phrase: labels}
    else:
        found = {term: ctx.label.find_by_efficacy(term) for term in terms}
    # 아무것도 못 찾으면 결과 없음 → AI가 다음 자료를 고르고, 끝내 자료가 없으면 일반 건강 정보로 답한다
    # (예전에는 '찾지 못함' 문장을 결과로 넘겨 AI가 그 한 줄만 보고 답했음)
    if not consult and not any(found.values()):
        return ToolResult("")
    by_name = {label.product_name: label for labels in found.values() for label in labels}
    picked = pick_drugs(
        {
            term: [
                SymptomDrug(label.product_name, label.section("효능"), f"{label.section('주의사항')}\n{label.section('상호작용')}")
                for label in labels
            ]
            for term, labels in found.items()
        },
        # 정식 방식은 C 방식과 같이 카드 3장 (예전 규칙 모드는 5개 그대로)
        limit=C_CARD_PICK,
    )
    labels = [by_name[d.name] for d in picked]
    # 정식 방식: C 방식과 같은 카드로 넘기려고 빈 성분을 식약처에서 채운다 (DB가 비어 처음 묻는 사람도 같은 답, 2026-12-23)
    labels = _fill_label_ingredients(ctx, labels)
    # 찾은 설명서는 응답 뒤에 우리 약 데이터에 저장한다 (다음에 그 약 이름을 물으면 우리 DB에서 찾음)
    ctx.found_labels.extend(labels)
    # 근거 카드: 약마다 효능 원문, 술 이야기면 음주 주의 원문도 (누르면 의약품안전나라 설명서)
    sources: list[LabelSource] = []
    for drug, label in zip(picked, labels, strict=True):
        cite = {"product_name": label.product_name, "source": label.source, "url": label.url}
        sources.append(LabelSource(section_type="효능", quote=efficacy_quote(drug), **cite))
        if ALCOHOL_TALK.search(question) and (quote := alcohol_quote(drug)):
            sources.append(LabelSource(section_type="주의사항", quote=quote, **cite))
    # 근거 문구에는 약이 나온 낱말만 ('눈이·침침'처럼 결과 없는 낱말까지 보이지 않게)
    shown = [t for t, labels in found.items() if labels] or list(found)
    one_each: tuple[tuple[str, str], ...] = ()
    if picked:
        header = _found_what("식약처 e약은요", "효능", shown, _quoted_subject("·".join(shown)), "적힌")
        cards = _cards([_CardDrug(label.product_name, label.ingredients, label.section) for label in labels])
        observation = _card_observation(header, len(labels), cards, picked, question, consult)
        if not consult:
            one_each = _one_card_each(cards, picked, question)
    else:
        observation = symptom_observation(shown, picked, question, consult)
    return ToolResult(
        observation,
        label_sources=sources,
        appendix=symptom_evidence(
            shown, picked, question, consult, quotes=False, closing=False
        ),
        drug_names=tuple(d.name for d in picked),
        symptom_cards=one_each,
    )

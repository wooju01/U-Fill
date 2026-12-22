"""증상으로 약 찾기.

먼저 C 방식(2026-12-22 시험): AI가 질문을 정리(종류·찾을 낱말·제형) → 우리 약 데이터의 그 항목 조각을 의미 검색 →
리랭커로 거른 위 5개. 약을 찾는 질문이 아니면(음식·응급·잡담) 약을 찾지 않았다는 사실만 넘긴다.
C로 못 찾으면(LLM·임베딩·리랭커가 없거나, 형식이 틀리거나, 리랭커 점수가 기준선 밑) 예전 방식:
식약처 e약은요 효능 검색 → 규칙이 약 고르기.
"""

import logging
import re
from dataclasses import dataclass

from app.core.exceptions import AppError, error_stage
from app.prompts.symptom_search import REWRITE, REWRITE_SCHEMA
from app.providers.drug_label.base import DrugLabel
from app.providers.llm.base import ChatTurn
from app.rules.symptoms import (
    ALCOHOL_TALK,
    CONSULT_ONLY,
    SymptomDrug,
    alcohol_quote,
    efficacy_quote,
    pick_drugs,
    symptom_evidence,
    symptom_observation,
    symptom_phrase,
    symptom_query_terms,
)
from app.schemas.chat import ChatSource, LabelSource
from app.services.chat_tools.base import ToolContext, ToolResult

logger = logging.getLogger(__name__)

# C 방식 설정 (scripts/rag_eval.py C와 같은 값)
C_SECTION = {"symptom": "효능", "side_effect": "부작용", "caution": "주의사항", "interaction": "상호작용"}
C_FORM_WORDS = {"바르는": ("연고", "크림", "겔", "로션", "외용", "스프레이", "패치", "플라스타", "카타플라스마"),
                "어린이": ("어린이", "키즈", "시럽", "현탁액", "소아")}
C_POOL, C_POOL_FORM, C_RERANK, C_PICK = 60, 400, 30, 5
C_DOC_CHARS = 500  # 리랭커에 넘기는 약 하나의 글 길이
C_THRESHOLD = 0.001  # 리랭커 1등 점수가 이보다 낮으면 맞는 약이 없다고 본다 (엉뚱한 질문은 0.000)
C_WHERE = "우리 약 데이터(식약처 설명서)"
# AI가 질문을 '응급'으로 정리하면 코드가 답 맨 앞에 붙이는 안내 (판단은 AI, 안내 문장은 코드 — 2026-12-22 사용자 결정)
EMERGENCY_NOTE = "지금 상황이 위급할 수 있어요. 바로 119에 전화하거나 가까운 응급실로 가세요."
# 약을 찾는 질문이 아니라고 AI가 정했을 때 넘기는 사실 (무엇을 말할지는 AI가 정한다)
C_NOT_DRUG = {
    "food": "[질문 분류: 음식·생활] 약이 아니라 음식·음료·생활 습관이 괜찮은지 묻는 질문이라 약 자료는 찾지 않았음. "
    "그 음식·습관이 말한 병(혈당·혈압·간·위 등)에 어떤지는 일반 건강 상식으로 답할 수 있는 질문.",
    "emergency": "[질문 분류: 응급] 지금 생명이 위험할 수 있는 상황으로 보여 약을 찾지 않았음.",
    "none": "[질문 분류: 약·건강과 관계없음] 약을 찾지 않았음.",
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


def _ask_plan(ctx: ToolContext) -> _Plan | None:
    last = ctx.last_question or ctx.asked
    earlier = ctx.question.replace(last, "").strip() if ctx.question else ""
    content = f"앞 질문: {earlier}\n지금 질문: {last}" if earlier else last
    with error_stage("증상 질문 정리"):
        raw = ctx.llm.chat_json(REWRITE, [ChatTurn("user", content)], REWRITE_SCHEMA, no_think=True)
    if not raw or raw.get("kind") not in (*C_SECTION, *C_NOT_DRUG):
        return None
    return _Plan(raw["kind"], re.sub(r"\s+", " ", str(raw.get("keywords", ""))).strip(), str(raw.get("form", "")))


def _c_find(ctx: ToolContext, question: str) -> ToolResult | None:
    """C 방식. None이면 예전 방식으로 찾는다."""
    if not (ctx.llm and ctx.embedder and ctx.reranker):
        return None
    try:
        plan = _c_plan(ctx)
        if plan is None:
            return None
        if plan.kind in C_NOT_DRUG:
            notices = (EMERGENCY_NOTE,) if plan.kind == "emergency" else ()
            return ToolResult(C_NOT_DRUG[plan.kind], notices=notices)
        if not plan.keywords:
            return None
        section = C_SECTION[plan.kind]
        with error_stage("증상 낱말 임베딩"):
            vector = ctx.embedder.embed([plan.keywords])[0]
        with ctx.db_lock:
            hits = ctx.retriever.search_section(vector, section, C_POOL_FORM if plan.form else C_POOL)
        if plan.form in C_FORM_WORDS:
            narrowed = [h for h in hits if any(w in h.product_name for w in C_FORM_WORDS[plan.form])]
            hits = narrowed or hits
        hits = hits[:C_RERANK]
        if not hits:
            return None
        with error_stage("증상 약 리랭커"):
            scores = ctx.reranker.rerank(
                plan.keywords, [f"{h.product_name} · {section}: {h.snippet[:C_DOC_CHARS]}" for h in hits]
            )
        ranked = sorted(zip(hits, scores, strict=True), key=lambda x: -x[1])[:C_PICK]
        logger.info("증상 C 방식: %s · %s%s · 리랭커 1등 %.3f", plan.kind, section,
                    f" · {plan.form}" if plan.form else "", ranked[0][1])
        if ranked[0][1] < C_THRESHOLD:
            return None
        picked = [h for h, score in ranked if score >= C_THRESHOLD]
        with ctx.db_lock:
            details = {h.drug_id: ctx.drug_repo.get_drug(h.drug_id) for h in picked}
    except AppError as exc:
        # C가 실패해도 예전 방식으로 찾는다 (리랭커를 처음 받는 중·시간 초과 등)
        logger.warning("증상 C 방식 실패 → 예전 방식: %s", exc.code)
        return None

    def cautions(drug_id: int) -> str:
        d = details.get(drug_id)
        return "\n".join(s.body for s in d.sections if s.section_type in ("주의사항", "상호작용")) if d else ""

    drugs = [SymptomDrug(h.product_name, h.snippet, cautions(h.drug_id)) for h in picked]
    terms = [plan.keywords]
    basis = (f"**고른 기준** AI가 질문을 '{plan.keywords}'(으)로 정리하고, 우리 약 데이터의 {section} 글 중 "
             "그 말과 가장 잘 맞는 약을 리랭커로 골랐어요. 근거 카드를 누르면 약 정보를 볼 수 있어요.")
    sources = [
        ChatSource(drug_id=h.drug_id, kind=h.kind, product_name=h.product_name, section_type=section, source=h.source)
        for h in picked
    ]
    return ToolResult(
        symptom_observation(terms, drugs, question, [], where=C_WHERE, section=section, matched="맞는"),
        sources=sources,
        appendix=symptom_evidence(terms, drugs, question, [], where=C_WHERE, section=section, basis=basis, matched="맞는"),
        drug_names=tuple(d.name for d in drugs),
    )


def find_drugs_by_symptom(ctx: ToolContext) -> ToolResult:
    """증상 → 식약처 e약은요 효능 검색. AI는 검색어에 증상 낱말을 적고, 약은 규칙이 고른다(효능 첫 문장에 그 증상이 있는 약).

    AI가 사전에 없는 표현을 해석해 적은 구절('눈의 피로')을 먼저 찾고, 없으면 사전 낱말로 찾는다.
    어지러움처럼 원인이 여러 가지인 증상은 찾지 않고 상담 안내만 넘긴다.
    """
    question = ctx.last_question or ctx.asked
    if (c_result := _c_find(ctx, question)) is not None:
        return c_result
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
        }
    )
    labels = [by_name[d.name] for d in picked]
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
    return ToolResult(
        symptom_observation(shown, picked, question, consult),
        label_sources=sources,
        appendix=symptom_evidence(shown, picked, question, consult),
        drug_names=tuple(d.name for d in picked),
    )

"""증상으로 약 찾기 (식약처 e약은요 효능 검색 → 규칙이 약 고르기)."""

from app.providers.drug_label.base import DrugLabel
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
from app.schemas.chat import LabelSource
from app.services.chat_tools.base import ToolContext, ToolResult

def find_drugs_by_symptom(ctx: ToolContext) -> ToolResult:
    """증상 → 식약처 e약은요 효능 검색. AI는 검색어에 증상 낱말을 적고, 약은 규칙이 고른다(효능 첫 문장에 그 증상이 있는 약).

    AI가 사전에 없는 표현을 해석해 적은 구절('눈의 피로')을 먼저 찾고, 없으면 사전 낱말로 찾는다.
    어지러움처럼 원인이 여러 가지인 증상은 찾지 않고 상담 안내만 넘긴다.
    """
    question = ctx.last_question or ctx.asked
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

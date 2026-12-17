"""우리 약 데이터(DB) 검색: 질문 낱말·제형으로 약 고르기, 항목을 설명서 형식으로."""

import re
from collections.abc import Sequence

from app.providers.web_search.text import keywords
from app.schemas.chat import ChatSource
from app.schemas.drugs import DrugDetail
from app.services.chat_tools.base import ToolContext, ToolResult, _ANIMAL_WORDS, _NAME_POOL
from app.services.chat_tools.labels import _section_lines, _topics, asked_topics, whole_drug_question

def _mentions(drug: DrugDetail, text: str, words: list[str]) -> bool:
    """약이 질문에 나왔는지: 질문 낱말이 제품명에 그대로 들어 있거나, 제품명 첫 낱말·성분 이름이 질문에 있다.

    제품명 오타 허용(pg_trgm)·의미 검색으로 걸린 약은 다른 약일 수 있어 근거로 쓰지 않는다
    (의료 정보라 비슷한 다른 약으로 답하면 위험 — 오타는 '혹시 이 약?' 제안으로 따로 다룬다).
    """
    name = drug.product_name.replace(" ", "")
    head = drug.product_name.split(" ")[0]
    return (
        any(len(w) >= 2 and w.replace(" ", "") in name for w in words)
        or (len(head) >= 2 and head in text)
        or any(len(i) >= 2 and i in text for i in drug.ingredients)
    )


def long_drug_match(question: str, names: Sequence[str]) -> bool:
    """질문의 4글자 이상 낱말이 찾은 제품명 앞에 그대로 있으면 약 질문으로 본다 (정확 매칭, 단어 목록 없음).

    DB에 없어도 설명서에서 정확히 찾은 약('듀피젠트')이나 제품명을 직접 물은 질문('추천과립 뭐야?')을 살린다.
    """
    words = [w.replace(" ", "") for w in keywords(question, limit=5) if len(w) >= 4]
    return any(
        re.sub(r"\(.*?\)", "", name).replace(" ", "").startswith(w) for name in names for w in words
    )


# 이름 뒤에 제형·함량만 붙은 기본 제품 ('타이레놀' → 타이레놀정500밀리그람 O, 우먼스타이레놀정·타이레놀콜드-에스정 X)
_BASIC_REST = re.compile(
    r"(?:연질|경질)?(?:정|캡슐|산|시럽|액|현탁액|과립|츄어블|정제)?\s*[\d.,]*\s*(?:밀리그램|밀리그람|mg|그램|g)?"
)


# 질문이 말한 제형 ('타이레놀정500밀리그람', AI가 띄어 쓴 '타이레놀 정 500mg')
_ASKED_FORM = re.compile(r"(연질캡슐|경질캡슐|캡슐|현탁액|시럽|과립|정|산|액)(?=\s|\d|$|mg|밀리|[?？!.,])")


def asked_form(text: str) -> str | None:
    m = _ASKED_FORM.search(text or "")
    return m.group(1) if m else None


def _rank(drug: DrugDetail, words: list[str], form: str | None = None) -> tuple[bool, bool, bool, int]:
    """질문 낱말로 시작하는 이름 → 질문이 말한 제형 → 제형·함량만 붙은 기본 제품 → 짧은 이름 순.

    실측: '타이레놀정500밀리그람 뭐야?'에 AI가 '타이레놀 정 500mg'으로 찾아 가루약 타이레놀산500밀리그램이 먼저 나옴.
    """
    name = re.sub(r"\(.*?\)", "", drug.product_name).replace(" ", "")
    starts = [w for w in words if name.startswith(w.replace(" ", ""))]
    rests = [name[len(w.replace(" ", "")) :] for w in starts]
    basic = any(_BASIC_REST.fullmatch(rest) for rest in rests)
    other_form = bool(form) and not any(rest.startswith(form) or rest == "" and name.endswith(form) for rest in rests)
    return (not starts, other_form, not basic, len(name))


def _find_drugs(ctx: ToolContext) -> list[DrugDetail]:
    """검색어에 나온 약을 우리 약 데이터에서 찾는다 (제품명 일치만).

    사람 약 질문에는 동물용 약을 섞지 않는다. 다만 동물을 말했거나, 사람 약이 없고 동물용 약 이름이 질문 낱말로
    시작하면('하트가드 뭐야?') 동물용 약을 쓴다 ('백신 부작용'에 이름 중간에 백신이 든 동물 백신이 걸리지 않게).
    """
    text = ctx.search_text
    words = [w for w in dict.fromkeys([text.strip(), *keywords(text, limit=5)]) if len(w) >= 2]
    animal = bool(_ANIMAL_WORDS.search(ctx.asked))
    found: dict[int, DrugDetail] = {}
    for q in words:
        for hit in ctx.retriever.search_by_name(q, None, _NAME_POOL):
            if hit.drug_id in found:
                continue
            drug = ctx.drug_repo.get_drug(hit.drug_id)
            if drug and _mentions(drug, text, words):
                found[drug.id] = drug
    people = [d for d in found.values() if d.kind != "animal"]
    animals = [d for d in found.values() if d.kind == "animal"]
    if not animal:
        animals = [d for d in animals if not _rank(d, words)[0]] if not people else []
    drugs = animals + people if animal else people or animals
    # 제형을 말하지 않았으면 가장 흔한 정제를 먼저 ('타이레놀 뭐야?' → 이름 길이가 같은 타이레놀산보다 타이레놀정)
    form = asked_form(ctx.last_question or "") or asked_form(text) or "정"
    return sorted(drugs, key=lambda d: (animal and d.kind != "animal", *_rank(d, words, form)))[: ctx.top_k]


def solid_our_drug(ctx: ToolContext) -> bool:
    """우리 약 DB에 약 이름 같은 낱말(3글자 이상)이 앞에 그대로 있는 약이 있는지.

    루프 전 판단에서만 쓴다 — 2글자+제형 매칭('추천'→추천과립)은 판단 모델에게 맡긴다.
    """
    text = ctx.search_text.replace(" ", "")
    words = [w.replace(" ", "") for w in keywords(ctx.search_text, limit=5) if len(w) >= 3]
    with ctx.db_lock:
        drugs = _find_drugs(ctx)
    for drug in drugs:
        name = re.sub(r"\(.*?\)", "", drug.product_name).replace(" ", "")
        if name and name in text:
            return True
        if any(name.startswith(w) for w in words):
            return True
    return False


def has_our_drug(ctx: ToolContext) -> bool:
    """질문에 우리 약 데이터의 약 이름이 제대로 들어 있는지 (관련 없는 질문으로 보기 전에 확인).

    검색(_find_drugs)보다 엄격하게 본다: 제품명이 3글자 이상 질문 낱말로 시작하거나, 낱말 뒤에 제형·함량만 붙은 이름
    ('타이레놀' → 타이레놀정500밀리그람), 제품명 전체, 성분 이름이 질문에 있을 때만. 제품명 첫 낱말만 맞는 약은 약으로 보지 않는다
    (실측: '내일 서울 날씨 어때?'의 '서울'에 서울콕스·서울비타액이 걸림).
    """
    text = ctx.search_text.replace(" ", "")
    words = [w.replace(" ", "") for w in keywords(ctx.search_text, limit=5) if len(w) >= 2]
    with ctx.db_lock:
        drugs = _find_drugs(ctx)
    for drug in drugs:
        name = re.sub(r"\(.*?\)", "", drug.product_name).replace(" ", "")
        if name and name in text:
            return True
        # 이름 앞부분이 3글자 이상 맞거나('판콜에이' → 판콜에이내복액), 뒤에 제형·함량만 붙은 이름 ('서울' 두 글자는 아님)
        if any(name.startswith(w) and (len(w) >= 3 or _BASIC_REST.fullmatch(name[len(w) :])) for w in words):
            return True
        if any(len(i) >= 2 and i in ctx.search_text for i in drug.ingredients):
            return True
    return False


def _drug_section(drug: DrugDetail, section_type: str) -> str:
    return "\n".join(s.body for s in drug.sections if s.section_type == section_type)


def _our_drug_result(drugs: list[DrugDetail], question: str) -> ToolResult:
    """찾은 약 중 첫 약의, 질문에 맞는 항목을 식약처 설명서와 같은 형식으로 넘긴다.

    질문한 항목이 이 약 자료에 하나도 없거나, 약을 통째로 물었는데 기본 항목이 3개도 안 되면(DUR만 있는 전문의약품 등)
    빈 결과로 넘겨 식약처 설명서(허가정보: 부작용·상호작용 전문)를 찾게 한다.
    """
    drug = drugs[0]
    others = [d.product_name for d in drugs[1:]]
    sources = list(dict.fromkeys(s.source for s in drug.sections)) or [drug.source]
    head = f"[{' · '.join(sources)}] {drug.product_name} ({drug.company_name or '업체 정보 없음'})"
    if drug.kind == "animal":
        # 동물용 약 자료는 허가정보(구분·성분·업체 등)뿐이다 — 효능·부작용이 없다고 분명히 적는다
        lines = [head, f"- 허가정보: {_drug_section(drug, '허가정보')}"]
        if drug.permit_status:
            lines.append(f"- 허가 상태: {drug.permit_status}")
        lines.append("- 이 자료에는 효능·용법·부작용 항목이 없습니다.")
        if others:
            lines.append(f"- 같은 이름으로 찾은 다른 제품: {', '.join(others)}")
        sources_out = [ChatSource(drug_id=drug.id, kind=drug.kind, product_name=drug.product_name, section_type="허가정보", source=sources[0])]
        return ToolResult("\n".join(lines), sources=sources_out)

    asked = [] if whole_drug_question(question) else asked_topics(question)
    present = [t for t in _topics(question) if _drug_section(drug, t)]
    if (asked and not present) or (not asked and len(present) < 3):
        return ToolResult("")
    lines, shown = _section_lines(lambda t: _drug_section(drug, t), question)
    if others:
        lines.append(f"- 같은 이름으로 찾은 다른 제품: {', '.join(others)}")
    section_source = {s.section_type: s.source for s in drug.sections}
    out = [
        ChatSource(drug_id=drug.id, kind=drug.kind, product_name=drug.product_name, section_type=t, source=section_source[t])
        for t in shown
    ]
    return ToolResult("\n".join([head, *lines]), sources=out, prescription=drug.etc_otc == "전문의약품")


def search_our_drugs(ctx: ToolContext) -> ToolResult:
    """우리 약 데이터(F02~F04, MOCK_DRUG_DB=false면 DB)에서 질문의 약을 찾아 질문한 항목을 넘긴다.

    (실측: '각각 부작용은 뭐야?'에 효능·사용법·주의사항만 넘어가 부작용을 AI가 지어냄 → 질문한 항목만 넘긴다)
    """
    drugs = _find_drugs(ctx)
    return _our_drug_result(drugs, ctx.last_question or ctx.asked) if drugs else ToolResult("")

"""우리 약 데이터(DB) 검색: 질문 낱말·제형으로 약 고르기, 항목을 설명서 형식으로."""

import logging
import re

from app.providers.web_search.text import keywords
from app.schemas.chat import ChatSource
from app.schemas.drugs import DrugDetail
from app.services.chat_tools.base import NAME_WORDS, ToolContext, ToolResult, _ANIMAL_WORDS, _NAME_POOL, is_other_drug, loose_rules
from app.services.chat_tools.labels import (
    OTHER_PRODUCTS,
    _section_lines,
    _topics,
    asked_topics,
    card_section,
    caution_fields,
    narcotic_label,
    whole_drug_question,
)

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

logger = logging.getLogger(__name__)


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


def _find_drugs(ctx: ToolContext, sure_only: bool = True) -> list[DrugDetail]:
    """검색어에 나온 약을 우리 약 데이터에서 찾는다 (제품명 일치만).

    사람 약 질문에는 동물용 약을 섞지 않는다. 다만 동물을 말했거나, 사람 약이 없고 동물용 약 이름이 질문 낱말로
    시작하면('하트가드 뭐야?') 동물용 약을 쓴다 ('백신 부작용'에 이름 중간에 백신이 든 동물 백신이 걸리지 않게).
    """
    # sure_only: 질문한 이름에 다른 글자가 더 붙은 약('알비스' → 알비스톨정)은 뺀다
    text = ctx.search_text
    words = [w for w in dict.fromkeys([text.strip(), *keywords(text, limit=NAME_WORDS)]) if len(w) >= 2]
    animal = bool(_ANIMAL_WORDS.search(ctx.asked))
    found: dict[int, DrugDetail] = {}
    for q in words:
        for hit in ctx.retriever.search_by_name(q, None, _NAME_POOL):
            if hit.drug_id in found:
                continue
            drug = ctx.drug_repo.get_drug(hit.drug_id)
            if drug and _mentions(drug, text, words) and not (sure_only and is_other_drug(ctx, drug.product_name, drug.ingredients)):
                found[drug.id] = drug
    people = [d for d in found.values() if d.kind != "animal"]
    animals = [d for d in found.values() if d.kind == "animal"]
    if not animal:
        animals = [d for d in animals if not _rank(d, words)[0]] if not people else []
    drugs = animals + people if animal else people or animals
    # 제형을 말하지 않았으면 가장 흔한 정제를 먼저 ('타이레놀 뭐야?' → 이름 길이가 같은 타이레놀산보다 타이레놀정)
    form = asked_form(ctx.last_question or "") or asked_form(text) or "정"
    return sorted(drugs, key=lambda d: (animal and d.kind != "animal", *_rank(d, words, form)))[: ctx.top_k]


def has_our_drug(ctx: ToolContext) -> bool:
    """질문에 우리 약 데이터의 약 이름이 제대로 들어 있는지 (관련 없는 질문으로 보기 전에 확인).

    검색(_find_drugs)보다 엄격하게 본다: 제품명이 3글자 이상 질문 낱말로 시작하거나, 낱말 뒤에 제형·함량만 붙은 이름
    ('타이레놀' → 타이레놀정500밀리그람), 제품명 전체, 성분 이름이 질문에 있을 때만. 제품명 첫 낱말만 맞는 약은 약으로 보지 않는다
    (실측: '내일 서울 날씨 어때?'의 '서울'에 서울콕스·서울비타액이 걸림).
    """
    text = ctx.search_text.replace(" ", "")
    words = [w.replace(" ", "") for w in keywords(ctx.search_text, limit=NAME_WORDS) if len(w) >= 2]
    with ctx.db_lock:
        drugs = _find_drugs(ctx, sure_only=False)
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
            lines.append(f"- {OTHER_PRODUCTS}: {', '.join(others)}")
        sources_out = [ChatSource(drug_id=drug.id, kind=drug.kind, product_name=drug.product_name, section_type="허가정보", source=sources[0])]
        return ToolResult("\n".join(lines), sources=sources_out)

    asked = [] if loose_rules() or whole_drug_question(question) else asked_topics(question)
    present = [t for t in _topics(question) if _drug_section(drug, t)]
    if (asked and not present) or (not asked and len(present) < 3):
        return ToolResult("")
    lines, shown = _section_lines(lambda t: _drug_section(drug, t), question)
    if narcotic := narcotic_label(drug.narcotic_kind):
        lines.insert(0, f"- 마약류 구분: {narcotic} (식약처 허가정보)")
    # (2026-12-18) 성분도 넘긴다 — 실측: 게보린에 카페인이 든 걸 몰라 '커피+게보린'·'타이레놀과 게보린 차이'에 성분을 말하지 못함
    if drug.ingredients:
        lines.insert(0, f"- 성분: {', '.join(drug.ingredients)}")
    if others:
        lines.append(f"- {OTHER_PRODUCTS}: {', '.join(others)}")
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
    if not drugs:
        return ToolResult("")
    if loose_rules():
        clear = [d for d in drugs if _clearly_named(d, ctx.search_text)]
        if not clear:
            return _candidates_result(drugs, ctx.search_text)
        drugs = clear + [d for d in drugs if d not in clear]
        result = _our_drug_result(drugs, ctx.last_question or ctx.asked)
        if result.observation and (missing := _missing_names(drugs, ctx.search_text)):
            result.observation += f"\n[검색어 중 결과에 없는 이름] {', '.join(missing)}"
        return result
    return _our_drug_result(drugs, ctx.last_question or ctx.asked)


# 약 이름처럼 끝나는 낱말 (제형) — '부작용'·'같이' 같은 말은 세지 않는다
_NAME_END = re.compile(r"(?:정|캡슐|시럽|액|주사|주|산|과립|연고|크림|겔|패치|정제|밀리그램|밀리그람|mg)$")


def _missing_names(drugs: list[DrugDetail], query: str) -> list[str]:
    """(실험 모드) 검색어의 약 이름 같은 낱말 중 결과 약 이름에 없는 것. 도구가 자기 결과에 대한 사실만 알린다.

    (2026-12-18 실측) '펠루비정 시네츄라시럽 휴메딕스…주사'를 한 검색어로 찾아 펠루비정만 넘기고 나머지 두 이름은
    아무 표시 없이 버려져, AI가 다 찾은 줄 알고 따로 찾지도 되묻지도 않았음. 찾을지·물을지·말할지는 AI가 정한다.
    """
    names = [re.sub(r"\s+", "", d.product_name) for d in drugs]
    out = []
    for word in dict.fromkeys(re.findall(r"[0-9A-Za-z가-힣\-]+", query or "")):
        # 함량 표기는 떼고 견준다 ('타이레놀정500mg' ↔ 타이레놀정500밀리그람)
        base = re.sub(r"[\d.,]+\s*(?:mg|밀리그램|밀리그람)$", "", word)
        if len(word) >= 3 and _NAME_END.search(word) and not any(base in n for n in names):
            out.append(word)
    return out


def _clearly_named(drug: DrugDetail, query: str) -> bool:
    """(실험 브랜치) 검색어가 이 약을 분명히 가리키는지: 제품명 그대로, 검색어 뒤에 제형·함량만 붙은 이름
    ('타이레놀' → 타이레놀정500밀리그람), 또는 성분 이름. 아니면 후보만 보여 주고 AI가 고른다."""
    name = re.sub(r"\(.*?\)", "", drug.product_name).replace(" ", "")
    # 성분 칸이 비어 있고 이름 괄호 속에만 성분이 있는 약이 많다 (실측: '제일와파린정(와파린나트륨)' — 채팅·검색으로 들어온 약).
    # 성분은 세 글자 이상 낱말이 성분 이름 앞부분과 같을 때만 본다 ('와파린' → 와파린나트륨 O, 두 글자 '아세' → 아세트아미노펜 X)
    ingredients = [i.replace(" ", "") for i in [*drug.ingredients, *re.findall(r"\(([^()]+)\)", drug.product_name)]]
    words = [w.replace(" ", "") for w in dict.fromkeys([query.strip(), *keywords(query, limit=NAME_WORDS)]) if len(w) >= 2]
    return any(
        name == w
        or (name.startswith(w) and _BASIC_REST.fullmatch(name[len(w) :]))
        or (len(w) >= 3 and any(i.startswith(w) for i in ingredients))
        for w in words
    )


def _candidates_result(drugs: list[DrugDetail], query: str) -> ToolResult:
    """(실험 브랜치) 검색어 낱말이 이름에 들어간 약 후보만 넘기고, 질문한 약인지는 AI가 고른다.

    실측: '머리가 아파'의 '머리'로 둥근머리버물리겔(벌레 물린 데 바르는 약)을 그대로 근거로 넘겨 두통 약 답에 '환부에 바릅니다'가 섞임.
    AI가 후보 중 하나를 고르면 그 제품명으로 다시 찾고(그때는 분명한 이름이라 설명서를 넘김), 아니면 다른 도구를 쓴다.
    """
    lines = [
        f"[우리 약 후보] 검색어 '{query}'의 낱말이 이름에 들어간 약이에요. 아직 설명서는 넘기지 않았어요.",
        "질문한 약이 이 중에 있으면 그 제품명 그대로 이 도구로 다시 찾고, 없으면 이 후보는 무시하고 다른 도구를 쓰세요.",
    ]
    for drug in drugs:
        efficacy = _drug_section(drug, "효능").replace("\n", " ").removeprefix("이 약은 ").strip()
        kind = "동물용 약" if drug.kind == "animal" else "사람 약"
        lines.append(f"- {drug.product_name} ({kind}{', 효능: ' + efficacy[:40] if efficacy else ''})")
    return ToolResult("\n".join(lines))


# (2026-12-23) 앞 답에서 보여 준 약끼리 견주는 질문('그중에 위에 부담 덜한 건?')의 자료.
# 우리 약 검색은 설명서를 첫 약 하나만 넘겨서(이름 비슷한 다른 제품이 섞이지 않게), 계획 AI가 한 번 찾고 답하면
# 나머지 약은 자료가 없어 비교를 못 했음(실측 chat-1115·1150: 위스타산 하나만 찾고 '비교는 어렵다').
# 코드는 앞 답의 약마다 요점을 대 주고, 무엇이 맞는지 견주는 건 AI가 한다
# (2026-12-24) 사용법을 넣음 — 아이 나이 기준('만 8세 이상~15세 미만 1회 1정')은 사용법에만 있어 '그중에 아이도 먹을 수 있는 건?'에
# '셋 다 7세 이하 금지'만 말했고, 0928에서는 6~8세 용법이 있는 로페시콘츄정을 아이가 못 먹는 약이라 함. 사용법은 증상 카드처럼
# 300자까지 통째로(card_section), 주의사항은 앞 260자에서 자르지 않고 '먹으면 안 되는 사람'·'먹기 전에 상의할 사람'으로 나눔
_PREVIOUS_SECTIONS = (("효능", 160), ("사용법", 0), ("부작용", 260), ("주의사항", 0), ("상호작용", 160))
PREVIOUS_MAX_DRUGS = 6


def _cut(text: str, limit: int) -> str:
    """글을 limit자 안에서 문장 끝으로 자른다 (못 자르면 limit자 + …)."""
    text = re.sub(r"\s+", " ", text).strip()
    if len(text) <= limit:
        return text
    head = text[:limit]
    end = max(head.rfind(". "), head.rfind("다."), head.rfind("요."))
    return head[: end + 2].strip() if end > limit // 2 else head.rstrip() + "…"


def previous_drugs_result(ctx: ToolContext, names: list[str]) -> ToolResult:
    """앞 답의 약 이름마다 우리 약 데이터에서 그 약(제품명이 같은 약)을 찾아 항목 요점을 한꺼번에 넘긴다."""
    blocks: list[str] = []
    sources: list[ChatSource] = []
    for name in names[:PREVIOUS_MAX_DRUGS]:
        plain = re.sub(r"\s", "", name)
        drug = None
        for hit in ctx.retriever.search_by_name(name, None, _NAME_POOL):
            if re.sub(r"\s", "", hit.product_name) == plain:
                drug = ctx.drug_repo.get_drug(hit.drug_id)
                break
        if drug is None:
            blocks.append(f"[{name}] 우리 약 데이터에서 찾지 못함")
            continue
        lines = [f"[{drug.product_name}]"]
        if drug.ingredients:
            lines.append(f"- 성분: {', '.join(drug.ingredients)}")
        for section, limit in _PREVIOUS_SECTIONS:
            if body := _drug_section(drug, section):
                if section == "주의사항":
                    lines += [f"- {label}: {text}" for label, text in caution_fields(body)]
                else:
                    lines.append(f"- {section}: {_cut(body, limit) if limit else card_section(body)}")
                source = next(s.source for s in drug.sections if s.section_type == section)
                sources.append(ChatSource(drug_id=drug.id, kind=drug.kind, product_name=drug.product_name,
                                          section_type=section, source=source))
        blocks.append("\n".join(lines))
    # (2026-12-24) 평가 때 세 약 중 하나만 근거로 붙은 일이 있어(chat-1329·1357, 직접 부르면 셋 다 찾음) 찾은 약·못 찾은 약을 남긴다
    missed = [b.split("]")[0][1:] for b in blocks if b.endswith("우리 약 데이터에서 찾지 못함")]
    logger.info("앞 답 약 비교: 받은 이름 %s · 못 찾음 %s", names[:PREVIOUS_MAX_DRUGS], missed)
    if not sources:
        return ToolResult("")
    # (2026-12-24) 읽는 법을 자료 머리에 — 사용법을 넣었는데도 '7세 이하 금지'만 보고 '7세 이상이면 복용 가능',
    # '7세 이하는 상의 후'로 거꾸로 말함(chat-1119, 사용법은 셋 다 '만 15세 이상'). 무엇이 맞는지는 그대로 AI가 정한다
    head = ("[앞 답의 약 설명서 요점] 앞 답에서 보여 준 약마다 우리 약 데이터(식약처 설명서)의 항목을 줄였어요.\n"
            "[읽는 법] 먹어도 되는 나이는 '사용법'에 적힌 나이뿐이에요. '먹으면 안 되는 사람'에 적힌 나이보다 많다고 먹어도 된다는 "
            "뜻은 아니에요. 사용법에 없는 나이는 설명서에 먹는 법이 없는 거예요. '먹으면 안 되는 사람'에 있으면 먹으면 안 되고, "
            "'먹기 전에 상의할 사람'에 있으면 먼저 의사나 약사와 상의해야 해요.")
    return ToolResult("\n\n".join([head, *blocks]), sources=sources)

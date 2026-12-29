"""병용 확인: 실제 DUR 병용금기 + mock 예시 규칙."""

import logging
import re
from dataclasses import replace
from datetime import date

from app.providers.web_search.text import keywords
from app.rules.chat_guard import interaction_warning
from app.rules.interaction_rules import (
    MedItem,
    find_contraindications,
    find_efficacy_duplicates,
    taboo_matches,
)
from app.schemas.drugs import DrugDetail
from app.services.chat_tools.base import NAME_WORDS, ToolContext, ToolResult
from app.services.chat_tools.our_drugs import _find_drugs

logger = logging.getLogger(__name__)

# "내 약", "내가 먹는" 처럼 사용자 자신의 약을 가리키는 말
# (2026-12-29) '복용 중'만으로는 보지 않는다 — '와파린 복용 중에 아스피린 먹어도 돼?'는 와파린 이야기인데
# 등록된 내 약 전체가 섞여 엉뚱한 경고가 답 맨 앞에 붙었음(실측 a30-27: '슈다페드정와 슈다페드정는 같은 효능군')
_MY_MEDS_WORDS = re.compile(
    r"내\s*약|내가\s*(먹는|먹고|복용)|(?:지금|요즘|현재)\s*(?:먹는|먹고\s*있는|복용\s*중인|복용하는)\s*약|복용\s*중인\s*약"
)


def _named(drug, words: list[str]) -> str | None:
    """우리 데이터의 약이 질문 낱말(약 이름·성분 이름)과 맞으면 부를 이름. 성분으로 맞았으면 질문 낱말 ('와파린')."""
    for w in words:
        if w in drug.product_name:
            return drug.product_name
        if w in drug.ingredients:
            return w
    return None


def _my_drugs(ctx: ToolContext) -> list[DrugDetail]:
    """내 복약 목록의 약 중 약 정보가 있는 것 (로그인했을 때만).

    내 약의 drug_id는 F01이 우리 약 데이터(MOCK_DRUG_DB=false면 DB) 번호로 등록한다. 가져온 약(심평원)은 drug_id가 없어 빠진다.
    지금 먹는 약만(복용 요약 F12와 같은 is_current), 같은 약은 하나만 — 심평원 기록처럼 같은 약이 여러 날짜로 쌓이면
    같은 약 둘을 '효능군 중복'으로 봤음(실측 a30-27: 2026-01·06에 받은 슈다페드정 두 줄).
    """
    from app.services.summary import is_current  # 오늘 먹는 약 판단은 복용 요약(F12)과 같은 기준

    if not ctx.user_id:
        return []
    today = date.today()
    ids = dict.fromkeys(m.drug_id for m in ctx.my_meds.list(ctx.user_id) if m.drug_id is not None and is_current(m, today))
    return [d for i in ids if (d := ctx.drug_repo.get_drug(i))]


# 병용금기 사유는 길 수 있어 근거에는 앞부분만
_TABOO_REASON_MAX = 120
# 약 하나만 물었을 때 근거로 넘길 병용금기 성분 수
_TABOO_LIST_MAX = 8


def _squash(text: str) -> str:
    return re.sub(r"\s+", "", text or "")


def _taboo_matches(taboo: dict, item: MedItem) -> bool:
    """병용금기 상대 성분·제품이 이 약(이름·성분)과 같은지 (조합 경고 F08과 같은 규칙)."""
    return taboo_matches(taboo, item.name, item.ingredients)


def _real_taboos(ctx: ToolContext, drug: DrugDetail) -> list[dict]:
    """질문의 약 하나의 실제 DUR 병용금기 (사람 약·품목기준코드가 있을 때만). 조회 실패는 빈 목록 (mock 규칙·설명서로 넘어간다)."""
    if ctx.combo_taboos is None or drug.kind != "human" or not drug.item_code:
        return []
    try:
        items, _total, _truncated = ctx.combo_taboos(drug.id, drug.item_code)
    except Exception:
        logger.exception("채팅 병용금기 조회 실패 (drug_id=%s)", drug.id)
        return []
    return items


def _taboo_hits(
    ctx: ToolContext, asked: list[tuple[str, DrugDetail]], others: list[MedItem], words: list[str]
) -> tuple[list[tuple[str, MedItem, dict]], dict[str, list[dict]]]:
    """실제 DUR 병용금기에서 (질문의 약 이름, 상대 약, 금기) 짝을 찾는다. 상대는 다른 약(질문·내 약) 또는 질문 낱말.

    돌려주는 두 번째 값: 약마다 병용금기 전체 (약 하나만 물었을 때 목록으로 넘긴다).
    """
    hits: list[tuple[str, MedItem, dict]] = []
    taboos_by_name: dict[str, list[dict]] = {}
    for name, drug in asked:
        taboos = _real_taboos(ctx, drug)
        if not taboos:
            continue
        taboos_by_name[name] = taboos
        own = {_squash(x) for x in (name, drug.product_name, *drug.ingredients)}
        partners = [o for o in others if o.name not in (name, drug.product_name)]
        # 우리 데이터에 없는 낱말도 상대가 될 수 있다 ('자렐토랑 아스피린' — 아스피린이 DB에 없어도 금기 성분 이름과 맞으면)
        covered = {_squash(x) for o in partners for x in (o.name, *o.ingredients)}
        partners += [
            MedItem(w, (w,)) for w in words
            if len(w) >= 2 and _squash(w) not in own and not any(_squash(w) in c for c in covered | own)
        ]
        for partner in partners:
            for taboo in taboos:
                if _taboo_matches(taboo, partner):
                    hits.append((name, partner, taboo))
                    break
    return hits, taboos_by_name


def _asked_drugs(ctx: ToolContext, words: list[str]) -> list[DrugDetail]:
    """검색어(AI가 적은 약 이름)로 찾은 약 + 질문 낱말 중 아직 못 찾은 약 이름으로 하나씩 더 찾은 약.

    AI 검색어에 한 약만 적혀 있어도 질문에 나온 다른 약을 놓치지 않게 (이름 판단은 _find_drugs 그대로 — 제품명 일치만).
    """
    found = {d.id: d for d in _find_drugs(ctx)}
    for w in words:
        if any(w in d.product_name or any(w in x for x in d.ingredients) for d in found.values()):
            continue
        for drug in _find_drugs(replace(ctx, search_text=w)):
            found.setdefault(drug.id, drug)
    return list(found.values())


def _taboo_list(name: str, taboos: list[dict]) -> str:
    """약 하나만 물었을 때: 함께 쓰면 안 되는 성분 목록 (식약처 DUR)."""
    lines = [f"[식약처 DUR 병용금기] {name} — 함께 쓰면 안 되는 성분 {len(taboos)}개"]
    lines += [f"- {t['ingredient']}: {(t.get('reason') or '').strip()[:_TABOO_REASON_MAX]}" for t in taboos[:_TABOO_LIST_MAX]]
    if len(taboos) > _TABOO_LIST_MAX:
        lines.append(f"- 그 밖에 {len(taboos) - _TABOO_LIST_MAX}개 성분이 더 있습니다.")
    lines.append("- 이 목록에 없다고 함께 먹어도 안전하다는 뜻은 아닙니다.")
    return "\n".join(lines)


def check_interactions(ctx: ToolContext) -> ToolResult:
    """내 약 + 질문에 나온 약을 DUR 규칙으로 확인한다 (F08 병용금기, F09 효능군 중복). 판정은 규칙이 한다.

    질문의 약에 대한 경고를 못 찾으면 '경고 없음'으로 답하지 않고 빈 결과를 돌려 식약처 설명서의 상호작용으로 넘어간다
    (실측: '와파린이랑 아스피린 같이 먹어도 돼?'에 "등록된 규칙에서 확인된 경고가 없어요"로 끝남 — 출혈 위험 조합).
    """
    # 질문 낱말은 넉넉히 본다 — keywords는 뒤쪽 낱말부터 세어 5개로 자르면 긴 질문의 앞 약 이름이 빠짐
    # (2026-12-29 실측 a30-27: '와파린 복용 중에 두통이 있어서 아스피린 하나 먹으려고 하는데 괜찮아?'에서 와파린이 빠져
    # 아스피린 하나의 병용금기 목록만 넘어가고 와파린 이야기 없이 답함)
    words = keywords(ctx.asked, limit=NAME_WORDS)
    mine = bool(_MY_MEDS_WORDS.search(ctx.asked))
    # mock 예시 규칙(와파린+아스피린 등)은 약 데이터가 mock일 때만 (실제 데이터에 예시 경고가 섞이지 않게)
    rules = ctx.client.get_dur_rules() if ctx.client is not None else []
    # 질문에 나온 약: 우리 데이터에서 이름·성분이 질문 낱말과 맞는 것만 (벡터 검색은 관련 없는 약도 돌려준다)
    asked = []
    asked_named: list[tuple[str, DrugDetail]] = []
    seen_words: set[str | None] = set()
    asked_items: list[MedItem] = []
    for drug in _asked_drugs(ctx, words):
        name = _named(drug, words)
        # 질문의 같은 낱말에 걸린 약('자렐토' → 자렐토정10·15·20밀리그램)은 하나만 쓴다 (실측: 세 제품을 서로 비교하느라
        # '자렐토랑 같이 먹으면 안 되는 약?'에 병용금기 목록을 못 넘김. 채팅이 저장한 약은 성분 칸이 비어 성분으로는 못 가림)
        word = next((w for w in words if w in drug.product_name or w in drug.ingredients), None)
        if word in seen_words:
            continue
        seen_words.add(word)
        if name and drug not in asked:
            asked.append(drug)
            # 병용금기 경고는 사용자가 부른 이름으로 ('자렐토정10밀리그램(리바록사반)와' 대신 '자렐토와')
            asked_named.append((word or name, drug))
            asked_items.append(MedItem(name, tuple(drug.ingredients), drug.efficacy_group))
    # 우리 데이터에 없는 낱말이 규칙의 성분 이름이면 그 성분으로 본다 (DUR 규칙은 성분 기준 — '와파린', '아스피린')
    covered = {x for d in asked for x in (d.product_name, *d.ingredients)}
    rule_ingredients = {x for r in rules if r.rule_type == "병용금기" for x in (r.ingredient_a, r.ingredient_b)}
    asked_items += [MedItem(w, (w,)) for w in words if w in rule_ingredients and not any(w in c for c in covered)]
    # 질문의 약을 하나도 못 알아보면 내 약끼리만 비교한 결과로 답하지 않는다
    # ('판콜이랑 같이 먹으면 안 되는 약?'에 내 약 두 개의 결과를 보여 주면 판콜 이야기처럼 보인다) → 다른 자료로 넘어간다
    if not asked_items and not mine:
        return ToolResult("")

    # 내 약은 '내 약'을 물었을 때만 섞는다 (실측: 묻지 않은 내 약이 [확인한 약]에 끼어 AI가 그 약 이야기를 함)
    my_drugs = _my_drugs(ctx) if mine else []
    items = list(asked_items)
    names = {i.name for i in items}
    items += [
        MedItem(d.product_name, tuple(d.ingredients), d.efficacy_group)
        for d in my_drugs
        if d.product_name not in names and not set(d.ingredients) & {x for i in asked_items for x in i.ingredients}
    ]
    # 실제 DUR 병용금기 (식약처): 질문의 약마다 조회해 상대 약(질문의 다른 약·질문 낱말·내 약)과 맞춘다
    real_hits, taboos_by_name = _taboo_hits(ctx, asked_named, items, words)
    # 부른 이름('자렐토')도 제품명·성분으로 알아보게 (AI 답에 어느 이름을 써도 경고가 들어갔는지 확인)
    called = {n: (n, d.product_name, *d.ingredients) for n, d in asked_named}
    real_partners = [p for _, p, _ in real_hits if p.name not in {i.name for i in items}]
    items += [p for i, p in enumerate(real_partners) if p.name not in {x.name for x in real_partners[:i]}]
    if len(items) < 2:
        # 약 하나만 물었으면('자렐토랑 같이 먹으면 안 되는 약?') 그 약의 병용금기 성분 목록을 근거로 넘긴다
        if len(asked_named) == 1 and asked_named[0][0] in taboos_by_name:
            name = asked_named[0][0]
            return ToolResult(_taboo_list(name, taboos_by_name[name]))
        return ToolResult("- 확인할 약이 2개 이상 필요합니다. 내 약을 등록하거나 약 이름을 함께 적어 주세요.") if mine else ToolResult("")

    asked_names = {i.name for i in asked_items}
    contra = find_contraindications(items, rules)
    # 효능군 중복은 mock 예시 규칙일 때만 — 실제 데이터의 efficacy_group은 약효 분류('기타의 호흡기관용약')라 범위가 넓고,
    # 실제 DUR 효능군은 조합 경고(F09)가 따로 판정한다 (2026-12-29, 실측: 실제 DB에서 규칙 없이 기본 문구로 경고가 나옴)
    dup = find_efficacy_duplicates(items, rules) if ctx.client is not None else []
    if not mine:
        # 내 약을 묻지 않았으면 질문의 약이 들어간 경고만
        contra = [h for h in contra if {h.item_a, h.item_b} & asked_names]
        dup = [h for h in dup if set(h.item_names) & asked_names]
    # 실제 DUR에서 찾은 짝은 mock 규칙과 겹치면 한 번만
    real_pairs = {frozenset((a, p.name)) for a, p, _ in real_hits}
    contra = [h for h in contra if frozenset((h.item_a, h.item_b)) not in real_pairs]
    lines = [f"[확인한 약] {', '.join(i.name for i in items)}"]
    lines += [
        f"- 병용금기(식약처 DUR): {a} + {p.name} ({t['ingredient']}) — {(t.get('reason') or '').strip()[:_TABOO_REASON_MAX]}"
        for a, p, t in real_hits
    ]
    lines += [f"- 병용금기: {h.item_a} + {h.item_b} ({h.ingredient_a}·{h.ingredient_b}) — {h.description}" for h in contra]
    lines += [f"- 효능군 중복: {h.efficacy_group} ({', '.join(h.item_names)}) — {h.description}" for h in dup]
    aliases = {i.name: (i.name, *i.ingredients) for i in items} | called
    warnings = [
        ((aliases[a], aliases[p.name]), interaction_warning((a, p.name), (t.get("reason") or "").strip()[:_TABOO_REASON_MAX], "병용금기"))
        for a, p, t in real_hits
    ]
    warnings += [
        ((aliases[h.item_a], aliases[h.item_b]), interaction_warning((h.item_a, h.item_b), h.description, "병용금기"))
        for h in contra
    ]
    warnings += [
        (tuple(aliases[n] for n in h.item_names), interaction_warning(h.item_names, h.description, "효능군중복"))
        for h in dup
    ]
    if len(lines) == 1:
        if not mine:
            return ToolResult("")
        lines.append("- 등록된 규칙에서 확인된 경고가 없습니다. (경고가 없다고 안전하다는 뜻은 아닙니다)")
    else:
        lines.append("- 위에 없는 조합은 등록된 규칙에 해당하지 않을 뿐, 안전하다는 뜻은 아닙니다.")
    return ToolResult("\n".join(lines), warnings=warnings)

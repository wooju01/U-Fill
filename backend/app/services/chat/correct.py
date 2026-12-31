"""오타 후보: 이름 찾기가 다 빈손일 때 한 번만 비슷한 약 이름을 찾아 계획에 사실로 준다.

1) 이름 찾기 경로(우리 약 → 백과사전)를 다 돌았는데 결과가 없으면,
2) 질문 낱말의 오타 후보(우리 약 데이터의 실제 약 이름)를 찾아,
3) '[비슷한 이름]' 사실 줄로 계획에 준다 — 그 이름으로 찾을지, 되물을지는 AI가 정한다.

오타 기준은 '혹시 이 약?' 제안과 같다 (첫 글자가 같고 앞부분이 비슷 — similar_names).
검색에도 안 걸리는 짧은 오타('타이네놀' → trigram 0.5 미만)는 같은 두 글자가 든 제품명에서
앞뒤 글자가 맞고 같은 길이로 견줘 닮은 이름을 고른다.
"""

import re
from collections.abc import Sequence
from difflib import SequenceMatcher

from app.providers.web_search.text import keywords, similar_names
from app.rules.symptoms import SYMPTOMS, _VAGUE
from app.services.chat.plan import RECORDS_BY_DATE, SYMPTOM_ACTION
from app.services.chat_tools import SEARCH_CHAIN, ToolContext, _NAME_POOL
from app.services.chat_tools.base import NAME_WORDS

# 한 번에 고를 후보 수 기본값
_CORRECT_CANDIDATES = 2


def correction_due(done) -> bool:
    """지금 오타 후보를 찾을 차례인지: 약 정보 순서를 다 돌았고 다 비었음 (한 번만 찾는 건 부르는 쪽이 본다).

    병용 확인이 껴도 교정한다 (이름 매칭 실패가 곧 오타 신호). 증상·내 기록 경로에는 끼지 않는다
    (그쪽은 이름 찾기가 아니라 별도 의미).
    """
    if not done or any(s.result.observation for s in done):
        return False
    if any(s.action in _NON_NAME_PATHS for s in done):
        return False
    used = {s.action for s in done}
    return all(t in used for t in SEARCH_CHAIN)


# 이름 찾기가 아닌 별도 경로 — 여기가 돌았으면 오타 교정을 하지 않는다
_NON_NAME_PATHS = frozenset({SYMPTOM_ACTION, RECORDS_BY_DATE})


def _is_symptom_word(word: str) -> bool:
    """증상 낱말은 오타가 아니다 ('아프고' → 아프소겐정 같은 엉뚱한 인용 막기, 팀원 dev-agent에서 가져옴)."""
    return bool(_VAGUE.search(word)) or any(p.search(word) for p, _ in SYMPTOMS)


def correction_candidates(ctx: ToolContext, search_text: str, per_word: int = 1, total: int = _CORRECT_CANDIDATES) -> list[tuple[str, str]]:
    """(질문 낱말, 교정된 약 이름) 후보. 우리 약 데이터에서 오타처럼 보이는 실제 이름만 고른다.

    per_word·total: 낱말마다·모두 합쳐 몇 개까지 (실험 모드는 AI가 고르도록 여럿을 준다).
    """
    words = [w for w in keywords(search_text, limit=NAME_WORDS) if len(w) >= 3 and not _is_symptom_word(w)]
    tried = {re.sub(r"\s+", "", w) for w in words} | {re.sub(r"\s+", "", search_text)}
    out: list[tuple[str, str]] = []
    for word in words:
        plain = re.sub(r"\s+", "", word)
        try:
            hits = ctx.retriever.search_by_name(word, None, _NAME_POOL)
        except Exception:
            hits = []
        names = [h.product_name for h in hits]
        if not names and plain:
            # 검색에 안 걸리는 짧은 오타 ('타이네놀' → trigram 0.5 미만이라 빈손):
            # 같은 두 글자가 든 제품명에서 앞뒤 글자가 맞고 같은 길이로 견줘 닮은 이름을 고른다
            # (실측: '타이네놀' → '타이레놀정…' 3개, '파이썬'·'코드'·'끝말잇기' 등은 빈손 그대로)
            try:
                pool: list[str] = []
                for kind in ("human", "animal"):
                    pool += ctx.drug_repo.names_containing(kind, plain[:2], 50)
            except Exception:
                pool = []
            for name in _short_typo_names(plain, pool, limit=per_word):
                if re.sub(r"\s+", "", name) not in tried:
                    out.append((word, name))
        else:
            for name in similar_names(plain, names, limit=per_word):
                if re.sub(r"\s+", "", name) not in tried:
                    out.append((word, name))
        if len(out) >= total:
            break
    return out[:total]


# (실험 모드, 2026-12-18) 오타 후보는 코드가 하나를 골라 찾지 않고 AI에게 사실로 준다 — 고를지, 되물을지는 AI가 정한다.
# 실측: 코드가 첫 후보로 찾아 '게보링'에 게보린정이 아니라 게보린릴랙스연질캡슐로 답함
LOOSE_CANDIDATES = 3


def candidates_fact(candidates: Sequence[tuple[str, str]]) -> str:
    """계획에 덧붙일 사실 한 줄: 못 찾은 낱말과 우리 약 데이터의 비슷한 이름들. 후보가 없으면 빈 글."""
    if not candidates:
        return ""
    words = ", ".join(f"'{w}'" for w in dict.fromkeys(w for w, _ in candidates))
    names = ", ".join(dict.fromkeys(n for _, n in candidates))
    return (
        f"[비슷한 이름] Nothing was found for {words}; it may be a typo. Similar drug names in our data: {names}. "
        "If one of them is clearly what the user meant, search it by that exact name. If you are not sure which one, "
        "choose answer (the user will be asked which drug they meant)."
    )


def loose_correction_fact(done, candidates: Sequence[tuple[str, str]], offered_at: int) -> str:
    """(실험 모드) 후보를 준 뒤 AI가 다른 이름으로 찾아 결과가 나왔으면, 답할 때 알릴 사실 한 줄. 아니면 빈 글."""
    if not candidates:
        return ""
    found = next((s for s in done[offered_at:] if s.result.observation), None)
    if found is None:
        return ""
    words = ", ".join(f"'{w}'" for w in dict.fromkeys(w for w, _ in candidates))
    return f"[이름 고침] 사용자가 적은 {words}(으)로는 찾지 못해 비슷한 이름 '{found.query}'(으)로 찾음 (사용자가 적은 이름과 다름)"


def _short_typo_names(word: str, pool: Sequence[str], limit: int) -> list[str]:
    """검색에 안 걸리는 짧은 오타의 교정 후보. 같은 두 글자가 든 제품명에서 앞뒤 글자가 맞고
    같은 길이로 견줘 닮은 순서대로 (실측: '타이네놀' → '타이레놀정…' 3개).

    한 글자 틀린 짧은 낱말은 전체 유사도로 0.6대에 머물러 기존 기준(0.7)에 안 걸리므로,
    앞뒤 글자 고정 + 같은 길이 비교(0.66 초과)로 좁힌다. 일상 낱말('파이썬'·'코드' 등)은
    끝 글자가 달라 걸러진다.
    """
    scored: list[tuple[float, str]] = []
    if len(word) < 4:
        return []
    for name in pool:
        base = re.sub(r"\(.*?\)", "", name).replace(" ", "")
        if len(base) < len(word):
            continue
        if word[0] != base[0] or word[-1] != base[len(word) - 1]:
            continue
        ratio = SequenceMatcher(None, word, base[: len(word)]).ratio()
        if ratio > 0.66:
            scored.append((-ratio, name))
    return [name for _, name in sorted(scored)[:limit]]

"""도구 호출 교정·재호출: 계획이 깨졌을 때가 아니라, 도구가 다 빈손일 때 한 번만 고쳐 찾는다.

1) 이름 찾기 경로(우리 약 → 식약처 → 백과사전)를 다 돌았는데 결과가 없으면,
2) 질문 낱말의 오타 후보(우리 약 데이터의 실제 약 이름)를 찾아,
3) 그 이름으로 약 정보 순서를 다시 돈다. 처음 맞는 것이 나오면 멈춘다.

오타 기준은 '혹시 이 약?' 제안과 같다 (첫 글자가 같고 앞부분이 비슷 — similar_names).
검색에도 안 걸리는 짧은 오타('타이네놀' → trigram 0.5 미만)는 같은 두 글자가 든 제품명에서
앞뒤 글자가 맞고 같은 길이로 견줘 닮은 이름을 고른다.
한 질문에 한 번만 교정한다. 근거는 교정된 정확한 이름으로 찾은 것이라 그대로 쓴다.
"""

import re
from collections.abc import Sequence
from dataclasses import replace
from difflib import SequenceMatcher

from app.providers.web_search.text import keywords, similar_names
from app.services.chat.plan import RECORDS_BY_DATE, SYMPTOM_ACTION
from app.services.chat_tools import SEARCH_CHAIN, TOOLS, ToolContext, ToolResult, _NAME_POOL, run_tool

# 교정한 단계의 생각 앞에 붙는 표시 (화면의 '규칙' 표시와 함께 어디서 고쳤는지 보인다)
_CORRECTED_MARK = "(규칙) 오타 교정"

# 한 번의 교정에서 시도할 후보 수 (후보마다 약 정보 순서를 돌므로 길어지지 않게)
_CORRECT_CANDIDATES = 2


def correction_due(done) -> bool:
    """지금 오타 교정을 할 차례인지: 약 정보 순서를 다 돌았고 다 비었으며, 아직 교정하지 않음.

    병용 확인이 껴도 교정한다 (이름 매칭 실패가 곧 오타 신호). 증상·내 기록 경로에는 끼지 않는다
    (그쪽은 이름 찾기가 아니라 별도 의미).
    """
    if not done or any(s.result.observation for s in done):
        return False
    if any(s.action in _NON_NAME_PATHS for s in done):
        return False
    used = {s.action for s in done}
    if any(t not in used for t in SEARCH_CHAIN):
        return False
    return not any(s.by_rule and s.thought.startswith(_CORRECTED_MARK) for s in done)


# 이름 찾기가 아닌 별도 경로 — 여기가 돌았으면 오타 교정을 하지 않는다
_NON_NAME_PATHS = frozenset({SYMPTOM_ACTION, RECORDS_BY_DATE})


def corrected_name(done) -> str | None:
    """교정으로 찾은 약 이름 (결과가 있는 교정 단계의 마지막). 없으면 None."""
    for s in reversed(done):
        if s.by_rule and s.thought.startswith(_CORRECTED_MARK) and s.result.observation:
            return s.query
    return None


def correction_fact(done) -> str:
    """(실험) 오타 교정을 AI에게 사실로 알리는 한 줄. 교정이 없으면 빈 글.

    실험 모드에서는 '○○로 보고 답해요.'를 코드가 붙이지 않고, 이 줄을 자료 맨 앞에 넣어 AI가 말하게 한다.
    """
    for s in reversed(done):
        if s.by_rule and s.thought.startswith(_CORRECTED_MARK) and s.result.observation:
            return f"[이름 고침] {s.thought[len(_CORRECTED_MARK):].strip().removesuffix('찾아요').strip()} 찾음 (사용자가 적은 이름과 다름)"
    return ""


def _particle_wo(name: str) -> str:
    """'~으로/로 보고'의 조사 (받침 있으면 '으로')."""
    code = ord(name[-1]) - 0xAC00
    return "로" if 0 <= code <= 11171 and code % 28 == 0 else "으로"


def correction_note(name: str) -> str:
    """교정한 이름으로 답한다는 한 줄 안내 (답 맨 앞에 붙인다)."""
    return f"'{name}'{_particle_wo(name)} 보고 답해요."


def correction_candidates(ctx: ToolContext, search_text: str) -> list[tuple[str, str]]:
    """(질문 낱말, 교정된 약 이름) 후보. 우리 약 데이터에서 오타처럼 보이는 실제 이름만 고른다."""
    words = [w for w in keywords(search_text, limit=5) if len(w) >= 3]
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
            for name in _short_typo_names(plain, pool, limit=1):
                if re.sub(r"\s+", "", name) not in tried:
                    out.append((word, name))
        else:
            for name in similar_names(plain, names, limit=1):
                if re.sub(r"\s+", "", name) not in tried:
                    out.append((word, name))
        if len(out) >= _CORRECT_CANDIDATES:
            break
    return out[:_CORRECT_CANDIDATES]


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


def correction_attempts(
    ctx: ToolContext, candidates: Sequence[tuple[str, str]]
) -> list[tuple[str, str, str, ToolResult]]:
    """후보 이름으로 약 정보 순서를 다시 돈다. (행동, 검색어, 생각, 결과) 목록 — 처음 맞는 것이 나오면 멈춘다."""
    attempts: list[tuple[str, str, str, ToolResult]] = []
    for original, name in candidates:
        for action in SEARCH_CHAIN:
            label = TOOLS[action].label
            thought = f"{_CORRECTED_MARK} '{original}'을(를) '{name}'으로 보고 찾아요"
            result = run_tool(action, replace(ctx, search_text=name))
            attempts.append((action, name, thought, result))
            if result.observation:
                return attempts
    return attempts

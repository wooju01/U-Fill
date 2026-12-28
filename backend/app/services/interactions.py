"""F08 병용금기 + F09 효능군 중복 + 같은 성분 중복. 판정은 rules/interaction_rules.py, AI는 설명만.

약 정보는 우리 약 데이터(`drugs`), 판정 근거는 식약처 DUR(병용금기·효능군중복, 품목기준코드로 조회)이다.
같은 성분 중복은 성분 이름으로 규칙이 판정한다. 성분은 약 데이터 → (비어 있으면) DUR 품목정보 → 제품명 괄호 순서로 얻는다.
약 데이터가 mock이면(테스트) mock 예시 규칙으로 판정한다 (같은 성분 중복은 mock에서도 그대로).
"""

import logging
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field

from app.core.exceptions import NotFoundError, error_stage
from app.providers.llm.base import LLMProvider
from app.repositories.drugs import DrugsRepository
from app.rules.interaction_rules import (
    ContraindicationHit,
    DuplicateHit,
    MedItem,
    SameIngredientHit,
    find_contraindications,
    find_efficacy_duplicates,
    find_group_duplicates,
    find_same_ingredients,
    find_taboo_hits,
    ingredients_from_name,
)
from app.schemas.drugs import DrugDetail
from app.schemas.interactions import (
    ContraindicationWarning,
    DuplicateWarning,
    InteractionResponse,
    SameIngredientWarning,
)

logger = logging.getLogger(__name__)

_SYSTEM = "아래 DUR 판정 결과를 쉬운 말로 설명하라. 복용 중단·변경을 권하지 말고 전문가 상담을 안내하라."
NO_WARNING = "식약처 DUR에서 확인된 병용금기·효능군 중복 경고와 같은 성분 중복이 없어요. 경고가 없다고 함께 먹어도 안전하다는 뜻은 아니니 의사나 약사와 상의하세요."
# AI 설명 없이 판정만 줄 때(explain=False) 경고가 있으면 쓰는 문장
WARNING_FOUND = "확인이 필요한 조합이 있어요. 먹던 약을 스스로 끊거나 바꾸지 말고, 함께 먹기 전에 의사나 약사와 꼭 상의하세요."
# 효능군중복 조회를 동시에 몇 개까지 (공공 API 한 번에 0.5~3초)
_EFFICACY_WORKERS = 4


@dataclass(frozen=True)
class DurLookups:
    """식약처 DUR 조회 함수. 비어 있으면 그 판정은 하지 못한다(확인 못 한 약으로 알림).

    taboos: (약 번호, 품목기준코드) → 상대 성분별 병용금기. 상세 화면·채팅과 같은 함수(DB에 저장된 게 있으면 DB).
    efficacy: 품목기준코드 → DUR 효능군 이름들.
    ingredients: 품목기준코드 → 성분 이름들 (DUR 품목정보). 약 데이터에 성분이 비어 있을 때만 부른다.
    mock: 약 데이터가 mock이면 True — DUR을 부르지 않고 mock 예시 규칙으로 판정한다.
    """

    taboos: Callable[[int, str], list[dict]] | None = None
    efficacy: Callable[[str], list[str]] | None = None
    ingredients: Callable[[str], list[str]] | None = None
    mock: bool = False


@dataclass
class Judgement:
    contraindications: list[ContraindicationHit] = field(default_factory=list)
    duplicates: list[DuplicateHit] = field(default_factory=list)
    same_ingredients: list[SameIngredientHit] = field(default_factory=list)
    # DUR로 확인하지 못한 약 이름 (품목기준코드 없음·동물용 약·조회 실패·DUR 설정 없음·약 데이터에 없음)
    unchecked: list[str] = field(default_factory=list)


def _load(drugs: DrugsRepository, drug_ids: list[int], missing_ok: bool) -> tuple[list[DrugDetail], list[int]]:
    found, missing = [], []
    for drug_id in dict.fromkeys(drug_ids):
        drug = drugs.get_drug(drug_id)
        if drug is not None:
            found.append(drug)
        elif missing_ok:
            missing.append(drug_id)
        else:
            raise NotFoundError(f"약을 찾을 수 없습니다: {drug_id}")
    return found, missing


def _lookup_all(fetch: Callable[[str], list[str]], codes: list[str], what: str) -> dict[str, list[str] | None]:
    """품목기준코드마다 DUR 조회 (실패는 None). 공공 API만 부르므로 동시에 조회한다."""
    def one(code: str) -> list[str] | None:
        try:
            return fetch(code)
        except Exception:
            logger.warning("DUR %s 조회 실패 (품목기준코드=%s)", what, code)
            return None

    with ThreadPoolExecutor(max_workers=_EFFICACY_WORKERS) as pool:
        return dict(zip(codes, pool.map(one, codes)))


def _ingredients(details: list[DrugDetail], dur: DurLookups) -> list[tuple[str, ...]]:
    """약마다 성분: 약 데이터 → (비어 있으면) DUR 품목정보 → 제품명 괄호 속 성분. 끝내 모르면 빈 값(비교하지 않음).

    채팅·검색으로 들어온 약은 성분 칸이 빈 경우가 많다 (실측: 사람 약 234개 중 156개).
    """
    need = [d.item_code for d in details if not d.ingredients and d.kind == "human" and d.item_code]
    fetched = _lookup_all(dur.ingredients, need, "성분") if dur.ingredients is not None and need else {}
    out = []
    for d in details:
        names = tuple(d.ingredients) or tuple(fetched.get(d.item_code) or ()) or ingredients_from_name(d.product_name)
        out.append(names)
    return out


def judge(drugs: DrugsRepository, dur: DurLookups, drug_ids: list[int], missing_ok: bool = False) -> Judgement:
    """약 번호들의 조합 경고. missing_ok면 약 데이터에 없는 번호는 오류 대신 확인 못 한 약으로 센다(복용 요약)."""
    details, missing = _load(drugs, drug_ids, missing_ok)
    unchecked = [f"약 번호 {i}" for i in missing]

    if dur.mock:
        items = [MedItem(d.product_name, tuple(d.ingredients), d.efficacy_group) for d in details]
        rules = drugs.get_dur_rules() if hasattr(drugs, "get_dur_rules") else []
        return Judgement(
            find_contraindications(items, rules), find_efficacy_duplicates(items, rules), find_same_ingredients(items), unchecked
        )

    # DUR은 사람 약의 품목기준코드로만 찾는다
    checkable = [d.kind == "human" and bool(d.item_code) for d in details]
    codes = [d.item_code for d, ok in zip(details, checkable) if ok]
    taboos: list[list[dict] | None] = []
    # 공공 API 한 번이 1초~1분까지 걸려서 성분·효능군(API만 부름)은 병용금기와 동시에 찾는다
    with ThreadPoolExecutor(max_workers=2) as pool:
        ingredients_job = pool.submit(_ingredients, details, dur)
        efficacy_job = pool.submit(_lookup_all, dur.efficacy, codes, "효능군") if dur.efficacy is not None and codes else None
        for drug, ok in zip(details, checkable):
            result = None
            if ok and dur.taboos is not None:
                try:
                    # DB 세션을 쓰므로 하나씩 (처음 조회한 약만 DUR API를 부르고, 다음부터는 저장된 것을 읽는다)
                    result = dur.taboos(drug.id, drug.item_code)
                except Exception:
                    logger.warning("DUR 병용금기 조회 실패 (drug_id=%s)", drug.id)
            taboos.append(result)
        names = ingredients_job.result()
        by_code = efficacy_job.result() if efficacy_job else {}
    items = [MedItem(d.product_name, n, d.efficacy_group) for d, n in zip(details, names)]
    groups = [by_code.get(d.item_code) if ok else None for d, ok in zip(details, checkable)]

    for drug, taboo, group in zip(details, taboos, groups):
        if taboo is None or group is None:
            unchecked.append(drug.product_name)
    return Judgement(
        find_taboo_hits(items, taboos), find_group_duplicates(items, groups), find_same_ingredients(items), unchecked
    )


def _hit_lines(j: Judgement) -> str:
    lines = [f"병용금기: {h.item_a} + {h.item_b} ({h.ingredient_a}·{h.ingredient_b}) — {h.description}" for h in j.contraindications]
    lines += [f"효능군 중복({h.efficacy_group}): {', '.join(h.item_names)}" for h in j.duplicates]
    lines += [f"같은 성분 중복({h.ingredient}): {', '.join(h.item_names)}" for h in j.same_ingredients]
    return "\n".join(lines)


def check_interactions(
    drugs: DrugsRepository, dur: DurLookups, llm: LLMProvider, drug_ids: list[int], explain: bool = True
) -> InteractionResponse:
    """조합 경고. explain=False면 AI를 부르지 않는다 (AI 서버가 느리거나 꺼져 있어도 판정은 바로 보이게)."""
    j = judge(drugs, dur, drug_ids)
    contra = [
        ContraindicationWarning(
            drug_a=h.item_a, drug_b=h.item_b, ingredient_a=h.ingredient_a,
            ingredient_b=h.ingredient_b, description=h.description, source=h.source,
        )
        for h in j.contraindications
    ]
    dups = [
        DuplicateWarning(efficacy_group=h.efficacy_group, drugs=list(h.item_names),
                         description=h.description, source=h.source)
        for h in j.duplicates
    ]
    same = [
        SameIngredientWarning(ingredient=h.ingredient, drugs=list(h.item_names), description=h.description, source=h.source)
        for h in j.same_ingredients
    ]
    if not (contra or dups or same):
        explanation = NO_WARNING
    elif explain:
        with error_stage("조합 경고 설명"):
            explanation = llm.generate(_SYSTEM, _hit_lines(j))
    else:
        explanation = WARNING_FOUND
    if j.unchecked:
        explanation += f" 다음 약은 DUR로 확인하지 못했어요: {', '.join(j.unchecked)}."
    return InteractionResponse(
        contraindications=contra, duplicates=dups, same_ingredients=same, unchecked=j.unchecked, explanation=explanation
    )

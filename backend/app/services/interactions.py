"""F08 병용금기 + F09 효능군 중복. 판정은 rules/interaction_rules.py, AI는 설명만.

약 정보는 우리 약 데이터(`drugs`), 판정 근거는 식약처 DUR(병용금기·효능군중복, 품목기준코드로 조회)이다.
약 데이터가 mock이면(테스트) mock 예시 규칙으로 판정한다.
"""

import logging
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field

from app.core.exceptions import error_stage
from app.core.exceptions import NotFoundError
from app.providers.llm.base import LLMProvider
from app.repositories.drugs import DrugsRepository
from app.rules.interaction_rules import (
    ContraindicationHit,
    DuplicateHit,
    MedItem,
    find_contraindications,
    find_efficacy_duplicates,
    find_group_duplicates,
    find_taboo_hits,
)
from app.schemas.drugs import DrugDetail
from app.schemas.interactions import ContraindicationWarning, DuplicateWarning, InteractionResponse

logger = logging.getLogger(__name__)

_SYSTEM = "아래 DUR 판정 결과를 쉬운 말로 설명하라. 복용 중단·변경을 권하지 말고 전문가 상담을 안내하라."
NO_WARNING = "식약처 DUR에서 확인된 병용금기·효능군 중복 경고가 없어요. 경고가 없다고 함께 먹어도 안전하다는 뜻은 아니니 의사나 약사와 상의하세요."
# 효능군중복 조회를 동시에 몇 개까지 (공공 API 한 번에 0.5~3초)
_EFFICACY_WORKERS = 4


@dataclass(frozen=True)
class DurLookups:
    """식약처 DUR 조회 함수. 비어 있으면 그 판정은 하지 못한다(확인 못 한 약으로 알림).

    taboos: (약 번호, 품목기준코드) → 상대 성분별 병용금기. 상세 화면·채팅과 같은 함수(DB에 저장된 게 있으면 DB).
    efficacy: 품목기준코드 → DUR 효능군 이름들.
    mock: 약 데이터가 mock이면 True — DUR을 부르지 않고 mock 예시 규칙으로 판정한다.
    """

    taboos: Callable[[int, str], list[dict]] | None = None
    efficacy: Callable[[str], list[str]] | None = None
    mock: bool = False


@dataclass
class Judgement:
    contraindications: list[ContraindicationHit] = field(default_factory=list)
    duplicates: list[DuplicateHit] = field(default_factory=list)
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


def _efficacy_groups(dur: DurLookups, codes: list[str]) -> dict[str, list[str] | None]:
    """품목기준코드마다 효능군 (조회 실패는 None). 공공 API만 부르므로 동시에 조회한다."""
    def one(code: str) -> list[str] | None:
        try:
            return dur.efficacy(code)  # type: ignore[misc]
        except Exception:
            logger.warning("DUR 효능군 조회 실패 (품목기준코드=%s)", code)
            return None

    with ThreadPoolExecutor(max_workers=_EFFICACY_WORKERS) as pool:
        return dict(zip(codes, pool.map(one, codes)))


def judge(drugs: DrugsRepository, dur: DurLookups, drug_ids: list[int], missing_ok: bool = False) -> Judgement:
    """약 번호들의 조합 경고. missing_ok면 약 데이터에 없는 번호는 오류 대신 확인 못 한 약으로 센다(복용 요약)."""
    details, missing = _load(drugs, drug_ids, missing_ok)
    items = [MedItem(d.product_name, tuple(d.ingredients), d.efficacy_group) for d in details]
    unchecked = [f"약 번호 {i}" for i in missing]

    if dur.mock:
        rules = drugs.get_dur_rules() if hasattr(drugs, "get_dur_rules") else []
        return Judgement(find_contraindications(items, rules), find_efficacy_duplicates(items, rules), unchecked)

    # DUR은 사람 약의 품목기준코드로만 찾는다
    checkable = [d.kind == "human" and bool(d.item_code) for d in details]
    taboos: list[list[dict] | None] = []
    for drug, ok in zip(details, checkable):
        result = None
        if ok and dur.taboos is not None:
            try:
                # DB 세션을 쓰므로 하나씩 (처음 조회한 약만 DUR API를 부르고, 다음부터는 저장된 것을 읽는다)
                result = dur.taboos(drug.id, drug.item_code)
            except Exception:
                logger.warning("DUR 병용금기 조회 실패 (drug_id=%s)", drug.id)
        taboos.append(result)
    codes = [d.item_code for d, ok in zip(details, checkable) if ok]
    by_code = _efficacy_groups(dur, codes) if dur.efficacy is not None and codes else {}
    groups = [by_code.get(d.item_code) if ok else None for d, ok in zip(details, checkable)]

    for drug, taboo, group in zip(details, taboos, groups):
        if taboo is None or group is None:
            unchecked.append(drug.product_name)
    return Judgement(find_taboo_hits(items, taboos), find_group_duplicates(items, groups), unchecked)


def _hit_lines(j: Judgement) -> str:
    lines = [f"병용금기: {h.item_a} + {h.item_b} ({h.ingredient_a}·{h.ingredient_b}) — {h.description}" for h in j.contraindications]
    lines += [f"효능군 중복({h.efficacy_group}): {', '.join(h.item_names)}" for h in j.duplicates]
    return "\n".join(lines)


def check_interactions(drugs: DrugsRepository, dur: DurLookups, llm: LLMProvider, drug_ids: list[int]) -> InteractionResponse:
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
    if contra or dups:
        with error_stage("조합 경고 설명"):
            explanation = llm.generate(_SYSTEM, _hit_lines(j))
    else:
        explanation = NO_WARNING
    if j.unchecked:
        explanation += f" 다음 약은 DUR로 확인하지 못했어요: {', '.join(j.unchecked)}."
    return InteractionResponse(contraindications=contra, duplicates=dups, unchecked=j.unchecked, explanation=explanation)

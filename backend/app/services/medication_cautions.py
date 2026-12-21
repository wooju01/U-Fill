"""내 정보 '복용 주의': 최근 한 달 동안 하루라도 먹은 약에서 확인할 점을 찾는다 (AI는 쓰지 않음).

판정은 rules/(하루 용량·투여기간 intake_limits, 조합 interaction_rules), 근거는 식약처 허가정보·DUR이다.
식약처 자료는 약을 등록할 때 받아 DB에 남긴 것을 쓰고, 아직 받는 중인 약은 pending으로 알린다(기다리지 않음).
둘로 나눈다:
- check_medications: 하루 용량·투여기간·마약류·같은 성분
- check_combinations: 병용금기·효능군 중복 (같은 날 먹은 약끼리만)
경고가 없어도 '안전하다'고 하지 않고, 확인하지 못한 약과 기준이 없는 약을 따로 알린다.
"""

import logging
import re
from collections.abc import Callable, Iterable
from dataclasses import dataclass, replace
from datetime import date, datetime, timedelta
from itertools import combinations

from app.providers.drug_safety.base import DrugFact, DrugSafetyProvider, LookupPending
from app.repositories.drugs import DrugsRepository, compact_name
from app.repositories.medications import MedicationsRepository
from app.rules.intake_limits import (
    DOSE_SOURCE,
    PERIOD_SOURCE,
    MedUse,
    arrange,
    daily_strengths,
    find_long_use,
    find_over_dose,
    parse_dose,
    route_of_product,
    same_day_groups,
)
from app.rules.interaction_rules import (
    DUR_DUPLICATE_NOTE,
    DUR_DUPLICATE_SOURCE,
    MedItem,
    find_group_duplicates,
    find_same_ingredients,
    find_taboo_hits,
)
from app.schemas.medication_cautions import Caution, CautionCase, MedicationCautionsResponse, UncheckedDrug
from app.schemas.medications import Medication

logger = logging.getLogger(__name__)

WINDOW_DAYS = 30

ASK = "약사와 확인해 보세요."
PERMIT_SOURCE = "식약처 의약품 제품 허가정보"
SAME_INGREDIENT_SOURCE = "성분 비교 (식약처 허가정보)"
NOT_FOUND = "식약처 허가정보에서 찾지 못했어요."
LOOKUP_FAILED = "식약처가 제때 답하지 않아 확인하지 못했어요."
NO_DOSE = "1회 양이나 하루 횟수를 알 수 없어 하루 용량은 확인하지 못했어요."
NO_STRENGTH = "함량을 알 수 없어 하루 용량은 확인하지 못했어요."
UNSURE_SALT = "성분 표기가 기준과 달라 하루 용량을 정확히 견주지 못했어요."
COMBO_FAILED = "병용금기·효능군을 확인하지 못했어요."

_NARCOTIC = {
    "향정": ("향정신성의약품", "의존이 생길 수 있어 나라에서 관리하는 약이에요. 처방받은 양과 기간을 지키고, 스스로 끊지 말고 의사와 상의하세요."),
    "마약": ("마약", "의존이 생길 수 있어 나라에서 엄격히 관리하는 약이에요. 처방받은 양과 기간을 지키고, 스스로 끊지 말고 의사와 상의하세요."),
    "한외마약": ("한외마약", "마약 성분이 적은 양 들어 있지만 마약류로는 관리하지 않는 약이에요. 정해진 양과 기간을 지켜 드세요."),
}


@dataclass(frozen=True)
class _Taken:
    """복용 한 건과 그 제품의 식약처 자료."""

    use: MedUse
    fact: DrugFact | None


def _start(med: Medication) -> date | None:
    digits = re.sub(r"\D", "", med.dispense_date)
    try:
        return datetime.strptime(digits[:8], "%Y%m%d").date()
    except ValueError:
        return None


# 뒤에서 받는 중인 자료
_PENDING = object()


def _look_up(jobs: dict[str, Callable[[], object]], what: str) -> dict[str, object]:
    """저장된 자료 읽기. 받는 중이면 _PENDING, 실패한 것은 결과에 없다."""
    out: dict[str, object] = {}
    for key, job in jobs.items():
        try:
            out[key] = job()
        except LookupPending:
            out[key] = _PENDING
        except Exception as e:  # 약 이름은 건강정보라 로그에 남기지 않는다
            logger.warning("복용 주의 %s 조회 실패: %s", what, type(e).__name__)
    return out


def _collect(
    repo: MedicationsRepository, drugs: DrugsRepository, safety: DrugSafetyProvider, user_id: str, first: date, last: date,
    with_limits: bool,
) -> tuple[list[_Taken], list[_Taken], dict[str, UncheckedDrug], list[str], object]:
    """(기간 안에 먹은 약, 이어 먹은 날을 셀 예전 약까지 모두, 확인 못 한 약, 받는 중인 약 이름, 기준 목록).

    제품 정보는 기간 안의 약만 조회하고, 예전 약은 같은 제품이면 그 정보를 함께 쓴다.
    """
    uses: list[MedUse] = []
    queries: dict[str, tuple[str, str, str]] = {}
    unchecked: dict[str, UncheckedDrug] = {}
    for med in repo.list(user_id):
        name = med.drug_name or med.product_name
        start = _start(med)
        if start is None and med.dispense_date.strip():
            continue  # 날짜를 읽을 수 없는 기록 (복용 요약과 같이 세지 않음)
        days = int(d) if (d := re.sub(r"\D", "", med.days_total)) else 1
        key = compact_name(name)
        dose = parse_dose(med.dose_once, med.doses_daily, med.unit, med.memo or "", len(med.time_slots))
        use = MedUse(key, name, start, min(max(days, 1), 3650), dose)
        if use.in_window(first, last) and key not in queries:
            drug = drugs.get_drug(med.drug_id) if med.drug_id is not None else None
            if drug is not None and drug.kind != "human":
                unchecked[key] = UncheckedDrug(name=name, reason="사람 약이 아니라 확인하지 않았어요.")
                continue
            # 심평원 보험코드, 품목기준코드, 이름
            queries[key] = (med.item_code.strip(), (drug.item_code or "") if drug else "", name)
        uses.append(use)

    jobs: dict[str, Callable[[], object]] = {k: (lambda q=q: safety.find(*q)) for k, q in queries.items()}
    if with_limits and queries:
        jobs[""] = safety.limits
    found = _look_up(jobs, "약 정보")
    pending: list[str] = []
    for key, (_, _, name) in queries.items():
        if found.get(key) is _PENDING:
            pending.append(name)
        elif found.get(key) is None:
            unchecked[key] = UncheckedDrug(name=name, reason=NOT_FOUND if key in found else LOOKUP_FAILED)

    def filled(use: MedUse) -> _Taken:
        fact = found.get(use.key)
        if not isinstance(fact, DrugFact):
            return _Taken(use, None)
        return _Taken(replace(use, strengths=fact.strengths, dose=None if fact.strength_unknown else use.dose), fact)

    # 이름이 달라도(보험코드로 찾은 이름·사진에서 읽은 이름) 같은 품목이면 한 제품으로 본다
    taken = [filled(u) for u in uses]
    facts = {t.fact.item_code: t.fact for t in taken if t.fact}
    merged = arrange([replace(t.use, key=t.fact.item_code) if t.fact else t.use for t in taken])
    everything = [_Taken(u, facts.get(u.key)) for u in merged]
    return [t for t in everything if t.use.in_window(first, last)], everything, unchecked, pending, found.get("")


def _mg(value: float) -> str:
    return f"{value:,.3f}".rstrip("0").rstrip(".") + "mg"


def _items(taken: list[_Taken]) -> list[MedItem]:
    return [MedItem(t.use.name, tuple(dict.fromkeys(s.name for s in t.fact.strengths))) for t in taken]


def _case(names: Iterable[str], first: date | None, last: date | None) -> CautionCase:
    return CautionCase(drugs=list(dict.fromkeys(names)), first_date=first, last_date=last)


def _by_group(hits: list[tuple[date, date, object]], group: Callable[[object], str]) -> dict[str, list[CautionCase]]:
    """중복을 성분·효능군마다 모은다. 다른 날의 중복에 통째로 든 것은 뺀다 (A·B·C가 겹친 날과 A·B만 겹친 날)."""
    out: dict[str, list[CautionCase]] = {}
    for begin, end, hit in sorted(hits, key=lambda h: -len(h[2].item_names)):
        cases = out.setdefault(group(hit), [])
        names = set(hit.item_names)
        holder = next((c for c in cases if names <= set(c.drugs)), None)
        if holder is None:
            cases.append(_case(hit.item_names, begin, end))
        elif names == set(holder.drugs):  # 다른 약이 끼거나 빠져 묶음만 달라진 날
            holder.first_date, holder.last_date = min(holder.first_date, begin), max(holder.last_date, end)
    for cases in out.values():
        cases.sort(key=lambda c: c.first_date)
    return out


def _window(today: date | None) -> tuple[date, date]:
    last = today or date.today()
    return last - timedelta(days=WINDOW_DAYS - 1), last


def check_medications(
    repo: MedicationsRepository, drugs: DrugsRepository, safety: DrugSafetyProvider, user_id: str, today: date | None = None
) -> MedicationCautionsResponse:
    """하루 용량 초과·오래 복용·마약류·같은 성분 중복."""
    first, last = _window(today)
    taken, everything, unchecked, pending, limits = _collect(repo, drugs, safety, user_id, first, last, with_limits=True)
    known = [t for t in taken if t.fact]
    uses = [t.use for t in known]
    cautions: list[Caution] = []
    no_limit: list[str] = []

    if isinstance(limits, list):
        doses = find_over_dose(uses, limits, first, last)
        for hit in doses.hits:
            who = f" 이 기준은 '{hit.condition}'에게 해당해요." if hit.condition else ""
            cautions.append(
                Caution(
                    type="over_dose", title=f"하루 용량 · {hit.ingredient}", cases=[_case(hit.drugs, hit.first, hit.last)],
                    message=f"하루에 먹는 양이 기준보다 많을 수 있어요. {ASK}{who}",
                    basis=f"하루 {_mg(hit.total_mg)} · 기준 {_mg(hit.limit_mg)}",
                    source=DOSE_SOURCE,
                )
            )
        periods, has_period = find_long_use([t.use for t in everything if t.fact], limits, first, last)
        for hit in periods:
            cautions.append(
                Caution(
                    type="long_use", title=f"복용 기간 · {hit.ingredient}", cases=[_case(hit.drugs, hit.first, hit.last)],
                    message=f"이어서 먹는 기간이 기준보다 길 수 있어요. {ASK}",
                    basis=f"이어서 {hit.days}일 · 기준 {hit.limit_days}일",
                    source=PERIOD_SOURCE,
                )
            )
        covered = doses.covered | has_period
        for t in known:
            if t.use.key not in covered:
                no_limit.append(t.use.name)
            elif t.use.key in doses.covered and not (t.use.dose and daily_strengths(t.use.strengths, t.use.dose)):
                unknown = t.fact.strength_unknown or t.use.dose is not None
                unchecked.setdefault(t.use.key, UncheckedDrug(name=t.use.name, reason=NO_STRENGTH if unknown else NO_DOSE))
            elif t.use.name in doses.unsure:
                unchecked.setdefault(t.use.key, UncheckedDrug(name=t.use.name, reason=UNSURE_SALT))
    elif limits is _PENDING:
        pending += [t.use.name for t in known]
    else:
        for t in known:
            unchecked.setdefault(t.use.key, UncheckedDrug(name=t.use.name, reason="하루 용량·투여기간 기준을 불러오지 못했어요."))

    narcotics: dict[str, list[_Taken]] = {}
    for t in known:
        if t.fact.narcotic:
            narcotics.setdefault(t.fact.narcotic, []).append(t)
    for kind, members in narcotics.items():
        label, message = _NARCOTIC.get(kind, (kind, f"나라에서 따로 관리하는 약이에요. {ASK}"))
        starts = [m.use.start for m in members if m.use.start]
        ends = [m.use.end for m in members if m.use.end]
        cautions.append(
            Caution(
                type="narcotic", title=f"마약류 구분 · {label}", message=message, source=PERMIT_SOURCE,
                cases=[_case([m.use.name for m in members], min(starts, default=None), max(ends, default=None))],
            )
        )

    # 바르는 약·안약은 몸에 들어가는 양이 달라 같은 성분이어도 세지 않는다
    inner = [t for t in known if route_of_product(t.use.name) != "external"]
    items = _items(inner)
    same = [
        (begin, end, hit)
        for begin, end, members in same_day_groups([t.use for t in inner], first, last)
        for hit in find_same_ingredients([items[i] for i in members])
    ]
    for ingredient, cases in _by_group(same, lambda h: h.ingredient).items():
        cautions.append(
            Caution(
                type="same_ingredient", title=f"같은 성분 · {ingredient}", cases=cases,
                message=f"같은 성분이 든 약을 같은 날 먹었어요. 그 성분을 생각보다 많이 먹게 될 수 있어요. {ASK}",
                source=SAME_INGREDIENT_SOURCE,
            )
        )
    return MedicationCautionsResponse(
        first_date=first, last_date=last, med_count=len({t.use.key for t in taken}), cautions=cautions,
        unchecked=list(unchecked.values()), pending=list(dict.fromkeys(pending)), no_limit=list(dict.fromkeys(no_limit)),
    )


def check_combinations(
    repo: MedicationsRepository, drugs: DrugsRepository, safety: DrugSafetyProvider, user_id: str, today: date | None = None
) -> MedicationCautionsResponse:
    """병용금기·효능군 중복. 같은 날 먹은 약끼리만 본다."""
    first, last = _window(today)
    taken, _, unchecked, pending, _ = _collect(repo, drugs, safety, user_id, first, last, with_limits=False)
    known = [t for t in taken if t.fact]
    groups = same_day_groups([t.use for t in known], first, last)
    codes = {known[i].use.key for *_, members in groups for i in members if known[i].fact.item_code}
    taboos = _look_up({c: (lambda c=c: safety.combo_taboos(c)) for c in codes}, "병용금기")
    efficacy = _look_up({c: (lambda c=c: safety.efficacy_groups(c)) for c in codes}, "효능군")
    waiting = {c for c in codes if taboos.get(c) is _PENDING or efficacy.get(c) is _PENDING}
    taboos = {c: v for c, v in taboos.items() if v is not _PENDING}
    efficacy = {c: v for c, v in efficacy.items() if v is not _PENDING}
    items = _items(known)
    cautions: list[Caution] = []

    pairs: dict[frozenset[str], Caution] = {}
    for begin, end, members in groups:
        for i, j in combinations(members, 2):
            pair = frozenset((known[i].use.key, known[j].use.key))
            if len(pair) < 2:
                continue
            if old := pairs.get(pair):
                old.cases[0].first_date, old.cases[0].last_date = min(old.cases[0].first_date, begin), max(old.cases[0].last_date, end)
                continue
            for hit in find_taboo_hits([items[i], items[j]], [taboos.get(known[i].use.key), taboos.get(known[j].use.key)]):
                pairs[pair] = Caution(
                    type="taboo", title="병용금기", cases=[_case((hit.item_a, hit.item_b), begin, end)],
                    message=f"{hit.description.rstrip('.')}. 의사나 약사에게 꼭 확인하세요.",
                    basis=f"{hit.ingredient_a} · {hit.ingredient_b}", source=hit.source,
                )
    cautions += pairs.values()

    dups = [
        (begin, end, hit)
        for begin, end, members in groups
        for hit in find_group_duplicates([items[i] for i in members], [efficacy.get(known[i].use.key) for i in members])
    ]
    for group, cases in _by_group(dups, lambda h: h.efficacy_group).items():
        cautions.append(
            Caution(
                type="same_efficacy", title=f"효능군 중복 · {group}", cases=cases,
                message=f"{DUR_DUPLICATE_NOTE} {ASK}", source=DUR_DUPLICATE_SOURCE,
            )
        )
    for t in known:
        if t.use.key in waiting:
            pending.append(t.use.name)
        elif t.use.key in codes and (t.use.key not in taboos or t.use.key not in efficacy):
            unchecked.setdefault(t.use.key, UncheckedDrug(name=t.use.name, reason=COMBO_FAILED))
    return MedicationCautionsResponse(
        first_date=first, last_date=last, med_count=len({t.use.key for t in taken}), cautions=cautions,
        unchecked=list(unchecked.values()), pending=list(dict.fromkeys(pending)),
    )


def prefetch(
    repo: MedicationsRepository, drugs: DrugsRepository, safety: DrugSafetyProvider | None, user_id: str, today: date | None = None
) -> None:
    """약을 등록·수정한 직후 최근에 먹은 약 중 아직 없는 자료만 뒤에서 받게 한다. 실패해도 등록은 그대로 둔다."""
    if safety is None:
        return
    try:
        _collect(repo, drugs, safety, user_id, *_window(today), with_limits=True)
    except Exception as e:
        logger.warning("복용 주의 자료를 미리 받지 못함: %s", type(e).__name__)

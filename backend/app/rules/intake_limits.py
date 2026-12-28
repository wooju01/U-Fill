"""하루 최대 용량·투여기간 판정 (내 정보 '복용 주의').

기준은 식약처 DUR 성분정보(용량주의·투여기간주의)만 쓴다. 기준이 없거나 읽을 수 없는 성분은 판정하지 않는다
('안전'이 아니라 '기준 없음'). 염·수화물 이름이 달라 양을 똑같이 견줄 수 없으면 크게 넘을 때만 알린다.
FastAPI·DB에 의존하지 않는 순수 함수만 둔다.
"""

import re
from collections.abc import Iterable
from dataclasses import dataclass, field, replace
from datetime import date, timedelta

from app.rules.interaction_rules import base_ingredient

DOSE_SOURCE = "식약처 DUR 용량주의"
PERIOD_SOURCE = "식약처 DUR 투여기간주의"

# 염·수화물 이름이 달라 무게를 그대로 견줄 수 없을 때, 이만큼 넘어야 알린다
# (실측: 록소프로펜나트륨 기준 180mg, 제품은 수화물 68.1mg × 3 = 204.3mg이지만 무수물로는 딱 180mg)
_UNSURE_RATIO = 1.5
# 같은 약을 이만큼 일찍 다시 받은 것은 앞 약을 다 먹고 이어 먹는 것으로 본다 (겹쳐 먹는 것으로 세지 않게)
EARLY_REFILL_DAYS = 3

_UNIT_MG = {
    "그램": 1000.0, "밀리그램": 1.0, "마이크로그램": 0.001,
    "g": 1000.0, "mg": 1.0, "㎎": 1.0, "μg": 0.001, "㎍": 0.001, "mcg": 0.001,
}


def _squash(text: str) -> str:
    return re.sub(r"\s+", "", text or "")


def _number(text: str) -> float | None:
    try:
        return float((text or "").replace(",", "").strip())
    except ValueError:
        return None


def to_mg(amount: str, unit: str) -> float | None:
    """'2.4', '그램' → 2400.0. 무게 단위가 아니면(아이.유·밀리리터) None."""
    value, scale = _number(amount), _UNIT_MG.get((unit or "").strip())
    return round(value * scale, 6) if value is not None and scale else None


# ---------- 약에 든 성분 양 ----------


@dataclass(frozen=True)
class Strength:
    """제품에 든 주성분 하나. pers는 이 양이 든 제품 양: ((1, '정'),), ((20, 'mL'), (1, '포'))."""

    name: str
    amount_mg: float | None
    pers: tuple[tuple[float, str], ...] = ()
    code: str = ""  # 식약처 성분 코드 ('M239566')
    as_name: str = ""  # '무수물로서 60mg'의 '무수물'
    as_mg: float | None = None


@dataclass(frozen=True)
class Dose:
    """한 번에 먹는 양 × 하루 횟수."""

    amount: float
    unit: str
    times: float


_PER = re.compile(r"(\d+(?:\.\d+)?)\s*(정|캡슐|포|매|mL|ml|㎖|밀리리터|g(?![a-zA-Z])|그램)")
_PER_UNIT = {"ml": "mL", "㎖": "mL", "밀리리터": "mL", "그램": "g"}


def parse_pers(total: str) -> tuple[tuple[float, str], ...]:
    """'총량' 글자 → 제품 양. '1정125.7밀리그램' → ((1, 정),), '이 약 20mL 중-1포' → ((20, mL), (1, 포))."""
    found = []
    for number, unit in _PER.findall(total or ""):
        if (value := _number(number)) and value > 0:
            found.append((value, _PER_UNIT.get(unit, unit)))
    return tuple(found)


def parse_dose(dose_once: str, doses_daily: str, unit: str, memo: str, slots: int) -> Dose | None:
    """내 약에 적힌 양 → Dose. 1회 양이나 하루 횟수를 모르면 None (짐작하지 않는다).

    심평원에서 가져온 약은 1회투약량·1일투여횟수·단위('1정', '20mL/포'), 사진·직접 등록은 메모('1회 1정, 식후 30분')와
    시간대 수로 안다. 병째로 받는 물약('100mL/병')은 한 번에 먹는 양을 알 수 없어 None.
    """
    amount, times = _number(dose_once), _number(doses_daily)
    if times is None:
        times = float(slots) if slots else None
    if amount is not None:
        m = re.match(r"\s*(\d+(?:\.\d+)?)?\s*(정|캡슐|포|매|mL|ml|g(?![a-zA-Z]))(?:\s*/\s*(\S+))?", unit or "")
        if m is None or (m[3] and m[2] in ("mL", "ml", "g") and m[3] not in ("포", "팩", "스틱")):
            return None
        amount *= _number(m[1] or "1") or 1
        kind = _PER_UNIT.get(m[2], m[2])
    else:
        m = re.search(r"1회\s*(\d+(?:\.\d+)?)\s*(정|캡슐|포|매|mL|ml|g(?![a-zA-Z]))", memo or "")
        if m is None:
            return None
        amount, kind = _number(m[1]), _PER_UNIT.get(m[2], m[2])
    if not amount or not times or amount <= 0 or times <= 0:
        return None
    return Dose(amount, kind, times)


def daily_strengths(strengths: Iterable[Strength], dose: Dose) -> list[Strength]:
    """하루에 먹는 성분 양. 제품 양의 단위가 먹는 단위와 맞는 줄만 쓴다(맞는 것이 없으면 빈 목록).

    포장마다 같은 성분을 되풀이해 적은 제품('100mL 중', '20mL 중')은 먼저 나온 제품 양 하나만 쓴다.
    """
    chosen: tuple | None = None
    per = 0.0
    out: dict[str, Strength] = {}
    for s in strengths:
        if chosen is None:
            per = next((n for n, unit in s.pers if unit == dose.unit), 0.0)
            if not per:
                continue
            chosen = s.pers
        if s.pers != chosen or s.amount_mg is None:
            continue
        scale = dose.amount / per * dose.times
        as_mg = s.as_mg * scale if s.as_mg is not None else None
        old = out.get(s.name)  # 층마다 나눠 적은 정제(타이레놀8시간이알: 325 + 325)는 더한다
        if old:
            as_mg = old.as_mg + as_mg if old.as_mg is not None and as_mg is not None else None
        out[s.name] = replace(s, amount_mg=(old.amount_mg if old else 0.0) + s.amount_mg * scale, as_mg=as_mg)
    return list(out.values())


# ---------- 먹는 약·주사·바르는 약 ----------

_EXTERNAL = re.compile(
    r"점안|점이|점비|안연고|크림|연고|로션|패취|패치|플라스[타터]|카타플라스마|첩부|경피|스프레이|나잘|비액|분무|흡입|에어로솔"
    r"|좌제|좌약|질정|질좌|질용|관장|샴푸|가글|외용|라카|피부|%"
)


def route_of_product(name: str) -> str:
    """제품명으로 본 먹는 법: 'oral'·'injection'·'external'."""
    bare = _squash(re.sub(r"\([^)]*\)", "", name))
    if _EXTERNAL.search(bare):
        return "external"
    stem = re.split(r"\d", bare)[0]
    if re.search(r"주사|시린지|프리믹스|바이알|앰플", bare) or stem.endswith("주"):
        return "injection"
    return "external" if stem.endswith("겔") else "oral"


def _routes_of_form(form: str) -> set[str]:
    """DUR 제형 칸 → 먹는 법들. 비어 있으면 먹는 약 기준으로 본다."""
    routes = set()
    for token in (t.strip() for t in (form or "").split("/")):
        if not token:
            continue
        if "주사" in token:
            routes.add("injection")
        elif _EXTERNAL.search(token) or re.search(r"겔|질", token):
            routes.add("external")
        elif re.search(r"정|캡슐|고형|액제|시럽|산제|과립|경구|필름|내용", token):
            routes.add("oral")
        else:
            routes.add("external")
    return routes or {"oral"}


_SUSTAINED = re.compile(r"서방|이알|오알|엑스알|씨알|에스알|(?<![A-Za-z])(?:SR|ER|XR|CR|OR|XL)(?![A-Za-z])", re.I)


# ---------- 기준 ----------


@dataclass(frozen=True)
class Limit:
    """DUR 성분정보 한 줄. parts는 (성분 이름, 하루 최대 mg), days는 최대 투여일수 (둘 중 하나만 있다)."""

    ingredient: str
    codes: frozenset[str]
    size: int = 1  # 함께 든 성분 수 (복합제 기준이면 2 이상)
    form: str = ""
    parts: tuple[tuple[str, float], ...] = ()
    days: int = 0
    condition: str = ""  # '고령자'처럼 그 사람에게만 해당하는 기준


_PART = re.compile(
    r"^(?:\((?P<cond>[^)]*)\)\s*)?(?P<name>\D*?)\s*(?P<num>\d[\d,]*(?:\.\d+)?)\s*(?P<unit>마이크로그램|밀리그램|그램)$"
)


def parse_max_qty(text: str, ingredient: str) -> tuple[tuple[tuple[str, float], ...], str] | None:
    """'캅토프릴 100밀리그램/히드로클로로티아지드 50밀리그램' → ((이름, mg), …), 조건.

    '비고 참고'·'1주 …'·아이.유처럼 하루 mg으로 읽을 수 없으면 None (지어내지 않는다).
    """
    parts, condition = [], ""
    for piece in (text or "").split("/"):
        # '디클로페낙나트륨 100밀리그램 또는 디클로페낙칼륨 100밀리그램': 큰 쪽 하나
        choices = [_PART.match(p.strip()) for p in piece.split("또는")]
        if not all(choices):
            return None
        best = max(choices, key=lambda m: to_mg(m["num"], m["unit"]) or 0)
        mg = to_mg(best["num"], best["unit"])
        if not mg:
            return None
        condition = condition or (best["cond"] or "")
        parts.append((best["name"].strip() or ingredient, mg))
    return tuple(parts), condition


def _matches(s: Strength, limit: Limit) -> bool:
    return (bool(s.code) and s.code in limit.codes) or base_ingredient(s.name) == base_ingredient(limit.ingredient)


def _applies(limit: Limit, strengths: tuple[Strength, ...]) -> bool:
    """이 기준이 이 제품의 것인지: 단일제 기준은 단일제, 복합제 기준은 성분 구성이 같은 복합제."""
    names = {base_ingredient(s.name) for s in strengths}
    if len(names) != limit.size or not any(_matches(s, limit) for s in strengths):
        return False
    return limit.size == 1 or all(s.code in limit.codes for s in strengths)


def _best(limits: list[Limit], product: str) -> list[Limit]:
    """제품과 먹는 법이 같은 기준만. 조건 없는 기준이 있으면 그것만, 서방정인지가 같은 기준이 있으면 그것만 남긴다."""
    route = route_of_product(product)
    found = [x for x in limits if route in _routes_of_form(x.form)]
    found = [x for x in found if not x.condition] or found
    sustained = bool(_SUSTAINED.search(re.sub(r"\([^)]*\)", "", product)))
    return [x for x in found if bool(_SUSTAINED.search(x.form)) == sustained] or found


def _amount_as(s: Strength, name: str) -> tuple[float, bool]:
    """기준이 적은 이름(염·무수물)으로 본 양과, 똑같이 견줄 수 있는지."""

    def plain(x: str) -> str:
        return _squash(re.sub(r"\([^)]*\)", "", x))

    want, own = plain(name), plain(s.name)
    if own == want:
        return s.amount_mg or 0.0, True
    if s.as_mg is not None:
        as_name = plain(s.as_name)
        if as_name == want or (as_name.endswith("무수물") and re.sub(r"(삼|이|일|반)?수화물$", "", own) == want):
            return s.as_mg, True
    return min((x for x in (s.amount_mg, s.as_mg) if x is not None), default=0.0), False


# ---------- 복용 기간 ----------


@dataclass(frozen=True)
class MedUse:
    """내 약 한 건. key가 같으면 같은 제품. start가 None이면(날짜 없는 직접 등록) 늘 먹는 것으로 본다."""

    key: str
    name: str
    start: date | None = None
    days: int = 1
    dose: Dose | None = None
    strengths: tuple[Strength, ...] = ()

    @property
    def end(self) -> date | None:
        return self.start + timedelta(days=self.days - 1) if self.start else None

    def on(self, day: date) -> bool:
        return self.start is None or self.start <= day <= self.end

    def in_window(self, first: date, last: date) -> bool:
        return self.start is None or (self.start <= last and self.end >= first)


def arrange(uses: list[MedUse]) -> list[MedUse]:
    """같은 제품의 겹침 정리: 같은 날 받은 똑같은 약(가져오기·사진으로 두 번 등록)은 하나로,
    며칠 일찍 다시 받은 약은 앞 약 다음날부터 먹는 것으로 본다."""
    groups: dict[str, list[MedUse]] = {}
    for use in uses:
        groups.setdefault(use.key, []).append(use)
    out: list[MedUse] = []
    for group in groups.values():
        kept: dict[date | None, MedUse] = {}
        for use in group:
            old = kept.get(use.start)
            kept[use.start] = replace(old, days=max(old.days, use.days), dose=old.dose or use.dose) if old else use
        if None in kept:
            out.append(kept.pop(None))
        previous: MedUse | None = None
        for start in sorted(kept):
            use = kept[start]
            if previous and 0 < (previous.end - use.start).days + 1 <= EARLY_REFILL_DAYS:
                use = replace(use, start=previous.end + timedelta(days=1))
            out.append(use)
            previous = use
    return out


def same_day_groups(uses: list[MedUse], first: date, last: date) -> list[tuple[date, date, tuple[int, ...]]]:
    """같은 날 먹은 약 묶음들 (처음 날, 마지막 날, uses의 번호들)."""
    spans: dict[tuple[int, ...], list[date]] = {}
    day = first
    while day <= last:
        members = tuple(i for i, u in enumerate(uses) if u.on(day))
        if len(members) >= 2:
            spans.setdefault(members, []).append(day)
        day += timedelta(days=1)
    return [(days[0], days[-1], m) for m, days in spans.items()]


# ---------- 판정 ----------


@dataclass(frozen=True)
class DoseHit:
    ingredient: str
    total_mg: float
    limit_mg: float
    condition: str
    drugs: tuple[str, ...]
    first: date
    last: date


@dataclass(frozen=True)
class PeriodHit:
    ingredient: str
    days: int
    limit_days: int
    drugs: tuple[str, ...]
    first: date
    last: date


@dataclass
class DoseResult:
    hits: list[DoseHit] = field(default_factory=list)
    unsure: list[str] = field(default_factory=list)  # 염 이름이 달라 넘었는지 정할 수 없는 약
    covered: set[str] = field(default_factory=set)  # 견줄 기준이 있는 약의 key


def _verdict(total: float, limit: float, exact: bool) -> str:
    if total <= limit * 1.001:  # 소수 계산 오차
        return "ok"
    return "over" if exact or total > limit * _UNSURE_RATIO else "unsure"


def find_over_dose(uses: list[MedUse], limits: list[Limit], first: date, last: date) -> DoseResult:
    """하루에 먹은 양이 하루 최대 용량을 넘은 성분. 같은 성분이 든 약은 같은 날 먹은 것끼리 더한다."""
    result = DoseResult()
    daily = [daily_strengths(u.strengths, u.dose) if u.dose else [] for u in uses]
    singles: dict[str, list[Limit]] = {}
    for x in limits:
        if x.parts and x.size == 1:
            singles.setdefault(base_ingredient(x.ingredient), []).append(x)

    for rows in singles.values():
        members = []  # (약 번호, 그 약에 맞는 기준들)
        for i, use in enumerate(uses):
            if any(_matches(s, rows[0]) for s in use.strengths) and (best := _best(rows, use.name)):
                members.append((i, best))
                result.covered.add(use.key)
        if not members:
            continue
        worst, over_days = None, []
        day = first
        while day <= last:
            total, exact, names, options = 0.0, True, [], []
            for i, best in members:
                if not uses[i].on(day):
                    continue
                for s in daily[i]:
                    if not _matches(s, rows[0]):
                        continue
                    amount, same = _amount_as(s, best[0].parts[0][0])
                    total, exact = total + amount, exact and same
                    options += best
                    if uses[i].name not in names:
                        names.append(uses[i].name)
            if options:
                top = max(options, key=lambda x: x.parts[0][1])  # 제형마다 기준이 다르면 높은 쪽
                verdict = _verdict(total, top.parts[0][1], exact)
                if verdict == "over":
                    # 가장 많이 먹은 날들만 적는다 (날마다 양과 약이 달라 범위를 합치면 틀린 날이 섞임)
                    if worst is None or total > worst[0] + 1e-6:
                        worst, over_days = (total, top, tuple(names)), []
                    if total > worst[0] - 1e-6:
                        over_days.append(day)
                elif verdict == "unsure":
                    result.unsure += names
            day += timedelta(days=1)
        if worst:
            total, top, names = worst
            result.hits.append(
                DoseHit(top.ingredient, total, top.parts[0][1], top.condition, names, over_days[0], over_days[-1])
            )

    # 복합제는 그 제품만의 기준도 본다 (아세트아미노펜+트라마돌은 아세트아미노펜 2,600mg)
    combos = [x for x in limits if x.parts and x.size > 1]
    for i, use in enumerate(uses):
        rows = _best([x for x in combos if _applies(x, use.strengths)], use.name)
        if not rows or not use.in_window(first, last):
            continue
        result.covered.add(use.key)
        for s in daily[i]:
            key = base_ingredient(s.name)
            caps = [(mg, name, x) for x in rows for name, mg in x.parts if base_ingredient(name) == key]
            if not caps:
                continue
            cap, name, row = max(caps, key=lambda c: c[0])
            amount, same = _amount_as(s, name)
            verdict = _verdict(amount, cap, same)
            if verdict == "unsure":
                result.unsure.append(use.name)
            elif verdict == "over" and not any(
                base_ingredient(h.ingredient) == key and use.name in h.drugs for h in result.hits
            ):
                begin, end = max(use.start or first, first), min(use.end or last, last)
                result.hits.append(DoseHit(key, amount, cap, row.condition, (use.name,), begin, end))
    result.unsure = list(dict.fromkeys(result.unsure))
    return result


def find_long_use(uses: list[MedUse], limits: list[Limit], first: date, last: date) -> tuple[list[PeriodHit], set[str]]:
    """같은 성분을 쉬지 않고 이어 먹는 날이 최대 투여기간보다 긴 것 (first~last에 걸친 것만), 기준이 있는 약의 key.

    처방받은 마지막 날까지 센다. 날짜 없는 직접 등록은 며칠 먹었는지 몰라 판정하지 않는다.
    """
    groups: dict[str, list[tuple[MedUse, int]]] = {}
    covered: set[str] = set()
    for use in uses:
        rows: dict[str, list[Limit]] = {}
        for x in limits:
            if x.days and _applies(x, use.strengths):
                rows.setdefault(x.ingredient, []).append(x)
        for ingredient, found in rows.items():
            best = _best(found, use.name)
            if not best:
                continue
            covered.add(use.key)
            if use.start:
                groups.setdefault(ingredient, []).append((use, max(x.days for x in best)))
    hits = []
    for ingredient, members in groups.items():
        members.sort(key=lambda m: m[0].start)
        runs: list[list[tuple[MedUse, int]]] = []
        end: date | None = None
        for use, cap in members:
            if end is None or use.start > end + timedelta(days=1):
                runs.append([])
                end = use.end
            runs[-1].append((use, cap))
            end = max(end, use.end)
        for run in runs:
            begin, until, cap = run[0][0].start, max(u.end for u, _ in run), max(c for _, c in run)
            days = (until - begin).days + 1
            if days > cap and begin <= last and until >= first:
                names = tuple(dict.fromkeys(u.name for u, _ in run))
                hits.append(PeriodHit(ingredient, days, cap, names, begin, until))
    return hits, covered

"""DUR 판정 (F08 병용금기, F09 효능군 중복) + 같은 성분 중복.

실제 판정은 식약처 DUR 결과(find_taboo_hits·find_group_duplicates), 규칙 목록(find_contraindications·
find_efficacy_duplicates)은 mock 예시 데이터용(테스트)이다.

판정은 이 파일의 순수 함수가 맡는다. AI는 판정 결과를 설명하는 문장만 만든다.
FastAPI·DB·Pydantic에 의존하지 않는다 (나중에 Rust로 옮기기 쉽게).
"""

import re
from dataclasses import dataclass
from itertools import combinations
from typing import Literal

RuleType = Literal["병용금기", "효능군중복"]


@dataclass(frozen=True)
class InteractionRule:
    """interaction_rules 테이블 한 줄. 효능군중복 규칙은 ingredient_a에 효능군 이름을 넣는다."""

    rule_type: RuleType
    ingredient_a: str
    ingredient_b: str
    description: str
    source: str


@dataclass(frozen=True)
class MedItem:
    """판정 대상 약 하나."""

    name: str
    ingredients: tuple[str, ...]
    efficacy_group: str | None = None


@dataclass(frozen=True)
class ContraindicationHit:
    item_a: str
    item_b: str
    ingredient_a: str
    ingredient_b: str
    description: str
    source: str


@dataclass(frozen=True)
class DuplicateHit:
    efficacy_group: str
    item_names: tuple[str, ...]
    description: str
    source: str


def find_contraindications(items: list[MedItem], rules: list[InteractionRule]) -> list[ContraindicationHit]:
    """약 두 개씩 짝지어 병용금기 성분 쌍이 있는지 찾는다 (순서 무관)."""
    contra_rules = [r for r in rules if r.rule_type == "병용금기"]
    hits: list[ContraindicationHit] = []
    for a, b in combinations(items, 2):
        for rule in contra_rules:
            pair = {rule.ingredient_a, rule.ingredient_b}
            for ing_a in a.ingredients:
                for ing_b in b.ingredients:
                    if {ing_a, ing_b} == pair:
                        hits.append(
                            ContraindicationHit(a.name, b.name, ing_a, ing_b, rule.description, rule.source)
                        )
    return hits


def find_efficacy_duplicates(items: list[MedItem], rules: list[InteractionRule]) -> list[DuplicateHit]:
    """같은 효능군 약이 2개 이상이면 중복으로 본다. 설명은 해당 효능군 규칙에서 가져온다."""
    group_rules = {r.ingredient_a: r for r in rules if r.rule_type == "효능군중복"}
    groups: dict[str, list[str]] = {}
    for item in items:
        # 같은 약이 두 번 들어와도 하나로 센다 (같은 약 둘을 중복으로 보지 않게)
        if item.efficacy_group and item.name not in groups.setdefault(item.efficacy_group, []):
            groups[item.efficacy_group].append(item.name)

    hits: list[DuplicateHit] = []
    for group, names in groups.items():
        if len(names) < 2:
            continue
        rule = group_rules.get(group)
        description = rule.description if rule else "같은 효능군의 약이 함께 있습니다."
        source = rule.source if rule else "rules"
        hits.append(DuplicateHit(group, tuple(names), description, source))
    return hits


# ---------- 실제 DUR (식약처) 결과로 판정 ----------

DUR_TABOO_SOURCE = "식약처 DUR 병용금기"
DUR_DUPLICATE_SOURCE = "식약처 DUR 효능군중복"
DUR_DUPLICATE_NOTE = "같은 효능군의 약이에요. 함께 먹으면 같은 작용이 겹쳐 지나치게 많이 먹게 될 수 있어요."


def _squash(text: str) -> str:
    return "".join((text or "").split())


def taboo_matches(taboo: dict, name: str, ingredients: tuple[str, ...] | list[str]) -> bool:
    """DUR 병용금기 한 줄(상대 성분·제품)이 이 약(이름·성분)과 같은지.

    염 이름 차이는 포함 관계로 본다 ('와파린' ⊂ '와파린나트륨'). 성분이 비어 있으면 제품명으로만 본다.
    """
    ingredient = _squash(taboo.get("ingredient", ""))
    names = [_squash(x) for x in (name, *ingredients)]
    if ingredient and any(len(n) >= 2 and (n in ingredient or ingredient in n) for n in names):
        return True
    products = {_squash(p) for p in taboo.get("products") or []}
    return _squash(name) in products


def find_taboo_hits(items: list[MedItem], taboos: list[list[dict] | None]) -> list[ContraindicationHit]:
    """약 두 개씩 짝지어 DUR 병용금기를 찾는다. taboos[i]는 items[i]의 병용금기(상대 성분별, 조회 못 했으면 None).

    한쪽 약의 금기 목록에 다른 약이 있으면 경고 (짝마다 한 번). 성분 이름은 DUR이 적은 그대로 쓴다.
    """
    hits: list[ContraindicationHit] = []
    for i, j in combinations(range(len(items)), 2):
        a, b = items[i], items[j]
        hit = None
        for taboo in taboos[i] or []:
            if taboo_matches(taboo, b.name, b.ingredients):
                own = a.ingredients[0] if a.ingredients else a.name
                hit = ContraindicationHit(a.name, b.name, own, taboo.get("ingredient", ""), _reason(taboo), DUR_TABOO_SOURCE)
                break
        if hit is None:
            for taboo in taboos[j] or []:
                if taboo_matches(taboo, a.name, a.ingredients):
                    own = b.ingredients[0] if b.ingredients else b.name
                    hit = ContraindicationHit(a.name, b.name, taboo.get("ingredient", ""), own, _reason(taboo), DUR_TABOO_SOURCE)
                    break
        if hit:
            hits.append(hit)
    return hits


def _reason(taboo: dict) -> str:
    reason = (taboo.get("reason") or "").strip()
    return f"함께 먹으면 안 되는 조합(병용금기)이에요. 사유: {reason}" if reason else "함께 먹으면 안 되는 조합(병용금기)이에요."


def find_group_duplicates(items: list[MedItem], groups: list[list[str] | None]) -> list[DuplicateHit]:
    """DUR 효능군중복: 같은 효능군(groups[i]는 items[i]의 효능군 이름들)에 든 약이 2개 이상이면 중복."""
    members: dict[str, list[str]] = {}
    for item, names in zip(items, groups):
        for group in dict.fromkeys(names or []):
            if item.name not in members.setdefault(group, []):
                members[group].append(item.name)
    return [
        DuplicateHit(group, tuple(names), DUR_DUPLICATE_NOTE, DUR_DUPLICATE_SOURCE)
        for group, names in members.items()
        if len(names) >= 2
    ]


# ---------- 같은 성분 중복 (DUR 결과와 상관없이 성분으로 판정) ----------

SAME_INGREDIENT_SOURCE = "성분 비교 (우리 약 데이터·식약처 DUR 품목정보)"
SAME_INGREDIENT_NOTE = (
    "같은 성분이 든 약이에요. 함께 먹으면 그 성분을 생각보다 많이 먹게 될 수 있어요. "
    "같이 먹어야 하는지 의사나 약사에게 꼭 확인하세요."
)

# 성분 이름 끝의 염·수화물 표기 (긴 것부터 뗀다). '나프록센나트륨' → '나프록센', '카페인무수물' → '카페인'
_SALT_SUFFIXES = tuple(
    sorted(
        (
            "브롬화수소산염", "타르타르산염", "푸마르산염", "시트르산염", "글루콘산염", "살리실산염",
            "말레산염", "베실산염", "메실산염", "토실산염", "숙신산염", "아세트산염", "주석산염", "구연산염",
            "염산염", "황산염", "질산염", "인산염", "락트산염", "젖산염",
            "나트륨", "칼륨", "칼슘", "마그네슘",
            "삼수화물", "이수화물", "일수화물", "반수화물", "수화물", "무수물",
        ),
        key=len,
        reverse=True,
    )
)


def base_ingredient(name: str) -> str:
    """성분 이름을 비교용 기본 이름으로: 띄어쓰기·괄호 속('(미분화)')·끝의 염·수화물 표기를 뗀다.

    '리바록사반(미분화)' → '리바록사반', '세티리진염산염' → '세티리진', '카페인무수물' → '카페인'.
    떼고 나서 2글자보다 짧아지면 떼지 않는다 ('나트륨' 자체가 성분인 경우 등).
    """
    text = re.sub(r"\([^)]*\)|\[[^\]]*\]", "", _squash(name))
    changed = True
    while changed:
        changed = False
        for suffix in _SALT_SUFFIXES:
            if text.endswith(suffix) and len(text) - len(suffix) >= 2:
                text = text[: -len(suffix)]
                changed = True
                break
    return text


@dataclass(frozen=True)
class SameIngredientHit:
    ingredient: str
    item_names: tuple[str, ...]
    description: str
    source: str


def find_same_ingredients(items: list[MedItem]) -> list[SameIngredientHit]:
    """같은 성분(기본 이름이 같음)이 든 약이 2개 이상이면 중복. 복합제도 성분마다 본다 (게보린 + 타이레놀 → 아세트아미노펜).

    성분을 모르는 약(ingredients가 빔)은 비교하지 않는다. 같은 약 이름은 한 번만 센다.
    """
    members: dict[str, list[str]] = {}
    shown: dict[str, str] = {}
    for item in items:
        for ingredient in item.ingredients:
            key = base_ingredient(ingredient)
            if len(key) < 2:
                continue
            shown.setdefault(key, key)
            names = members.setdefault(key, [])
            if item.name not in names:
                names.append(item.name)
    return [
        SameIngredientHit(shown[key], tuple(names), SAME_INGREDIENT_NOTE, SAME_INGREDIENT_SOURCE)
        for key, names in members.items()
        if len(names) >= 2
    ]


def ingredients_from_name(product_name: str) -> tuple[str, ...]:
    """제품명 괄호 속 성분: '자렐토정15밀리그램(리바록사반)' → ('리바록사반',). 수출명·영어 괄호는 뺀다.

    성분 칸이 비어 있고 DUR로도 못 얻었을 때만 쓴다 (단일 성분 약만 괄호에 성분을 적는 경우가 많다).
    """
    found = []
    for inner in re.findall(r"\(([^()]*)\)", product_name or ""):
        inner = inner.strip()
        if not inner or "수출명" in inner or not re.search(r"[가-힣]", inner) or re.search(r"\d", inner):
            continue
        found.extend(p.strip() for p in re.split(r"[,·/]", inner) if p.strip())
    return tuple(dict.fromkeys(found))

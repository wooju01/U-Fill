"""DUR 규칙 엔진 자리 (F08 병용금기, F09 효능군 중복).

판정은 이 파일의 순수 함수가 맡는다. AI는 판정 결과를 설명하는 문장만 만든다.
FastAPI·DB·Pydantic에 의존하지 않는다 (나중에 Rust로 옮기기 쉽게).
"""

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
        if item.efficacy_group:
            groups.setdefault(item.efficacy_group, []).append(item.name)

    hits: list[DuplicateHit] = []
    for group, names in groups.items():
        if len(names) < 2:
            continue
        rule = group_rules.get(group)
        description = rule.description if rule else "같은 효능군의 약이 함께 있습니다."
        source = rule.source if rule else "rules"
        hits.append(DuplicateHit(group, tuple(names), description, source))
    return hits

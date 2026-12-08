"""섭취량 합산 규칙 자리.

성분별 하루 섭취량을 합산하고 기준치와 비교한다. 기준치는 공식 출처 확인 후 채운다.
FastAPI·DB에 의존하지 않는 순수 함수만 둔다.
"""

from dataclasses import dataclass


@dataclass(frozen=True)
class IntakeItem:
    ingredient: str
    amount_mg: float  # 1회 섭취량(mg)
    times_per_day: int


@dataclass(frozen=True)
class LimitExceeded:
    ingredient: str
    total_mg: float
    limit_mg: float


# 성분별 1일 기준치(mg). 아직 비워 둔다 — 공식 출처로만 채운다.
DAILY_LIMITS_MG: dict[str, float] = {}


def sum_daily_intake(items: list[IntakeItem]) -> dict[str, float]:
    """성분별 하루 총 섭취량(mg)을 합산한다."""
    totals: dict[str, float] = {}
    for item in items:
        totals[item.ingredient] = totals.get(item.ingredient, 0.0) + item.amount_mg * item.times_per_day
    return totals


def check_limits(totals: dict[str, float], limits: dict[str, float] = DAILY_LIMITS_MG) -> list[LimitExceeded]:
    """기준치를 넘는 성분만 돌려준다. 기준치가 없는 성분은 판정하지 않는다."""
    return [
        LimitExceeded(ing, total, limits[ing])
        for ing, total in totals.items()
        if ing in limits and total > limits[ing]
    ]

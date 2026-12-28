"""약국이 지금 열려 있는지 판정·거리 계산 (F13). 시각은 'HHMM', 자정을 넘기면 '2500' 또는 닫는 시각이 여는 시각보다 작다."""

from datetime import datetime, timedelta, timezone
from math import asin, cos, radians, sin, sqrt
from typing import Literal

KST = timezone(timedelta(hours=9))  # 우리나라는 서머타임이 없다
_DAY = 24 * 60

# open 영업 중 / before 영업 전 / closed 영업 끝 / unknown 운영 시간을 모름(전화 확인)
OpenStatus = Literal["open", "before", "closed", "unknown"]


def _minutes(hhmm: str) -> int | None:
    if len(hhmm) != 4 or not hhmm.isdigit():
        return None
    return int(hhmm[:2]) * 60 + int(hhmm[2:])


def open_status(open_time: str, close_time: str, now: datetime) -> OpenStatus:
    """오늘의 운영 시간과 지금 시각(KST)으로 판정한다."""
    start, end = _minutes(open_time), _minutes(close_time)
    if start is None or end is None or start == end:
        return "unknown"
    if end < start:
        end += _DAY
    current = now.hour * 60 + now.minute
    if start <= current < end:
        return "open"
    if current >= end:
        return "closed"
    # 새벽인데 자정을 넘겨 여는 약국: 어제 시간표를 모르므로 '영업 전'이라고 단정하지 않는다
    return "unknown" if current < end - _DAY else "before"


def distance_m(lat1: float, lng1: float, lat2: float, lng2: float) -> int:
    """두 좌표의 직선거리(m)."""
    p1, p2 = radians(lat1), radians(lat2)
    h = sin((p2 - p1) / 2) ** 2 + cos(p1) * cos(p2) * sin(radians(lng2 - lng1) / 2) ** 2
    return round(2 * 6_371_000 * asin(sqrt(h)))

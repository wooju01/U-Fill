"""F13 약국/병원 찾기. 약국·병원 중 무엇인지는 finder가 정한다."""

from dataclasses import asdict
from datetime import datetime

from app.core.exceptions import NotFoundError
from app.providers.pharmacy.base import Area, Pharmacy, PharmacyFinder
from app.rules.pharmacy_hours import distance_m, open_status
from app.schemas.pharmacies import PharmaciesResponse, PharmacyDetailResponse, PharmacyItem

# 한 번에 찾는 약국(또는 병원) 수 (가까운 순서). 시내에서는 100곳이 1km 안에서 끝나서(실측: 서울시청 820m) 넉넉히 둔다
NEARBY_LIMIT = 300
# 병원은 훨씬 촘촘하다 (실측: 강남역 300곳이 306m에서 끝나고, 1km 안에 799곳)
HOSPITAL_LIMIT = 1000


def _today_hours(p: Pharmacy, now: datetime) -> tuple[str, str]:
    """오늘 (여는, 닫는) 시각. 요일별 시간이 있으면 오늘 요일로 고른다 (공휴일 시간은 공휴일 목록이 없어 쓰지 않음)."""
    if not p.hours:
        return p.open_time, p.close_time
    today = next((h for h in p.hours if h.day == now.isoweekday()), None)
    return (today.open_time, today.close_time) if today else ("", "")


def _item(p: Pharmacy, lat: float, lng: float, now: datetime) -> PharmacyItem:
    open_time, close_time = _today_hours(p, now)
    fields = {k: v for k, v in asdict(p).items() if k != "hours"}
    return PharmacyItem(
        **{**fields, "open_time": open_time, "close_time": close_time},
        distance_m=distance_m(lat, lng, p.lat, p.lng),
        status=open_status(open_time, close_time, now),
    )


def find_nearby(
    finder: PharmacyFinder, lat: float, lng: float, now: datetime, limit: int = NEARBY_LIMIT, areas: list[Area] | None = None
) -> PharmaciesResponse:
    """가까운 곳을 거리 순서로. 거리는 실제 위치에서 다시 잰다(조회는 약 100m 단위로 줄인 좌표로 하므로).

    areas(위치 둘레의 시·군·구)가 있으면 그 지역 전체에서 고른다 — 문 닫은 곳까지 나온다.
    없으면 위치 조회 API를 쓰는데, 이 API는 조회하는 순간 문을 연 곳만 준다(open_only).
    """
    found = finder.nearby(lat, lng, limit, areas)
    items = [_item(p, lat, lng, now) for p in found.items]
    return PharmaciesResponse(
        items=sorted(items, key=lambda i: i.distance_m),
        is_sample=found.is_sample,
        truncated=len(items) >= limit,
        open_only=found.open_only,
    )


def get_detail(finder: PharmacyFinder, pharmacy_id: str) -> PharmacyDetailResponse:
    found = finder.detail(pharmacy_id)
    if found.item is None:
        raise NotFoundError("약국·병원 정보를 찾을 수 없습니다.")
    return PharmacyDetailResponse(**asdict(found.item), is_sample=found.is_sample)

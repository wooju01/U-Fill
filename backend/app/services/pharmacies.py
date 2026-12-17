"""F13 병원/약국 찾기. 약국·병원 중 무엇인지는 finder가 정한다."""

from dataclasses import asdict
from datetime import datetime

from app.core.exceptions import NotFoundError
from app.providers.pharmacy.base import PharmacyFinder
from app.rules.pharmacy_hours import distance_m, open_status
from app.schemas.pharmacies import PharmaciesResponse, PharmacyDetailResponse, PharmacyItem

# 한 번에 찾는 약국(또는 병원) 수 (가까운 순서). 시내에서는 100곳이 1km 안에서 끝나서(실측: 서울시청 820m) 넉넉히 둔다
NEARBY_LIMIT = 300
# 병원은 훨씬 촘촘하다 (실측: 강남역 300곳이 306m에서 끝나고, 1km 안에 799곳)
HOSPITAL_LIMIT = 1000


def find_nearby(finder: PharmacyFinder, lat: float, lng: float, now: datetime, limit: int = NEARBY_LIMIT) -> PharmaciesResponse:
    """가까운 곳을 거리 순서로. 거리는 실제 위치에서 다시 잰다(조회는 약 100m 단위로 줄인 좌표로 하므로)."""
    found = finder.nearby(lat, lng, limit)
    items = [
        PharmacyItem(
            **asdict(p),
            distance_m=distance_m(lat, lng, p.lat, p.lng),
            status=open_status(p.open_time, p.close_time, now),
        )
        for p in found.items
    ]
    return PharmaciesResponse(
        items=sorted(items, key=lambda i: i.distance_m),
        is_sample=found.is_sample,
        truncated=len(items) >= limit,
    )


def get_detail(finder: PharmacyFinder, pharmacy_id: str) -> PharmacyDetailResponse:
    found = finder.detail(pharmacy_id)
    if found.item is None:
        raise NotFoundError("약국·병원 정보를 찾을 수 없습니다.")
    return PharmacyDetailResponse(**asdict(found.item), is_sample=found.is_sample)

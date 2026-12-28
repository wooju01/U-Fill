"""F13 약국/병원 찾기 — 병원 (약국과 같은 서비스, MCP 도구만 다름)."""

from datetime import datetime

from fastapi import APIRouter, Depends, Path

from app.dependencies import hospital_finder_dep
from app.providers.pharmacy.base import PharmacyFinder
from app.rules.pharmacy_hours import KST
from app.schemas.pharmacies import NearbyRequest, PharmaciesResponse, PharmacyDetailResponse
from app.services import pharmacies as service

router = APIRouter(prefix="/api/v1/hospitals", tags=["F13 약국/병원 찾기"])


# 내 위치가 주소(접속 로그)에 남지 않게 GET 대신 POST 본문으로 받는다
@router.post("/nearby", response_model=PharmaciesResponse)
def nearby(body: NearbyRequest, finder: PharmacyFinder = Depends(hospital_finder_dep)) -> PharmaciesResponse:
    return service.find_nearby(finder, body.lat, body.lng, datetime.now(KST), service.HOSPITAL_LIMIT, areas=body.area_list())


@router.get("/{hospital_id}", response_model=PharmacyDetailResponse)
def detail(
    hospital_id: str = Path(pattern=r"^[A-Z0-9]{4,12}$"), finder: PharmacyFinder = Depends(hospital_finder_dep)
) -> PharmacyDetailResponse:
    return service.get_detail(finder, hospital_id)

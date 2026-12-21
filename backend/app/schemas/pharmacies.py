"""F13 약국/병원 찾기 모델 (약국과 병원이 같은 모양을 쓴다)."""

from typing import Literal

from pydantic import BaseModel, Field

from app.schemas.common import ApiResponse


class NearbyArea(BaseModel):
    sido: str = Field(min_length=2, max_length=20)  # 시·도 (예: 경기도)
    sigungu: str = Field(default="", max_length=20)  # 시·군·구 (예: 화성시·강남구). 세종처럼 없으면 빈 글자


class NearbyRequest(BaseModel):
    # 우리나라 범위 밖 좌표는 받지 않는다
    lat: float = Field(ge=32, le=39.5)
    lng: float = Field(ge=124, le=132.5)
    # 위치 둘레의 시·군·구 (화면이 카카오로 찾음). 있으면 그 지역 전체에서 찾아 문 닫은 곳도 나온다
    areas: list[NearbyArea] = Field(default=[], max_length=12)

    def area_list(self) -> list[tuple[str, str]]:
        return [(a.sido.strip(), a.sigungu.strip()) for a in self.areas]


class PharmacyItem(BaseModel):
    id: str
    name: str
    address: str
    tel: str
    lat: float
    lng: float
    distance_m: int
    open_time: str  # 오늘 운영 시간 HHMM, 모르면 빈 글자
    close_time: str
    status: Literal["open", "before", "closed", "unknown"]
    kind_name: str = ""  # 병원 종류 (의원·종합병원 등), 약국은 빈 글자


class PharmaciesResponse(ApiResponse):
    items: list[PharmacyItem]
    is_sample: bool  # true면 실제 약국이 아닌 예시
    truncated: bool  # true면 찾는 수를 다 채워 더 먼 약국은 빠졌을 수 있음
    open_only: bool = False  # true면 지금 문을 연 곳만 들어 있음 (지역을 몰라 위치 조회 API를 썼을 때)


class PharmacyDayHours(BaseModel):
    day: int  # 1=월 … 7=일, 8=공휴일
    open_time: str
    close_time: str


class PharmacyDetailResponse(ApiResponse):
    id: str
    name: str
    address: str
    tel: str
    hours: list[PharmacyDayHours]
    departments: list[str] = []  # 진료과목 (병원만)
    is_sample: bool

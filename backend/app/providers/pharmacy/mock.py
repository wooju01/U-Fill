"""예시 약국·병원 데이터. 찾는 위치 둘레에 '(예시)' 약국·병원을 놓는다 (실제가 아님)."""

from app.providers.pharmacy.base import Area, DayHours, Pharmacy, PharmacyDetail, PharmacySource, PlaceKind

ID_PREFIX = "MOCK"
_HOSPITAL_PREFIX = "MOCKH"  # 약국 예시와 번호가 겹치지 않게

# (이름, 위도 차이, 경도 차이, 평일, 토, 일) — 시간은 (여는, 닫는) 시각, 모르면 None
_WEEK = ("0900", "1900")
_SAMPLES = [
    ("(예시) 가까운약국", 0.0012, 0.0010, _WEEK, ("0900", "1500"), None),
    ("(예시) 햇살약국", -0.0018, 0.0021, ("0830", "2000"), ("0900", "1700"), None),
    ("(예시) 이십사시약국", 0.0031, -0.0024, ("0000", "2400"), ("0000", "2400"), ("0000", "2400")),
    ("(예시) 심야약국", -0.0040, -0.0035, ("1000", "2500"), ("1000", "2500"), ("1400", "2500")),
    ("(예시) 시장약국", 0.0065, 0.0058, _WEEK, ("0900", "1300"), None),
    ("(예시) 주말약국", -0.0090, 0.0075, ("1000", "2100"), ("1000", "2100"), ("1000", "1800")),
    ("(예시) 시간미정약국", 0.0130, -0.0110, None, None, None),
]

_HOSPITALS = [
    ("(예시) 가까운의원", -0.0010, -0.0016, ("0900", "1800"), ("0900", "1300"), None),
    ("(예시) 튼튼정형외과의원", 0.0024, -0.0009, ("0930", "1900"), ("0930", "1400"), None),
    ("(예시) 하얀치과의원", -0.0031, 0.0028, ("1000", "1830"), None, None),
    ("(예시) 종합병원", 0.0052, 0.0071, ("0830", "1730"), ("0830", "1230"), None),
    ("(예시) 달밤소아과의원", -0.0085, -0.0062, _WEEK, ("0900", "2100"), ("1000", "1800")),
]
# 위 병원의 (종류, 진료과목)
_HOSPITAL_INFO = [
    ("의원", ["내과", "가정의학과"]),
    ("의원", ["정형외과", "재활의학과"]),
    ("치과의원", ["치과"]),
    ("종합병원", ["내과", "외과", "신경과", "안과"]),
    ("의원", ["소아청소년과"]),
]


def _hours(week, sat, sun) -> list[DayHours]:
    days = [(d, week) for d in range(1, 6)] + [(6, sat), (7, sun)]
    return [DayHours(d, *h) for d, h in days if h]


class MockPharmacySource(PharmacySource):
    def __init__(self, weekday: int, kind: PlaceKind = "pharmacy") -> None:
        self._weekday = weekday  # 오늘 요일 1=월 … 7=일
        hospital = kind == "hospital"
        self._prefix = _HOSPITAL_PREFIX if hospital else ID_PREFIX
        self._samples = _HOSPITALS if hospital else _SAMPLES
        self._info = _HOSPITAL_INFO if hospital else [("", [])] * len(_SAMPLES)

    def nearby(self, lat: float, lng: float, limit: int) -> list[Pharmacy]:
        result = []
        for i, (name, dlat, dlng, *hours) in enumerate(self._samples, 1):
            today = next((h for h in _hours(*hours) if h.day == self._weekday), None)
            result.append(
                Pharmacy(
                    id=f"{self._prefix}{i:04d}", name=name, address="예시 주소", tel="",
                    lat=round(lat + dlat, 6), lng=round(lng + dlng, 6),
                    open_time=today.open_time if today else "", close_time=today.close_time if today else "",
                    kind_name=self._info[i - 1][0],
                )
            )
        return result[:limit]

    def in_area(self, area: Area) -> list[Pharmacy]:
        # 예시는 지역을 모르므로 비워 둔다 (finder가 예시면 위치 둘레 예시로 대신한다)
        return []

    def detail(self, pharmacy_id: str) -> PharmacyDetail | None:
        number = pharmacy_id.removeprefix(self._prefix)
        if not number.isdigit() or not 1 <= int(number) <= len(self._samples):
            return None
        name, _, _, *hours = self._samples[int(number) - 1]
        return PharmacyDetail(
            id=pharmacy_id, name=name, address="예시 주소", tel="", hours=_hours(*hours),
            departments=self._info[int(number) - 1][1],
        )

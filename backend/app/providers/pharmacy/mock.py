"""예시 약국 데이터. 찾는 위치 둘레에 '(예시)' 약국을 놓는다 (실제 약국이 아님)."""

from app.providers.pharmacy.base import DayHours, Pharmacy, PharmacyDetail, PharmacySource

ID_PREFIX = "MOCK"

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


def _hours(week, sat, sun) -> list[DayHours]:
    days = [(d, week) for d in range(1, 6)] + [(6, sat), (7, sun)]
    return [DayHours(d, *h) for d, h in days if h]


class MockPharmacySource(PharmacySource):
    def __init__(self, weekday: int) -> None:
        self._weekday = weekday  # 오늘 요일 1=월 … 7=일

    def nearby(self, lat: float, lng: float, limit: int) -> list[Pharmacy]:
        result = []
        for i, (name, dlat, dlng, *hours) in enumerate(_SAMPLES, 1):
            today = next((h for h in _hours(*hours) if h.day == self._weekday), None)
            result.append(
                Pharmacy(
                    id=f"{ID_PREFIX}{i:04d}", name=name, address="예시 주소", tel="",
                    lat=round(lat + dlat, 6), lng=round(lng + dlng, 6),
                    open_time=today.open_time if today else "", close_time=today.close_time if today else "",
                )
            )
        return result[:limit]

    def detail(self, pharmacy_id: str) -> PharmacyDetail | None:
        number = pharmacy_id.removeprefix(ID_PREFIX)
        if not number.isdigit() or not 1 <= int(number) <= len(_SAMPLES):
            return None
        name, _, _, *hours = _SAMPLES[int(number) - 1]
        return PharmacyDetail(id=pharmacy_id, name=name, address="예시 주소", tel="", hours=_hours(*hours))

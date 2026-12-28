"""국립중앙의료원 전국 약국 정보 조회(공공데이터포털 15000576)·전국 병·의원 찾기(15000736) 서비스 (XML).

- 위치정보 조회 getParmacyLcinfoInqire: 좌표에서 가까운 약국 + 오늘 하루의 운영 시간
  주의: 조회하는 순간 문을 연 곳만 준다 (실측 2026-12-21 09:06: 병점역 둘레 약국 300·병원 1,000곳이 모두 영업 중, 9시 전에는 9시에 여는 곳이 빠짐)
- 목록정보 조회 getParmacyListInfoInqire: 시·도(Q0)·시·군(Q1) 안의 모든 약국 + 좌표 + 요일별 운영 시간 (문 닫은 곳 포함)
- 기본정보 조회 getParmacyBassInfoInqire: 약국 한 곳의 요일별 운영 시간 (dutyTime1s/1c=월 … 7=일, 8=공휴일)
병원은 같은 모양의 getHsptlMdcncLcinfoInqire·getHsptlMdcncListInfoInqire·getHsptlBassInfoInqire이고, 병원 종류(dutyDivName)와 진료과목(dgidIdName)이 더 있다.
('Parmacy'는 오타가 아니라 실제 API 이름이다)
"""

import xml.etree.ElementTree as ET

import httpx

from app.core.exceptions import AppError
from app.providers.pharmacy.base import (
    PLACE_NAMES,
    Area,
    DayHours,
    Pharmacy,
    PharmacyDetail,
    PharmacyKeyNotReady,
    PharmacySource,
    PlaceKind,
)

# 활용신청이 안 됐거나(20·30) 기간이 끝난(31) 키
_KEY_CODES = {"20", "30", "31"}
_QUOTA_CODES = {"22", "23"}

# 종류마다 (주변 조회, 지역 목록 조회, 한 곳 조회) 이름
_OPERATIONS: dict[PlaceKind, tuple[str, str, str]] = {
    "pharmacy": ("getParmacyLcinfoInqire", "getParmacyListInfoInqire", "getParmacyBassInfoInqire"),
    "hospital": ("getHsptlMdcncLcinfoInqire", "getHsptlMdcncListInfoInqire", "getHsptlBassInfoInqire"),
}
# 지역 목록은 한 번에 많이 받는다 (실측: 서울 강남구 병원 3,097곳이 한 번에 1.6초·2.9MB)
AREA_PAGE_ROWS = 5000
_AREA_MAX_PAGES = 4


def _api_error(message: str, code: str = "PHARMACY_API_ERROR", status: int = 502) -> AppError:
    return AppError(code, message, status)


def parse_items(xml_text: str, name: str = "약국") -> list[dict[str, str]]:
    """응답 XML → item 목록. 정상(00)이 아니면 예외."""
    try:
        root = ET.fromstring(xml_text)
    except ET.ParseError:
        raise _api_error(f"{name} 정보 서버가 알 수 없는 응답을 보냈어요.") from None
    # 서비스 오류는 resultCode, 포털 게이트웨이 오류는 returnReasonCode로 온다
    code = (root.findtext(".//returnReasonCode") or root.findtext(".//resultCode") or "").strip()
    if code in _KEY_CODES:
        raise PharmacyKeyNotReady(code)
    if code in _QUOTA_CODES:
        raise _api_error(f"{name} 정보를 조회할 수 있는 횟수를 넘었어요. 나중에 다시 시도해 주세요.", "PHARMACY_QUOTA", 503)
    if code != "00":
        raise _api_error(f"{name} 정보 조회에 실패했어요. (코드 {code or '없음'})")
    return [{c.tag: (c.text or "").strip() for c in item} for item in root.iter("item")]


def _hhmm(value: str) -> str:
    """'900' → '0900'. 시각이 아니면 빈 글자."""
    value = value.strip()
    if not value.isdigit() or not 3 <= len(value) <= 4:
        return ""
    value = value.zfill(4)
    return value if int(value[2:]) < 60 else ""


def to_pharmacy(row: dict[str, str]) -> Pharmacy | None:
    """위치정보 item → Pharmacy. 번호·이름·좌표가 없으면 버린다."""
    try:
        lat, lng = float(row["latitude"]), float(row["longitude"])
    except (KeyError, ValueError):
        return None
    if not row.get("hpid") or not row.get("dutyName"):
        return None
    return Pharmacy(
        id=row["hpid"], name=row["dutyName"], address=row.get("dutyAddr", ""), tel=row.get("dutyTel1", ""),
        lat=lat, lng=lng, open_time=_hhmm(row.get("startTime", "")), close_time=_hhmm(row.get("endTime", "")),
        kind_name=row.get("dutyDivName", "") if row.get("dutyDivName") != "약국" else "",
    )


def _week_hours(row: dict[str, str]) -> list[DayHours]:
    """여는·닫는 시각이 둘 다 있는 요일만 남긴다."""
    hours = []
    for day in range(1, 9):
        start, end = _hhmm(row.get(f"dutyTime{day}s", "")), _hhmm(row.get(f"dutyTime{day}c", ""))
        if start and end:
            hours.append(DayHours(day, start, end))
    return hours


def to_area_place(row: dict[str, str]) -> Pharmacy | None:
    """목록정보 item → Pharmacy (요일별 운영 시간 포함). 번호·이름·좌표가 없으면 버린다."""
    try:
        lat, lng = float(row["wgs84Lat"]), float(row["wgs84Lon"])
    except (KeyError, ValueError):
        return None
    if not row.get("hpid") or not row.get("dutyName"):
        return None
    return Pharmacy(
        id=row["hpid"], name=row["dutyName"], address=row.get("dutyAddr", ""), tel=row.get("dutyTel1", ""),
        lat=lat, lng=lng, kind_name=row.get("dutyDivNam", "") if row.get("dutyDivNam") != "약국" else "",
        hours=_week_hours(row),
    )


def to_detail(row: dict[str, str]) -> PharmacyDetail:
    """기본정보 item → PharmacyDetail."""
    return PharmacyDetail(
        id=row.get("hpid", ""), name=row.get("dutyName", ""), address=row.get("dutyAddr", ""),
        tel=row.get("dutyTel1", ""), hours=_week_hours(row),
        departments=[d.strip() for d in row.get("dgidIdName", "").split(",") if d.strip()],
    )


class NmcPharmacySource(PharmacySource):
    def __init__(
        self, base_url: str, api_key: str, timeout: float, transport: httpx.BaseTransport | None = None, kind: PlaceKind = "pharmacy"
    ) -> None:
        self._nearby_op, self._area_op, self._detail_op = _OPERATIONS[kind]
        self._name = PLACE_NAMES[kind]
        self._base_url = base_url.rstrip("/")
        self._api_key = api_key
        self._timeout = timeout
        self._transport = transport  # 테스트용 가짜 응답

    def _get(self, operation: str, params: dict) -> list[dict[str, str]]:
        name = self._name
        if not self._api_key:
            raise PharmacyKeyNotReady("키 없음")
        # 요청 주소에 키가 들어가므로 httpx 예외(주소 포함)를 잇지 않는다
        try:
            with httpx.Client(timeout=self._timeout, transport=self._transport) as client:
                res = client.get(f"{self._base_url}/{operation}", params={"serviceKey": self._api_key, "pageNo": 1, **params})
        except httpx.TimeoutException:
            raise _api_error(f"{name} 정보 서버가 늦어지고 있어요. 잠시 뒤 다시 시도해 주세요.", "PHARMACY_API_TIMEOUT", 504) from None
        except httpx.HTTPError as e:
            raise _api_error(f"{name} 정보 서버에 연결하지 못했어요. ({type(e).__name__})") from None
        if res.status_code in (401, 403):
            raise PharmacyKeyNotReady(str(res.status_code))
        if res.status_code == 429:
            raise _api_error(f"{name} 정보 조회가 너무 많아요. 나중에 다시 시도해 주세요.", "PHARMACY_QUOTA", 503)
        if res.status_code != 200:
            raise _api_error(f"{name} 정보 조회에 실패했어요. (HTTP {res.status_code})")
        return parse_items(res.text, name)

    def nearby(self, lat: float, lng: float, limit: int) -> list[Pharmacy]:
        rows = self._get(self._nearby_op, {"WGS84_LON": lng, "WGS84_LAT": lat, "numOfRows": limit})
        return [p for p in map(to_pharmacy, rows) if p]

    def in_area(self, area: Area) -> list[Pharmacy]:
        sido, sigungu = area
        params = {"Q0": sido, "numOfRows": AREA_PAGE_ROWS}
        if sigungu:
            params["Q1"] = sigungu
        rows: list[dict[str, str]] = []
        for page in range(1, _AREA_MAX_PAGES + 1):
            got = self._get(self._area_op, {**params, "pageNo": page})
            rows += got
            if len(got) < AREA_PAGE_ROWS:
                break
        return [p for p in map(to_area_place, rows) if p]

    def detail(self, pharmacy_id: str) -> PharmacyDetail | None:
        rows = self._get(self._detail_op, {"HPID": pharmacy_id, "numOfRows": 1})
        return to_detail(rows[0]) if rows else None

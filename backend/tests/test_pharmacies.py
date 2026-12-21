"""F13 약국/병원 찾기: MCP 서버·클라이언트(메모리), 국립중앙의료원 응답 읽기(가짜 응답), 영업 중 판정."""

from datetime import datetime

import httpx
import pytest

from app.core.exceptions import AppError
from app.mcp_servers.pharmacy import create_server
from app.providers.pharmacy.mcp_client import McpPharmacyFinder, PharmacyCache
from app.providers.pharmacy.mock import MockPharmacySource
from app.providers.pharmacy.nmc import NmcPharmacySource
from app.rules.pharmacy_hours import KST, distance_m, open_status
from tests.conftest import assert_error, assert_ok

SEOUL = {"lat": 37.5665, "lng": 126.978}


def _xml(items: str, code: str = "00") -> str:
    return f"<response><header><resultCode>{code}</resultCode></header><body><items>{items}</items></body></response>"


NEARBY_XML = _xml(
    "<item><distance>0.29</distance><dutyAddr>서울특별시 강남구</dutyAddr><dutyName>희망약국</dutyName>"
    "<dutyTel1>02-000-0000</dutyTel1><endTime>1930</endTime><hpid>A0031802</hpid>"
    "<latitude>37.4858</latitude><longitude>127.0836</longitude><startTime>0830</startTime></item>"
    "<item><dutyName>좌표없는약국</dutyName><hpid>A1</hpid></item>"
)
DETAIL_XML = _xml(
    "<item><dutyName>희망약국</dutyName><hpid>A0031802</hpid><dutyTime1s>0900</dutyTime1s><dutyTime1c>2100</dutyTime1c>"
    "<dutyTime7s>1000</dutyTime7s></item>"
)
NOT_REGISTERED = "<OpenAPI_ServiceResponse><cmmMsgHeader><returnReasonCode>30</returnReasonCode></cmmMsgHeader></OpenAPI_ServiceResponse>"


def _finder(handler, key="k", kind="pharmacy"):
    """실제 자료 자리에 가짜 HTTP 응답을 넣은 MCP 서버 + 클라이언트."""
    source = NmcPharmacySource("https://x/api", key, 5, transport=httpx.MockTransport(handler), kind=kind)
    return McpPharmacyFinder(create_server({kind: (source, MockPharmacySource(1, kind))}), 10, kind=kind, area_cache=PharmacyCache())


def test_nearby_api_returns_sorted_samples(client, auth_headers):
    body = assert_ok(client.post("/api/v1/pharmacies/nearby", json=SEOUL, headers=auth_headers))
    assert body["is_sample"] is True
    assert all(i["name"].startswith("(예시)") for i in body["items"])
    distances = [i["distance_m"] for i in body["items"]]
    assert distances == sorted(distances) and distances[0] < 300


def test_detail_api(client, auth_headers):
    body = assert_ok(client.get("/api/v1/pharmacies/MOCK0001", headers=auth_headers))
    assert [h["day"] for h in body["hours"]] == [1, 2, 3, 4, 5, 6]
    assert_error(client.get("/api/v1/pharmacies/MOCK9999", headers=auth_headers), 404, "NOT_FOUND")


def test_api_rejects_bad_input_and_anonymous(client, auth_headers):
    res = client.post("/api/v1/pharmacies/nearby", json={"lat": 0, "lng": 0}, headers=auth_headers)
    assert_error(res, 422, "VALIDATION_ERROR")
    assert client.post("/api/v1/pharmacies/nearby", json=SEOUL).status_code == 401


def test_real_source_through_mcp_rounds_location_and_caches():
    calls = []

    def handler(request):
        calls.append(request.url)
        return httpx.Response(200, text=NEARBY_XML)

    finder = _finder(handler)
    result = finder.nearby(37.485912, 127.083312, 10)
    assert not result.is_sample
    assert [(p.id, p.name, p.open_time, p.close_time) for p in result.items] == [("A0031802", "희망약국", "0830", "1930")]
    assert calls[0].path.endswith("/getParmacyLcinfoInqire")
    assert calls[0].params["WGS84_LAT"] == "37.486" and calls[0].params["WGS84_LON"] == "127.083"
    finder.nearby(37.4861, 127.0831, 10)  # 줄인 좌표가 같으면 다시 부르지 않는다
    assert len(calls) == 1


def test_detail_keeps_only_days_with_both_times():
    item = _finder(lambda r: httpx.Response(200, text=DETAIL_XML)).detail("A0031802").item
    assert [(h.day, h.open_time, h.close_time) for h in item.hours] == [(1, "0900", "2100")]


def test_hospital_api(client, auth_headers):
    body = assert_ok(client.post("/api/v1/hospitals/nearby", json=SEOUL, headers=auth_headers))
    assert body["is_sample"] is True and body["items"][0]["kind_name"] == "의원"
    # 화면이 약국과 병원을 한 목록에 섞으므로 번호가 겹치면 안 된다
    pharmacies = assert_ok(client.post("/api/v1/pharmacies/nearby", json=SEOUL, headers=auth_headers))
    assert not {i["id"] for i in body["items"]} & {i["id"] for i in pharmacies["items"]}
    detail = assert_ok(client.get(f"/api/v1/hospitals/{body['items'][0]['id']}", headers=auth_headers))
    assert detail["departments"] == ["내과", "가정의학과"] and detail["hours"]
    assert_error(client.get("/api/v1/hospitals/MOCKH9999", headers=auth_headers), 404, "NOT_FOUND")
    assert client.post("/api/v1/hospitals/nearby", json=SEOUL).status_code == 401


def test_hospital_source_reads_kind_and_departments():
    paths = []

    def handler(request):
        paths.append(request.url.path.rsplit("/", 1)[-1])
        if len(paths) == 1:
            return httpx.Response(200, text=NEARBY_XML.replace("<hpid>A0031802", "<dutyDivName>의원</dutyDivName><hpid>A0031802"))
        return httpx.Response(200, text=DETAIL_XML.replace("<hpid>", "<dgidIdName>내과, 소아청소년과</dgidIdName><hpid>"))

    finder = _finder(handler, kind="hospital")
    assert finder.nearby(37.5, 127.0, 10).items[0].kind_name == "의원"
    assert finder.detail("A0031802").item.departments == ["내과", "소아청소년과"]
    assert paths == ["getHsptlMdcncLcinfoInqire", "getHsptlBassInfoInqire"]


@pytest.mark.parametrize(
    "finder",
    [
        _finder(lambda r: httpx.Response(403, text=NOT_REGISTERED)),
        _finder(lambda r: httpx.Response(200, text=NOT_REGISTERED)),
        _finder(lambda r: 1 / 0, key=""),
    ],
    ids=["403", "코드 30", "키 없음"],
)
def test_key_not_ready_falls_back_to_samples(finder):
    result = finder.nearby(37.5, 127.0, 10)
    assert result.is_sample and result.items


def test_failure_is_error_not_sample():
    # 조회 실패를 예시 약국이나 '약국 없음'으로 숨기지 않는다
    def timeout(request):
        raise httpx.ReadTimeout("늦음", request=request)

    with pytest.raises(AppError) as e:
        _finder(timeout).nearby(37.5, 127.0, 10)
    assert e.value.code == "PHARMACY_API_TIMEOUT"
    with pytest.raises(AppError) as e:
        _finder(lambda r: httpx.Response(200, text=_xml("", "22"))).nearby(37.5, 127.0, 10)
    assert e.value.code == "PHARMACY_QUOTA"


@pytest.mark.parametrize(
    "start,end,clock,expected",
    [
        ("0900", "1900", "0859", "before"),
        ("0900", "1900", "0900", "open"),
        ("0900", "1900", "1900", "closed"),
        ("0000", "2400", "0300", "open"),
        ("1000", "2500", "2330", "open"),
        ("1800", "0200", "2330", "open"),
        ("1000", "2500", "0030", "unknown"),  # 어제 시간표를 몰라 단정하지 않음
        ("1000", "2500", "0500", "before"),
        ("", "", "1200", "unknown"),
    ],
)
def test_open_status(start, end, clock, expected):
    now = datetime(2026, 12, 16, int(clock[:2]), int(clock[2:]), tzinfo=KST)
    assert open_status(start, end, now) == expected


def test_distance():
    # 서울시청 ↔ 강남역 약 9km
    assert 8_000 < distance_m(37.5665, 126.978, 37.4979, 127.0276) < 10_000


# 시·군·구 목록: 문 닫은 곳도 오고, 요일별 시간이 있다 (dutyTime1=월)
AREA_XML = _xml(
    "<item><dutyName>가까운약국</dutyName><hpid>B1</hpid><wgs84Lat>37.2070</wgs84Lat><wgs84Lon>127.0335</wgs84Lon>"
    "<dutyTime1s>0900</dutyTime1s><dutyTime1c>1000</dutyTime1c></item>"
    "<item><dutyName>먼약국</dutyName><hpid>B2</hpid><wgs84Lat>37.2300</wgs84Lat><wgs84Lon>127.0500</wgs84Lon>"
    "<dutyTime1s>0800</dutyTime1s><dutyTime1c>2200</dutyTime1c></item>"
)
AREA_XML_2 = _xml(
    "<item><dutyName>가까운약국</dutyName><hpid>B1</hpid><wgs84Lat>37.2070</wgs84Lat><wgs84Lon>127.0335</wgs84Lon></item>"
    "<item><dutyName>옆동네약국</dutyName><hpid>C1</hpid><wgs84Lat>37.2080</wgs84Lat><wgs84Lon>127.0340</wgs84Lon></item>"
)


def test_area_lists_include_closed_places_and_are_cached():
    calls = []

    def handler(request):
        calls.append(request.url)
        return httpx.Response(200, text=AREA_XML if request.url.params["Q1"] == "화성시" else AREA_XML_2)

    from app.services import pharmacies as service

    finder = _finder(handler)
    areas = [("경기도", "화성시"), ("경기도", "오산시")]
    monday_noon = datetime(2026, 12, 21, 12, 0, tzinfo=KST)
    body = service.find_nearby(finder, 37.2066, 127.0333, monday_noon, limit=2, areas=areas)
    assert {c.path.rsplit("/", 1)[1] for c in calls} == {"getParmacyListInfoInqire"}
    assert {c.params["Q1"] for c in calls} == {"화성시", "오산시"} and calls[0].params["Q0"] == "경기도"
    # 두 지역에 같은 약국(B1)은 하나만, 가까운 2곳만
    assert [(i.id, i.status, i.open_time) for i in body.items] == [("B1", "closed", "0900"), ("C1", "unknown", "")]
    assert body.open_only is False and body.truncated is True
    service.find_nearby(finder, 37.21, 127.04, monday_noon, areas=areas)  # 지역 목록은 기억해 둔다
    assert len(calls) == 2


def test_no_areas_uses_location_api_which_has_open_places_only():
    finder = _finder(lambda r: httpx.Response(200, text=NEARBY_XML))
    assert finder.nearby(37.48, 127.08, 10).open_only is True
    assert finder.nearby(37.48, 127.08, 10, [("서울특별시", "강남구")]).open_only is False


def test_areas_without_key_fall_back_to_samples_near_location():
    result = _finder(lambda r: httpx.Response(200, text=NOT_REGISTERED)).nearby(37.5, 127.0, 10, [("서울특별시", "중구")])
    assert result.is_sample and result.items and result.open_only is False


def test_nearby_api_accepts_areas(client, auth_headers):
    body = {**SEOUL, "areas": [{"sido": "서울특별시", "sigungu": "중구"}]}
    assert assert_ok(client.post("/api/v1/hospitals/nearby", json=body, headers=auth_headers))["is_sample"] is True
    too_many = {**SEOUL, "areas": [{"sido": "서울특별시", "sigungu": f"{i}구"} for i in range(13)]}
    assert_error(client.post("/api/v1/pharmacies/nearby", json=too_many, headers=auth_headers), 422, "VALIDATION_ERROR")

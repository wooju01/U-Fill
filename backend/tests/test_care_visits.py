"""GET/POST /api/v1/medications/visits — 진찰 기록 조회·직접 등록."""

from app.main import app
from app.repositories.consents import InMemoryConsentFormsRepository
from app.dependencies import users_repo_dep
from app.repositories.users import InMemoryUsersRepository
from tests.conftest import assert_error, assert_ok
from tests.test_medications import _auth_headers

import pytest


@pytest.fixture
def isolated_visits(client):
    """이 파일의 테스트는 분리된 사용자 저장소를 쓴다."""
    repo = InMemoryUsersRepository()
    app.dependency_overrides[users_repo_dep] = lambda: repo
    yield client
    app.dependency_overrides.pop(users_repo_dep, None)


# 지금 동의서 버전 (새 버전이 생겨도 테스트를 고치지 않게 씨앗에서 읽음)
CONSENT = InMemoryConsentFormsRepository().get("health_info").version

VISIT = {
    "visit_date": "2026-07-25",
    "institution": "하늘병원",
    "department": "재활의학과",
    "visit_type": "외래",
    "disease_code": "M722",
    "disease_name": "발바닥근막섬유종증",
    "visit_days": "1",
    "total_cost": "39,790",
    "benefit_amount": "23,890",
    "self_cost": "15,900",
}


def test_list_visits_empty(isolated_visits):
    """가져온 기록이 없으면 빈 목록을 돌려준다."""
    headers = _auth_headers(isolated_visits, "visit-empty")
    body = assert_ok(isolated_visits.get("/api/v1/medications/visits", headers=headers))
    assert body["items"] == []


def test_list_visits_after_import(isolated_visits):
    """가져오기로 저장한 진찰 기록이 조회된다. 남의 기록은 안 보인다."""
    headers = _auth_headers(isolated_visits, "visit-one")
    assert_ok(
        isolated_visits.post(
            "/api/v1/medications/import-pdf",
            json={"consent_version": CONSENT, "doses": [], "visits": [VISIT]},
            headers=headers,
        ),
        201,
    )
    body = assert_ok(isolated_visits.get("/api/v1/medications/visits", headers=headers))
    mine = [v for v in body["items"] if v["disease_name"] == "발바닥근막섬유종증"]
    assert len(mine) == 1
    assert mine[0]["institution"] == "하늘병원"

    other = _auth_headers(isolated_visits, "visit-other")
    body = assert_ok(isolated_visits.get("/api/v1/medications/visits", headers=other))
    assert all(v["disease_name"] != "발바닥근막섬유종증" for v in body["items"])


def test_add_visit(isolated_visits):
    """진찰 1건을 직접 등록하면 조회된다. 남의 기록은 안 보인다."""
    headers = _auth_headers(isolated_visits, "visit-add")
    created = assert_ok(
        isolated_visits.post(
            "/api/v1/medications/visits",
            json={
                "visit_date": "20330102",
                "institution": "직접병원",
                "department": "내과",
                "visit_type": "외래",
                "disease_code": "J00",
                "disease_name": "직접감기",
                "visit_days": "1",
            },
            headers=headers,
        ),
        201,
    )
    assert created["item"]["institution"] == "직접병원"
    assert created["item"]["visit_date"] == "20330102"
    assert created["item"]["row_hash"]

    body = assert_ok(isolated_visits.get("/api/v1/medications/visits", headers=headers))
    assert "직접감기" in [v["disease_name"] for v in body["items"]]

    other = _auth_headers(isolated_visits, "visit-add-other")
    body = assert_ok(isolated_visits.get("/api/v1/medications/visits", headers=other))
    assert "직접감기" not in [v["disease_name"] for v in body["items"]]


def test_add_visit_requires_all(isolated_visits):
    """날짜·병원·상병 중 하나라도 비면 422다."""
    headers = _auth_headers(isolated_visits, "visit-add-empty")
    assert_error(
        isolated_visits.post("/api/v1/medications/visits", json={}, headers=headers),
        422,
        "INVALID_REQUEST",
    )
    assert_error(
        isolated_visits.post(
            "/api/v1/medications/visits",
            json={"visit_date": "20330102", "institution": "직접병원"},
            headers=headers,
        ),
        422,
        "INVALID_REQUEST",
    )


def _add_visit(isolated_visits, headers):
    return assert_ok(
        isolated_visits.post(
            "/api/v1/medications/visits",
            json={
                "visit_date": "20330103",
                "institution": "고치기병원",
                "department": "내과",
                "visit_type": "외래",
                "disease_code": "J00",
                "disease_name": "고치기감기",
                "visit_days": "1",
            },
            headers=headers,
        ),
        201,
    )["item"]


def test_update_visit(isolated_visits):
    """진찰 1건을 고치면 바뀐 대로 돌아온다. 남의 기록은 404다."""
    headers = _auth_headers(isolated_visits, "visit-edit")
    visit = _add_visit(isolated_visits, headers)
    body = assert_ok(
        isolated_visits.put(
            f"/api/v1/medications/visits/{visit['id']}",
            json={
                "visit_date": "20330103",
                "institution": "바뀐병원",
                "department": "내과",
                "visit_type": "입원",
                "disease_code": "J01",
                "disease_name": "바뀐감기",
                "visit_days": "2",
            },
            headers=headers,
        )
    )
    assert body["item"]["institution"] == "바뀐병원"
    assert body["item"]["disease_name"] == "바뀐감기"
    assert body["item"]["visit_type"] == "입원"

    other = _auth_headers(isolated_visits, "visit-edit-other")
    assert_error(
        isolated_visits.put(
            f"/api/v1/medications/visits/{visit['id']}",
            json={
                "visit_date": "20330103",
                "institution": "남의병원",
                "disease_name": "남의감기",
            },
            headers=other,
        ),
        404,
        "NOT_FOUND",
    )


def test_delete_visit(isolated_visits):
    """진찰 1건을 지우면 목록에서 사라진다. 남의 기록은 404다."""
    headers = _auth_headers(isolated_visits, "visit-del")
    visit = _add_visit(isolated_visits, headers)
    body = assert_ok(isolated_visits.delete(f"/api/v1/medications/visits/{visit['id']}", headers=headers))
    assert body["deleted_id"] == visit["id"]
    listed = assert_ok(isolated_visits.get("/api/v1/medications/visits", headers=headers))
    assert all(v["id"] != visit["id"] for v in listed["items"])

    other = _auth_headers(isolated_visits, "visit-del-other")
    visit2 = _add_visit(isolated_visits, other)
    assert_error(
        isolated_visits.delete(f"/api/v1/medications/visits/{visit2['id']}", headers=headers),
        404,
        "NOT_FOUND",
    )

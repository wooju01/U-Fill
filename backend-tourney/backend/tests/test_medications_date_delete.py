"""DELETE /api/v1/medications/by-date/{day} — 일자 단위 삭제."""

from app.main import app
from app.dependencies import users_repo_dep
from app.repositories.users import InMemoryUsersRepository
from app.repositories.consents import InMemoryConsentFormsRepository
from app.services.consents import HEALTH_INFO_KEY

CURRENT_CONSENT_VERSION = InMemoryConsentFormsRepository().get(HEALTH_INFO_KEY).version
from tests.conftest import assert_ok, assert_error
from tests.test_medications import _auth_headers

import pytest


@pytest.fixture
def isolated_date(client):
    """이 파일의 테스트는 분리된 사용자 저장소를 쓴다."""
    repo = InMemoryUsersRepository()
    app.dependency_overrides[users_repo_dep] = lambda: repo
    yield client
    app.dependency_overrides.pop(users_repo_dep, None)


# 다른 테스트 파일과 공유하는 인메모리 저장소를 쓰므로 날짜·이름은 이 파일 전용으로 둔다
DAY = "20330101"
OTHER_DAY = "20330102"

MED = {
    "drug_id": None,
    "product_name": "일자약A",
    "time_slots": ["아침"],
    "memo": None,
    "dispense_date": DAY,
    "days_total": "30",
}

VISIT = {
    "visit_date": "2033-01-01",
    "institution": "날짜병원",
    "department": "재활의학과",
    "visit_type": "외래",
    "disease_code": "M722",
    "disease_name": "일자삭제테스트증후군",
    "visit_days": "1",
    "total_cost": "39,790",
    "benefit_amount": "23,890",
    "self_cost": "15,900",
}


def _seed(isolated_date, headers):
    isolated_date.post("/api/v1/medications", json=MED, headers=headers)
    isolated_date.post("/api/v1/medications", json={**MED, "product_name": "일자약B"}, headers=headers)
    isolated_date.post(
        "/api/v1/medications", json={**MED, "product_name": "일자약C", "dispense_date": OTHER_DAY}, headers=headers
    )
    assert_ok(
        isolated_date.put(f"/api/v1/medications/date-memos/{DAY}", json={"text": "이날 메모"}, headers=headers)
    )
    assert_ok(
        isolated_date.post(
            "/api/v1/medications/import-pdf",
            json={"consent_version": CURRENT_CONSENT_VERSION, "doses": [], "visits": [VISIT]},
            headers=headers,
        ),
        201,
    )


def _cleanup(isolated_date, headers):
    assert_ok(isolated_date.delete(f"/api/v1/medications/by-date/{DAY}", headers=headers))
    assert_ok(isolated_date.delete(f"/api/v1/medications/by-date/{OTHER_DAY}", headers=headers))


def _names(items, key):
    return [i[key] for i in items]


def test_delete_by_date(isolated_date):
    """그날 약·진찰·메모가 지워지고 다른 날 자료는 남는다."""
    headers = _auth_headers(isolated_date, "date-one")
    _seed(isolated_date, headers)

    body = assert_ok(isolated_date.delete(f"/api/v1/medications/by-date/{DAY}", headers=headers))
    assert body["deleted_meds"] == 2
    assert body["deleted_visits"] == 1
    assert body["deleted_memo"] is True

    meds = assert_ok(isolated_date.get("/api/v1/medications", headers=headers))
    assert "일자약A" not in _names(meds["items"], "product_name")
    assert "일자약B" not in _names(meds["items"], "product_name")
    assert "일자약C" in _names(meds["items"], "product_name")
    visits = assert_ok(isolated_date.get("/api/v1/medications/visits", headers=headers))
    assert "일자삭제테스트증후군" not in _names(visits["items"], "disease_name")
    memos = assert_ok(isolated_date.get("/api/v1/medications/date-memos", headers=headers))
    assert DAY not in _names(memos["items"], "memo_date")

    _cleanup(isolated_date, headers)


def test_delete_by_date_isolation(isolated_date):
    """남의 날짜 자료는 건드리지 않고, 날짜 형식이 틀리면 422다."""
    headers = _auth_headers(isolated_date, "date-mine")
    other = _auth_headers(isolated_date, "date-other")
    _seed(isolated_date, other)

    body = assert_ok(isolated_date.delete(f"/api/v1/medications/by-date/{DAY}", headers=headers))
    assert body["deleted_meds"] == 0
    assert body["deleted_visits"] == 0
    assert body["deleted_memo"] is False

    meds = assert_ok(isolated_date.get("/api/v1/medications", headers=other))
    assert "일자약A" in _names(meds["items"], "product_name")

    assert_error(isolated_date.delete("/api/v1/medications/by-date/2026-13-99", headers=headers), 422, "INVALID_REQUEST")
    assert_error(isolated_date.delete("/api/v1/medications/by-date/abc", headers=headers), 422, "INVALID_REQUEST")

    _cleanup(isolated_date, other)

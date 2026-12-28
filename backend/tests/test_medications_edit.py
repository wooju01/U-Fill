"""PUT/DELETE /api/v1/medications/{id} — 약 한 건 수정·삭제."""

from app.main import app
from app.dependencies import users_repo_dep
from app.repositories.users import InMemoryUsersRepository
from tests.conftest import assert_ok, assert_error
from tests.test_medications import _auth_headers

import pytest


@pytest.fixture
def isolated_edit(client):
    """이 파일의 테스트는 분리된 사용자 저장소를 쓴다."""
    repo = InMemoryUsersRepository()
    app.dependency_overrides[users_repo_dep] = lambda: repo
    yield client
    app.dependency_overrides.pop(users_repo_dep, None)


def _add(headers, isolated_edit, **over):
    body = {
        "drug_id": None,
        "product_name": "감기약",
        "time_slots": ["아침"],
        "memo": None,
        "dispense_date": "20261101",
        "days_total": "30",
    }
    body.update(over)
    res = assert_ok(
        isolated_edit.post("/api/v1/medications", json=body, headers=headers), 201
    )
    return res["item"]


def test_update_medication(isolated_edit):
    """이름·시간대·메모를 고치면 바뀐 대로 돌아온다."""
    headers = _auth_headers(isolated_edit, "edit-one")
    med = _add(headers, isolated_edit)
    body = assert_ok(
        isolated_edit.put(
            f"/api/v1/medications/{med['id']}",
            json={
                "drug_id": None,
                "product_name": "바뀐감기약",
                "time_slots": ["아침", "저녁"],
                "memo": "식후",
                "dispense_date": "20261201",
                "days_total": "14",
            },
            headers=headers,
        )
    )
    assert body["item"]["product_name"] == "바뀐감기약"
    assert body["item"]["time_slots"] == ["아침", "저녁"]
    assert body["item"]["memo"] == "식후"
    assert body["item"]["dispense_date"] == "20261201"
    assert body["item"]["days_total"] == "14"
    listed = assert_ok(isolated_edit.get("/api/v1/medications", headers=headers))
    mine = [m for m in listed["items"] if m["id"] == med["id"]]
    assert len(mine) == 1 and mine[0]["product_name"] == "바뀐감기약"


def test_update_other_user_medication_404(isolated_edit):
    """남의 약은 없는 것으로 나온다 (수정·삭제 모두)."""
    mine = _auth_headers(isolated_edit, "edit-mine")
    other = _auth_headers(isolated_edit, "edit-other")
    med = _add(mine, isolated_edit)
    assert_error(
        isolated_edit.put(
            f"/api/v1/medications/{med['id']}",
            json={
                "drug_id": None,
                "product_name": "남의약",
                "time_slots": ["아침"],
                "memo": None,
                "dispense_date": "",
                "days_total": "",
            },
            headers=other,
        ),
        404,
        "NOT_FOUND",
    )
    assert_error(
        isolated_edit.delete(f"/api/v1/medications/{med['id']}", headers=other), 404, "NOT_FOUND"
    )
    # 내 약은 그대로 있다
    listed = assert_ok(isolated_edit.get("/api/v1/medications", headers=mine))
    assert any(m["id"] == med["id"] for m in listed["items"])


def test_delete_medication(isolated_edit):
    """지우면 목록에서 빠지고, 두 번 지우면 404다."""
    headers = _auth_headers(isolated_edit, "edit-del")
    med = _add(headers, isolated_edit)
    body = assert_ok(isolated_edit.delete(f"/api/v1/medications/{med['id']}", headers=headers))
    assert body["deleted_id"] == med["id"]
    listed = assert_ok(isolated_edit.get("/api/v1/medications", headers=headers))
    assert all(m["id"] != med["id"] for m in listed["items"])
    assert_error(
        isolated_edit.delete(f"/api/v1/medications/{med['id']}", headers=headers), 404, "NOT_FOUND"
    )


def test_update_empty_slots_422(isolated_edit):
    """시간대를 다 풀면 422다 (등록과 같은 규칙)."""
    headers = _auth_headers(isolated_edit, "edit-422")
    med = _add(headers, isolated_edit)
    assert_error(
        isolated_edit.put(
            f"/api/v1/medications/{med['id']}",
            json={
                "drug_id": None,
                "product_name": "감기약",
                "time_slots": [],
                "memo": None,
                "dispense_date": "",
                "days_total": "",
            },
            headers=headers,
        ),
        422,
        "VALIDATION_ERROR",
    )

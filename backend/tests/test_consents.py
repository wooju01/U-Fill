"""민감정보 동의서: 전문 보기·동의 여부·동의하기 (GET/POST /api/v1/consents/{key})."""

import pytest

from app.dependencies import care_visits_repo_dep, consents_repo_dep, medications_repo_dep, users_repo_dep
from app.main import app
from app.repositories.care_visits import InMemoryCareVisitsRepository
from app.repositories.consents import InMemoryConsentsRepository
from app.repositories.medications import InMemoryMedicationsRepository
from app.repositories.users import InMemoryUsersRepository
from app.repositories.consents import InMemoryConsentFormsRepository
from app.services.consents import HEALTH_INFO_KEY
from tests.conftest import assert_error, assert_ok

URL = f"/api/v1/consents/{HEALTH_INFO_KEY}"


@pytest.fixture
def isolated(client):
    users, consents = InMemoryUsersRepository(), InMemoryConsentsRepository()
    app.dependency_overrides[users_repo_dep] = lambda: users
    app.dependency_overrides[consents_repo_dep] = lambda: consents
    yield client
    app.dependency_overrides.pop(users_repo_dep, None)
    app.dependency_overrides.pop(consents_repo_dep, None)


def _headers(c, login_id):
    assert_ok(c.post("/api/v1/auth/signup", json={"login_id": login_id, "password": "hongpass-2026"}), 201)
    body = assert_ok(c.post("/api/v1/auth/login", json={"login_id": login_id, "password": "hongpass-2026"}))
    return {"Authorization": f"Bearer {body['access_token']}"}


def test_health_info_consent_covers_pdf_and_envelope_and_is_per_user(isolated):
    me, other = _headers(isolated, "consent1"), _headers(isolated, "consent2")
    body = assert_ok(isolated.get(URL, headers=me))
    # 하나의 동의서가 심평원 가져오기와 약 봉투 사진을 함께 다룬다
    assert body["agreed"] is False and body["version"] == InMemoryConsentFormsRepository().get(HEALTH_INFO_KEY).version
    assert "심평원" in body["text"] and "약 봉투 사진" in body["text"]

    assert assert_ok(isolated.post(URL, json={"version": body["version"]}, headers=me))["agreed"] is True
    assert assert_ok(isolated.get(URL, headers=me))["agreed"] is True
    # 두 번 동의해도 그대로, 다른 사용자는 아직 동의 전
    assert assert_ok(isolated.post(URL, json={"version": body["version"]}, headers=me))["agreed"] is True
    assert assert_ok(isolated.get(URL, headers=other))["agreed"] is False


def test_consent_form_splits_intro_text_and_caution(isolated):
    me = _headers(isolated, "consent4")
    body = assert_ok(isolated.get(URL, headers=me))
    # 화면 구성: intro는 크게 띄우는 요약, text는 접는 본문, 주의점은 따로(빨간 강조)
    assert "계속 유효" in body["intro"] and "철회하기 전까지" in body["intro"]
    assert "1. 수집·이용 목적" in body["text"] and "4. 보유·이용 기간" in body["text"]
    # 5번(동의 거부 및 철회)은 전문 본문에도 있고 주의점에도 따로 둔다
    assert "5. 동의 거부 및 철회" in body["text"]
    assert body["caution_key"] == "동의 거부 및 철회" and "철회할 수 있습니다" in body["caution_text"]


def test_old_version_and_unknown_consent_are_rejected(isolated):
    me = _headers(isolated, "consent3")
    assert_error(isolated.post(URL, json={"version": "2026-12-10"}, headers=me), 422, "INVALID_REQUEST")
    assert assert_ok(isolated.get(URL, headers=me))["agreed"] is False
    assert_error(isolated.get("/api/v1/consents/nope", headers=me), 404, "NOT_FOUND")


def test_withdraw_consent_deletes_meds_and_visits(client):
    users = InMemoryUsersRepository()
    consents = InMemoryConsentsRepository()
    meds = InMemoryMedicationsRepository()
    visits = InMemoryCareVisitsRepository()
    app.dependency_overrides[users_repo_dep] = lambda: users
    app.dependency_overrides[consents_repo_dep] = lambda: consents
    app.dependency_overrides[medications_repo_dep] = lambda: meds
    app.dependency_overrides[care_visits_repo_dep] = lambda: visits
    try:
        assert_ok(client.post("/api/v1/auth/signup", json={"login_id": "consent-wd", "password": "hongpass-2026"}), 201)
        body = assert_ok(client.post("/api/v1/auth/login", json={"login_id": "consent-wd", "password": "hongpass-2026"}))
        headers = {"Authorization": f"Bearer {body['access_token']}"}
        version = assert_ok(client.get(URL, headers=headers))["version"]
        assert_ok(client.post(URL, json={"version": version}, headers=headers))
        assert_ok(client.post("/api/v1/medications", json={"drug_id": 4, "time_slots": ["점심"]}, headers=headers), 201)
        assert_ok(
            client.post(
                "/api/v1/medications/visits",
                json={"visit_date": "2026-12-01", "institution": "의원", "disease_name": "감기"},
                headers=headers,
            ),
            201,
        )
        withdrawn = assert_ok(client.delete(URL, headers=headers))
        assert withdrawn["agreed"] is False
        assert withdrawn["deleted_medications"] >= 1
        assert withdrawn["deleted_visits"] >= 1
        assert assert_ok(client.get(URL, headers=headers))["agreed"] is False
        assert assert_ok(client.get("/api/v1/medications", headers=headers))["items"] == []
        assert assert_ok(client.get("/api/v1/medications/visits", headers=headers))["items"] == []
        # 다시 철회해도 그대로 성공한다
        assert_ok(client.delete(URL, headers=headers))
    finally:
        app.dependency_overrides.pop(users_repo_dep, None)
        app.dependency_overrides.pop(consents_repo_dep, None)
        app.dependency_overrides.pop(medications_repo_dep, None)
        app.dependency_overrides.pop(care_visits_repo_dep, None)

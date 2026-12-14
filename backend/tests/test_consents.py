"""민감정보 동의서: 전문 보기·동의 여부·동의하기 (GET/POST /api/v1/consents/{key})."""

import pytest

from app.dependencies import consents_repo_dep, users_repo_dep
from app.main import app
from app.repositories.consents import InMemoryConsentsRepository
from app.repositories.users import InMemoryUsersRepository
from app.services.consents import FORMS, HEALTH_INFO_KEY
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
    assert body["agreed"] is False and body["version"] == FORMS[HEALTH_INFO_KEY].version
    assert "심평원" in body["text"] and "약 봉투 사진" in body["text"]

    assert assert_ok(isolated.post(URL, json={"version": body["version"]}, headers=me))["agreed"] is True
    assert assert_ok(isolated.get(URL, headers=me))["agreed"] is True
    # 두 번 동의해도 그대로, 다른 사용자는 아직 동의 전
    assert assert_ok(isolated.post(URL, json={"version": body["version"]}, headers=me))["agreed"] is True
    assert assert_ok(isolated.get(URL, headers=other))["agreed"] is False


def test_old_version_and_unknown_consent_are_rejected(isolated):
    me = _headers(isolated, "consent3")
    assert_error(isolated.post(URL, json={"version": "2026-12-10"}, headers=me), 422, "INVALID_REQUEST")
    assert assert_ok(isolated.get(URL, headers=me))["agreed"] is False
    assert_error(isolated.get("/api/v1/consents/nope", headers=me), 404, "NOT_FOUND")

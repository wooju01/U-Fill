"""로그아웃·토큰 폐기 확인. 같은 세션 토큰은 함께 막히고 다른 기기 로그인은 유지된다."""

from datetime import datetime, timedelta, timezone

import pytest

from app.core import rate_limit as rate_limit_module
from app.core.security import create_access_token
from app.dependencies import sessions_repo_dep, users_repo_dep
from app.main import app
from app.repositories.sessions import InMemorySessionsRepository
from app.repositories.users import InMemoryUsersRepository
from tests.conftest import assert_error, assert_ok

GOOD_PASSWORD = "hongpass-2026"
TEST_SECRET = "test-only-secret-key-for-ufill-0123456789"


@pytest.fixture
def fresh_auth():
    """테스트마다 비어 있는 사용자·세션 저장소를 쓴다 (전역 메모리와 분리)."""
    users = InMemoryUsersRepository()
    sessions = InMemorySessionsRepository()
    app.dependency_overrides[users_repo_dep] = lambda: users
    app.dependency_overrides[sessions_repo_dep] = lambda: sessions
    yield
    app.dependency_overrides.pop(users_repo_dep, None)
    app.dependency_overrides.pop(sessions_repo_dep, None)


def _login(client, login_id="hong"):
    assert_ok(
        client.post("/api/v1/auth/signup", json={"login_id": login_id, "password": GOOD_PASSWORD}),
        201,
    )
    body = assert_ok(client.post("/api/v1/auth/login", json={"login_id": login_id, "password": GOOD_PASSWORD}))
    return body["access_token"]


def _me(client, token):
    return client.get("/api/v1/auth/me", headers={"Authorization": f"Bearer {token}"})


def test_logout_revokes_token(client, fresh_auth):
    token = _login(client)
    assert_ok(_me(client, token))

    body = assert_ok(
        client.post("/api/v1/auth/logout", headers={"Authorization": f"Bearer {token}"})
    )
    assert body["message"] == "로그아웃했습니다."

    assert_error(_me(client, token), 401, "REVOKED_TOKEN")


def test_refreshed_token_also_revoked(client, fresh_auth):
    """갱신된 토큰도 같은 세션이라 로그아웃 뒤에는 함께 막힌다."""
    from app.core.config import get_settings
    from app.core.security import decode_access_token

    old_token = _login(client)
    new_token = _me(client, old_token).headers["X-Access-Token"]
    assert new_token
    # 갱신 토큰은 만료만 늘어나고 세션 id는 그대로 물려받는다
    secret = get_settings().jwt_secret_key
    assert decode_access_token(new_token, secret).sid == decode_access_token(old_token, secret).sid

    assert_ok(client.post("/api/v1/auth/logout", headers={"Authorization": f"Bearer {old_token}"}))

    assert_error(_me(client, old_token), 401, "REVOKED_TOKEN")
    assert_error(_me(client, new_token), 401, "REVOKED_TOKEN")


def test_other_device_stays_logged_in(client, fresh_auth):
    """두 번 로그인(두 기기) 뒤 하나만 로그아웃하면 다른 쪽은 유지된다."""
    first = _login(client)
    second_body = assert_ok(client.post("/api/v1/auth/login", json={"login_id": "hong", "password": GOOD_PASSWORD}))
    second = second_body["access_token"]

    assert_ok(client.post("/api/v1/auth/logout", headers={"Authorization": f"Bearer {first}"}))

    assert_error(_me(client, first), 401, "REVOKED_TOKEN")
    assert_ok(_me(client, second))


def test_logout_without_token(client, fresh_auth):
    assert_error(client.post("/api/v1/auth/logout"), 401, "UNAUTHORIZED")


def test_revoked_sessions_expire_from_store():
    """30일이 지난 폐기 기록은 버려져 보관소가 무한히 커지지 않는다."""
    from app.repositories.sessions import InMemorySessionsRepository, _RETENTION_SECONDS

    repo = InMemorySessionsRepository()
    repo.revoke("fresh")
    repo._revoked["stale"] = 0.0  # 1970년 기록
    assert repo.is_revoked("fresh")
    assert not repo.is_revoked("stale")
    assert "stale" not in repo._revoked
    assert _RETENTION_SECONDS >= 24 * 3600  # 세션 절대 수명보다 길어야 한다


def _craft_token(user_id, sid, login_at):
    """절대 수명 검사용 토큰을 직접 만든다 (만료는 미래로)."""
    return create_access_token(
        subject=str(user_id), sid=sid, secret_key=TEST_SECRET, expires_minutes=60, login_at=login_at
    )


def test_session_absolute_lifetime_expired(client, fresh_auth):
    """최초 로그인부터 24시간이 지나면 갱신 여부와 무관하게 막힌다."""
    _login(client)  # id=1 발급용
    old = datetime.now(timezone.utc) - timedelta(hours=25)
    assert_error(_me(client, _craft_token(1, "s" * 32, old)), 401, "SESSION_EXPIRED")


def test_session_absolute_lifetime_within_limit(client, fresh_auth):
    """24시간 안이면 갱신 토큰으로 계속 쓸 수 있다."""
    _login(client)
    recent = datetime.now(timezone.utc) - timedelta(hours=23)
    res = _me(client, _craft_token(1, "s" * 32, recent))
    assert_ok(res)
    # 갱신 토큰도 최초 로그인 시각을 물려받아 절대 수명이 늘어나지 않는다
    renewed = decode_login_at(res.headers["X-Access-Token"])
    assert renewed - recent < timedelta(minutes=1)


def decode_login_at(token):
    from app.core.security import decode_access_token

    return decode_access_token(token, TEST_SECRET).login_at


def test_logout_rate_limited(client, fresh_auth, monkeypatch):
    """같은 IP에서 로그아웃을 남발하면 429를 돌려준다."""
    monkeypatch.setattr(rate_limit_module, "_LIMITS", {"signup": 30, "login": 30, "logout": 2})
    monkeypatch.setattr(rate_limit_module, "_ATTEMPTS", {})
    tokens = [_login(client, login_id=f"user{i}") for i in range(3)]
    assert_ok(client.post("/api/v1/auth/logout", headers={"Authorization": f"Bearer {tokens[0]}"}))
    assert_ok(client.post("/api/v1/auth/logout", headers={"Authorization": f"Bearer {tokens[1]}"}))
    assert_error(
        client.post("/api/v1/auth/logout", headers={"Authorization": f"Bearer {tokens[2]}"}),
        429,
        "TOO_MANY_REQUESTS",
    )

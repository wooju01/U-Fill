import pytest

from app.core import rate_limit as rate_limit_module
from app.dependencies import (
    care_visits_repo_dep,
    chat_history_repo_dep,
    consents_repo_dep,
    date_memos_repo_dep,
    medications_repo_dep,
    users_repo_dep,
)
from app.main import app
from app.repositories.care_visits import InMemoryCareVisitsRepository
from app.repositories.chat_history import InMemoryChatHistoryRepository
from app.repositories.consents import InMemoryConsentsRepository
from app.repositories.date_memos import InMemoryDateMemosRepository
from app.repositories.medications import InMemoryMedicationsRepository
from app.repositories.users import InMemoryUsersRepository
from tests.conftest import assert_error, assert_ok

GOOD_PASSWORD = "hongpass-2026"


@pytest.fixture
def fresh_users():
    """테스트마다 비어 있는 사용자 저장소를 쓴다 (전역 메모리와 분리)."""
    repo = InMemoryUsersRepository()
    app.dependency_overrides[users_repo_dep] = lambda: repo
    yield repo
    app.dependency_overrides.pop(users_repo_dep, None)


def _signup(client, login_id="hong", password=GOOD_PASSWORD, nickname="홍길동"):
    return client.post(
        "/api/v1/auth/signup",
        json={"login_id": login_id, "password": password, "nickname": nickname},
    )


def test_signup(client, fresh_users):
    body = assert_ok(_signup(client), 201)
    assert body["user"]["login_id"] == "hong"
    assert body["user"]["nickname"] == "홍길동"
    assert "password" not in body["user"] and "password_hash" not in body["user"]


def test_signup_duplicate_login_id(client, fresh_users):
    assert_ok(_signup(client), 201)
    assert_error(_signup(client), 409, "DUPLICATE_LOGIN_ID")


def test_signup_duplicate_costs_like_new_signup(client, fresh_users):
    """중복 가입도 해싱을 돌려 타이밍으로 계정 존재를 알 수 없게 한다."""
    assert_ok(_signup(client), 201)
    import time

    t0 = time.time()
    assert_error(_signup(client), 409, "DUPLICATE_LOGIN_ID")
    assert time.time() - t0 > 0.05


def test_signup_concurrent_duplicate_wins_once(client, fresh_users):
    """동시에 같은 아이디로 가입해도 계정은 하나만 생긴다."""
    import threading

    results = []

    def hit():
        results.append(_signup(client, login_id="racer").status_code)

    threads = [threading.Thread(target=hit) for _ in range(10)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert results.count(201) == 1 and results.count(409) == 9
    assert sum(1 for u in fresh_users._items if u.login_id == "racer") == 1


def test_signup_control_chars_rejected(client, fresh_users):
    assert _signup(client, login_id="n1", password="ab\x00cdefgh").status_code == 422
    assert _signup(client, login_id="n2", password="ab\ncdefgh12").status_code == 422


def test_signup_short_password_rejected(client, fresh_users):
    res = _signup(client, password="short")
    assert res.status_code == 422, res.text


def test_login_and_me(client, fresh_users):
    assert_ok(_signup(client), 201)
    body = assert_ok(client.post("/api/v1/auth/login", json={"login_id": "hong", "password": GOOD_PASSWORD}))
    assert body["token_type"] == "bearer"
    assert body["access_token"]

    me = assert_ok(client.get("/api/v1/auth/me", headers={"Authorization": f"Bearer {body['access_token']}"}))
    assert me["user"]["login_id"] == "hong"


def test_login_wrong_password(client, fresh_users):
    assert_ok(_signup(client), 201)
    res = client.post("/api/v1/auth/login", json={"login_id": "hong", "password": "wrongpass1"})
    assert_error(res, 401, "INVALID_CREDENTIALS")


def test_login_unknown_id(client, fresh_users):
    res = client.post("/api/v1/auth/login", json={"login_id": "nobody", "password": GOOD_PASSWORD})
    assert_error(res, 401, "INVALID_CREDENTIALS")


def test_me_without_token(client, fresh_users):
    assert_error(client.get("/api/v1/auth/me"), 401, "UNAUTHORIZED")


def test_signup_long_password_rejected(client, fresh_users):
    """bcrypt 72바이트 한계를 넘는 비밀번호는 500이 아니라 422로 거절한다."""
    res = _signup(client, login_id="long1", password="x" * 80)
    assert res.status_code == 422, res.text
    res = _signup(client, login_id="long2", password="가" * 30)  # 90바이트
    assert res.status_code == 422, res.text


def test_signup_common_password_rejected(client, fresh_users):
    assert _signup(client, login_id="c1", password="password123").status_code == 422
    assert _signup(client, login_id="c2", password="qwerty123").status_code == 422


def test_signup_duplicate_hides_login_id(client, fresh_users):
    assert_ok(_signup(client), 201)
    body = assert_error(_signup(client), 409, "DUPLICATE_LOGIN_ID")
    assert "hong" not in body["message"]


def test_validation_error_redacts_password(client, fresh_users):
    res = _signup(client, password="short")
    body = assert_error(res, 422, "VALIDATION_ERROR")
    assert '"input":"short"' not in res.text.replace(" ", "")
    pw_errors = [d for d in body["details"] if d.get("loc", [])[-1] == "password"]
    assert pw_errors and all(d["input"] == "[REDACTED]" for d in pw_errors)


def test_signup_rate_limited(client, fresh_users, monkeypatch):
    """같은 IP에서 제한을 넘기면 429를 돌려준다."""
    monkeypatch.setattr(rate_limit_module, "_LIMITS", {"signup": 2, "login": 30})
    monkeypatch.setattr(rate_limit_module, "_ATTEMPTS", {})
    assert_ok(_signup(client, login_id="rl1"), 201)
    assert_ok(_signup(client, login_id="rl2"), 201)
    assert_error(_signup(client, login_id="rl3"), 429, "TOO_MANY_REQUESTS")


def test_me_with_bad_token(client, fresh_users):
    res = client.get("/api/v1/auth/me", headers={"Authorization": "Bearer broken.token.here"})
    assert_error(res, 401, "INVALID_TOKEN")


def test_withdraw_account_deletes_everything(client):
    """회원탈퇴: 계정과 복약·진찰·메모·동의·대화를 함께 지우고 토큰도 무효가 된다."""
    users = InMemoryUsersRepository()
    meds = InMemoryMedicationsRepository()
    visits = InMemoryCareVisitsRepository()
    memos = InMemoryDateMemosRepository()
    consents = InMemoryConsentsRepository()
    history = InMemoryChatHistoryRepository()
    app.dependency_overrides[users_repo_dep] = lambda: users
    app.dependency_overrides[medications_repo_dep] = lambda: meds
    app.dependency_overrides[care_visits_repo_dep] = lambda: visits
    app.dependency_overrides[date_memos_repo_dep] = lambda: memos
    app.dependency_overrides[consents_repo_dep] = lambda: consents
    app.dependency_overrides[chat_history_repo_dep] = lambda: history
    try:
        uid = assert_ok(_signup(client, login_id="bye"), 201)["user"]["id"]
        body = assert_ok(client.post("/api/v1/auth/login", json={"login_id": "bye", "password": GOOD_PASSWORD}))
        headers = {"Authorization": f"Bearer {body['access_token']}"}
        version = assert_ok(client.get("/api/v1/consents/health_info", headers=headers))["version"]
        assert_ok(client.post("/api/v1/consents/health_info", json={"version": version}, headers=headers))
        assert_ok(client.post("/api/v1/medications", json={"drug_id": 4, "time_slots": ["점심"]}, headers=headers), 201)
        assert_ok(
            client.post(
                "/api/v1/medications/visits",
                json={"visit_date": "2026-12-01", "institution": "의원", "disease_name": "감기"},
                headers=headers,
            ),
            201,
        )
        assert_ok(client.put("/api/v1/medications/date-memos/20261201", json={"text": "메모"}, headers=headers))
        history.create_conversation(uid, "대화")
        withdrawn = assert_ok(client.delete("/api/v1/auth/me", headers=headers))
        assert withdrawn["deleted_medications"] >= 1
        assert withdrawn["deleted_visits"] >= 1
        assert withdrawn["deleted_memos"] >= 1
        assert withdrawn["deleted_consents"] >= 1
        assert withdrawn["deleted_conversations"] >= 1
        # 계정이 없어졌으니 내 정보도 로그인도 안 된다
        assert_error(client.get("/api/v1/auth/me", headers=headers), 401, "INVALID_TOKEN")
        assert_error(
            client.post("/api/v1/auth/login", json={"login_id": "bye", "password": GOOD_PASSWORD}),
            401,
            "INVALID_CREDENTIALS",
        )
        assert meds.list(str(uid)) == []
        assert visits.list(str(uid)) == []
        assert history.list_conversations(uid) == []
    finally:
        app.dependency_overrides.pop(users_repo_dep, None)
        app.dependency_overrides.pop(medications_repo_dep, None)
        app.dependency_overrides.pop(care_visits_repo_dep, None)
        app.dependency_overrides.pop(date_memos_repo_dep, None)
        app.dependency_overrides.pop(consents_repo_dep, None)
        app.dependency_overrides.pop(chat_history_repo_dep, None)

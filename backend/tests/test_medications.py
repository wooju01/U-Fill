import pytest

from app.core.security import create_access_token
from app.dependencies import users_repo_dep
from app.main import app
from app.repositories.users import InMemoryUsersRepository
from tests.conftest import assert_error, assert_ok

TEST_SECRET = "test-only-secret-key-for-ufill-0123456789"


@pytest.fixture
def isolated_users(client):
    """이 파일의 테스트는 분리된 사용자 저장소를 쓴다."""
    repo = InMemoryUsersRepository()
    app.dependency_overrides[users_repo_dep] = lambda: repo
    yield client
    app.dependency_overrides.pop(users_repo_dep, None)


def _auth_headers(c, login_id, password="hongpass-2026"):
    assert_ok(c.post("/api/v1/auth/signup", json={"login_id": login_id, "password": password}), 201)
    body = assert_ok(c.post("/api/v1/auth/login", json={"login_id": login_id, "password": password}))
    return {"Authorization": f"Bearer {body['access_token']}"}


def test_add_and_list_medications(isolated_users):
    headers = _auth_headers(isolated_users, "hong")
    created = assert_ok(
        isolated_users.post("/api/v1/medications", json={"drug_id": 4, "time_slots": ["점심"]}, headers=headers), 201
    )
    assert created["item"]["drug_name"] == "소염진통정 (예시)"
    body = assert_ok(isolated_users.get("/api/v1/medications", headers=headers))
    assert any(m["drug_id"] == 4 for m in body["items"])


def test_add_medication_with_dispense_date(isolated_users):
    """직접 등록에 처방일자·복용일수를 넣으면 저장되고 목록에도 그대로 나온다."""
    headers = _auth_headers(isolated_users, "hong")
    created = assert_ok(
        isolated_users.post(
            "/api/v1/medications",
            json={"drug_id": 4, "time_slots": ["아침"], "dispense_date": "20261101", "days_total": "30"},
            headers=headers,
        ),
        201,
    )
    assert created["item"]["dispense_date"] == "20261101"
    assert created["item"]["days_total"] == "30"
    body = assert_ok(isolated_users.get("/api/v1/medications", headers=headers))
    item = next(m for m in body["items"] if m["id"] == created["item"]["id"])
    assert item["dispense_date"] == "20261101"
    assert item["days_total"] == "30"


def test_add_medication_rejects_bad_date(isolated_users):
    """없는 날짜·뒤죽박죽 형식은 422로 막는다 (타임라인 계산이 깨지지 않게)."""
    headers = _auth_headers(isolated_users, "hong")
    bad_dates = ["2026-11-01", "20261301", "20260230", "11/01/2026"]
    for bad in bad_dates:
        res = isolated_users.post(
            "/api/v1/medications",
            json={"drug_id": 4, "time_slots": ["아침"], "dispense_date": bad, "days_total": "30"},
            headers=headers,
        )
        assert res.status_code == 422, (bad, res.text)
    res = isolated_users.post(
        "/api/v1/medications",
        json={"drug_id": 4, "time_slots": ["아침"], "dispense_date": "20261101", "days_total": "0"},
        headers=headers,
    )
    assert res.status_code == 422, res.text
    # 날짜를 비우면 예전처럼 통과한다 (기존 빈값 호환)
    assert_ok(
        isolated_users.post("/api/v1/medications", json={"drug_id": 4, "time_slots": ["아침"]}, headers=headers), 201
    )


def test_add_medication_with_direct_name(isolated_users):
    """이름을 직접 쓰면 카탈로그 없이 저장되고 목록에 그 이름이 나온다."""
    headers = _auth_headers(isolated_users, "hong")
    created = assert_ok(
        isolated_users.post(
            "/api/v1/medications",
            json={"product_name": "할머니 관절약", "time_slots": ["아침"], "dispense_date": "20261101", "days_total": "30"},
            headers=headers,
        ),
        201,
    )
    assert created["item"]["drug_id"] is None
    assert created["item"]["drug_name"] == "할머니 관절약"
    body = assert_ok(isolated_users.get("/api/v1/medications", headers=headers))
    assert any(m["drug_name"] == "할머니 관절약" for m in body["items"])


def test_add_medication_normalizes_wide_chars(isolated_users):
    """전각 숫자는 반각으로 돌려 저장한다 (타임라인이 읽을 수 있게)."""
    headers = _auth_headers(isolated_users, "hong")
    created = assert_ok(
        isolated_users.post(
            "/api/v1/medications",
            json={"product_name": "전각약", "time_slots": ["아침"], "dispense_date": "２０２６１１０１", "days_total": "３０"},
            headers=headers,
        ),
        201,
    )
    assert created["item"]["dispense_date"] == "20261101"
    assert created["item"]["days_total"] == "30"


def test_add_medication_neutralizes_direct_name(isolated_users):
    """직접 입력 이름의 수식은 무력화하고, 카탈로그 선택에 딸려온 문자열은 버린다."""
    headers = _auth_headers(isolated_users, "hong")
    created = assert_ok(
        isolated_users.post(
            "/api/v1/medications", json={"product_name": "=1+1", "time_slots": ["아침"]}, headers=headers
        ),
        201,
    )
    assert created["item"]["drug_name"] == "'=1+1"
    assert created["item"]["product_name"] == "'=1+1"
    catalog = assert_ok(
        isolated_users.post(
            "/api/v1/medications",
            json={"drug_id": 4, "product_name": "엉뚱한 이름", "time_slots": ["점심"]},
            headers=headers,
        ),
        201,
    )
    assert catalog["item"]["drug_name"] == "소염진통정 (예시)"
    assert catalog["item"]["product_name"] == ""


def test_add_medication_needs_drug_or_name(isolated_users):
    """약 선택도 이름도 없으면 422다."""
    headers = _auth_headers(isolated_users, "hong")
    res = isolated_users.post("/api/v1/medications", json={"time_slots": ["아침"]}, headers=headers)
    assert res.status_code == 422, res.text


def test_medications_requires_login(isolated_users):
    assert_error(isolated_users.get("/api/v1/medications"), 401, "UNAUTHORIZED")
    res = isolated_users.post("/api/v1/medications", json={"drug_id": 4, "time_slots": ["점심"]})
    assert_error(res, 401, "UNAUTHORIZED")


def test_medications_isolated_per_user(isolated_users):
    hong = _auth_headers(isolated_users, "hong")
    kim = _auth_headers(isolated_users, "kim")
    assert_ok(isolated_users.post("/api/v1/medications", json={"drug_id": 4, "time_slots": ["점심"]}, headers=hong), 201)
    assert assert_ok(isolated_users.get("/api/v1/medications", headers=hong))["items"]
    assert assert_ok(isolated_users.get("/api/v1/medications", headers=kim))["items"] == []


def test_expired_token_rejected(isolated_users):
    expired = create_access_token(subject="1", sid="test-sid", secret_key=TEST_SECRET, expires_minutes=-1)
    res = isolated_users.get("/api/v1/medications", headers={"Authorization": f"Bearer {expired}"})
    assert_error(res, 401, "INVALID_TOKEN")


def test_token_refreshed_on_access(isolated_users):
    headers = _auth_headers(isolated_users, "hong")
    res = isolated_users.get("/api/v1/medications", headers=headers)
    assert res.status_code == 200, res.text
    assert res.headers.get("X-Access-Token"), "갱신 토큰 헤더가 없음"
    # 갱신된 토큰으로도 들어가지면 된다
    renewed = {"Authorization": f"Bearer {res.headers['X-Access-Token']}"}
    assert_ok(isolated_users.get("/api/v1/medications", headers=renewed))


def test_current_medications_only_today(isolated_users):
    """오늘 먹는 약만: 복용 기간이 지난 약·아직 시작 전인 약은 빼고, 조제일자 없는 직접 등록은 넣는다."""
    from datetime import date, timedelta

    assert_error(isolated_users.get("/api/v1/medications/current"), 401, "UNAUTHORIZED")
    headers = _auth_headers(isolated_users, "current-meds")
    today = date.today()

    def add(name, start=None, days=""):
        body = {"product_name": name, "time_slots": ["아침"], "days_total": days,
                "dispense_date": f"{start:%Y%m%d}" if start else ""}
        return assert_ok(isolated_users.post("/api/v1/medications", json=body, headers=headers), 201)["item"]["id"]

    now = {add("먹는 중인 약", today - timedelta(days=2), "7"), add("날짜 없는 약")}
    others = {add("지난 약", today - timedelta(days=30), "3"), add("아직 안 먹는 약", today + timedelta(days=3), "3")}
    ids = {m["id"] for m in assert_ok(isolated_users.get("/api/v1/medications/current", headers=headers))["items"]}
    assert now <= ids
    assert not others & ids

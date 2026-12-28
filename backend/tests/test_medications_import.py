"""심평원 가져오기 확인. 편집된 행을 저장하고 11컬럼 해시로 중복을 막는다."""

import pytest

from app.dependencies import medications_repo_dep, users_repo_dep
from app.main import app
from app.repositories.medications import InMemoryMedicationsRepository
from app.repositories.users import InMemoryUsersRepository
from tests.conftest import assert_error, assert_ok


def _row(name, **over):
    base = {
        "dispense_date": "20251210",
        "prescriber": "헥토의원",
        "dispenser": "희남약국",
        "product_name": name,
        "efficacy_class": "해열진통제",
        "ingredient_text": "아스피린",
        "item_code": "12345",
        "unit": "정",
        "dose_once": "1",
        "doses_daily": "3",
        "days_total": "7",
    }
    base.update(over)
    return base


ROW_MATCHED = _row("소염진통정 (예시)")
ROW_UNMATCHED = _row("낯선감기약", ingredient_text="없는성분")


@pytest.fixture
def isolated_users(client):
    """이 파일의 테스트는 분리된 사용자·복약 저장소를 쓴다 (해시 중복 방지)."""
    users = InMemoryUsersRepository()
    meds = InMemoryMedicationsRepository()
    app.dependency_overrides[users_repo_dep] = lambda: users
    app.dependency_overrides[medications_repo_dep] = lambda: meds
    yield client
    app.dependency_overrides.pop(users_repo_dep, None)
    app.dependency_overrides.pop(medications_repo_dep, None)


def _auth_headers(c, login_id):
    assert_ok(c.post("/api/v1/auth/signup", json={"login_id": login_id, "password": "hongpass-2026"}), 201)
    body = assert_ok(c.post("/api/v1/auth/login", json={"login_id": login_id, "password": "hongpass-2026"}))
    return {"Authorization": f"Bearer {body['access_token']}"}


def _import(c, rows, headers):
    return c.post("/api/v1/medications/import", json={"rows": rows}, headers=headers)


def test_import_saves_matched_and_raw(isolated_users):
    headers = _auth_headers(isolated_users, "importer1")
    body = assert_ok(_import(isolated_users, [ROW_MATCHED, ROW_UNMATCHED], headers), 201)
    assert len(body["items"]) == 2
    assert body["skipped"] == [] and body["duplicates"] == []
    matched, raw = body["items"]
    # 카탈로그에 있으면 drug_id를 묶고, 없으면 원본 그대로 둔다
    assert matched["drug_id"] == 4 and matched["drug_name"] == "소염진통정 (예시)"
    assert raw["drug_id"] is None and raw["drug_name"] == "낯선감기약"
    assert raw["product_name"] == "낯선감기약" and raw["dispense_date"] == "20251210"
    assert raw["time_slots"] == [] and raw["row_hash"]
    listed = assert_ok(isolated_users.get("/api/v1/medications", headers=headers))
    assert {m["product_name"] for m in listed["items"]} >= {"소염진통정 (예시)", "낯선감기약"}


def test_import_dedupes_by_hash(isolated_users):
    """같은 11컬럼은 해시가 같아 두 번째부터 duplicates."""
    headers = _auth_headers(isolated_users, "importer_dup")
    first = assert_ok(_import(isolated_users, [ROW_MATCHED, ROW_MATCHED], headers), 201)
    assert [m["drug_id"] for m in first["items"]] == [4]
    assert first["duplicates"] == ["소염진통정 (예시)"]
    second = assert_ok(_import(isolated_users, [ROW_MATCHED], headers), 201)
    assert second["items"] == []
    assert second["duplicates"] == ["소염진통정 (예시)"]


def test_import_skips_empty_product_name(isolated_users):
    headers = _auth_headers(isolated_users, "importer_skip")
    body = assert_ok(_import(isolated_users, [_row(""), ROW_MATCHED], headers), 201)
    assert body["skipped"] == [1]
    assert len(body["items"]) == 1


def test_import_neutralizes_formula(isolated_users):
    """매칭 없이 저장되는 원본 이름의 수식은 '를 붙여 텍스트로 만든다."""
    headers = _auth_headers(isolated_users, "importer_formula")
    body = assert_ok(_import(isolated_users, [_row("=cmd|'/c calc'!A0", ingredient_text="없는성분")], headers), 201)
    assert len(body["items"]) == 1
    assert body["items"][0]["drug_name"] == "'=cmd|'/c calc'!A0"
    assert body["items"][0]["product_name"] == "=cmd|'/c calc'!A0"  # 해시·원본은 그대로


def test_import_rejects_bad_payload(isolated_users):
    headers = _auth_headers(isolated_users, "importer_bad")
    assert_error(_import(isolated_users, [], headers), 422, "VALIDATION_ERROR")
    assert_error(_import(isolated_users, [_row("가" * 400)], headers), 422, "VALIDATION_ERROR")
    assert_error(_import(isolated_users, [_row("약", ingredient_text="가" * 600)], headers), 422, "VALIDATION_ERROR")


def test_import_rejects_insane_days_total(isolated_users):
    """종료일 계산이 깨지는 투약일수는 422로 막는다."""
    headers = _auth_headers(isolated_users, "importer_days")
    assert_error(_import(isolated_users, [_row("약", days_total="9" * 20)], headers), 422, "VALIDATION_ERROR")
    assert_error(_import(isolated_users, [_row("약", days_total="0")], headers), 422, "VALIDATION_ERROR")
    assert_error(_import(isolated_users, [_row("약", days_total="한달")], headers), 422, "VALIDATION_ERROR")


def test_import_dedupes_nfd_form(isolated_users):
    """자모 분리형(NFD)으로 보내도 같은 행으로 보고 건너뛴다."""
    import unicodedata

    headers = _auth_headers(isolated_users, "importer_nfc")
    assert_ok(_import(isolated_users, [ROW_MATCHED], headers), 201)
    nfd = {**ROW_MATCHED, "product_name": unicodedata.normalize("NFD", ROW_MATCHED["product_name"])}
    assert nfd["product_name"] != ROW_MATCHED["product_name"]  # 분해형이 실제로 다름
    second = assert_ok(_import(isolated_users, [nfd], headers), 201)
    assert second["items"] == []
    assert len(second["duplicates"]) == 1


def test_import_rate_limited(isolated_users, monkeypatch):
    """같은 IP에서 한도를 넘기면 429를 돌려준다."""
    from app.core import rate_limit as rate_limit_module

    monkeypatch.setattr(rate_limit_module, "_LIMITS", {"signup": 30, "login": 30, "logout": 30, "import": 2})
    monkeypatch.setattr(rate_limit_module, "_ATTEMPTS", {})
    headers = _auth_headers(isolated_users, "importer_rl")
    assert_ok(_import(isolated_users, [ROW_MATCHED], headers), 201)
    assert_ok(_import(isolated_users, [ROW_UNMATCHED], headers), 201)
    assert_error(_import(isolated_users, [ROW_MATCHED], headers), 429, "TOO_MANY_REQUESTS")


def test_import_requires_login(isolated_users):
    assert_error(
        isolated_users.post("/api/v1/medications/import", json={"rows": [ROW_MATCHED]}),
        401,
        "UNAUTHORIZED",
    )


def test_summary_with_unmatched_import(isolated_users):
    """매칭 없는 가져오기 뒤에도 요약이 깨지지 않는다."""
    headers = _auth_headers(isolated_users, "importer_sum")
    assert_ok(_import(isolated_users, [ROW_UNMATCHED], headers), 201)
    body = assert_ok(isolated_users.get("/api/v1/summary", headers=headers))
    assert body["med_count"] == 1

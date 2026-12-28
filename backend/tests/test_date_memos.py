"""GET/PUT /api/v1/medications/date-memos — 일자별 메모 조회·저장."""

from app.main import app
from app.dependencies import users_repo_dep
from app.repositories.users import InMemoryUsersRepository
from tests.conftest import assert_ok, assert_error
from tests.test_medications import _auth_headers

import pytest


@pytest.fixture
def isolated_memo(client):
    """이 파일의 테스트는 분리된 사용자 저장소를 쓴다."""
    repo = InMemoryUsersRepository()
    app.dependency_overrides[users_repo_dep] = lambda: repo
    yield client
    app.dependency_overrides.pop(users_repo_dep, None)


def _memos(headers, isolated_memo):
    body = assert_ok(isolated_memo.get("/api/v1/medications/date-memos", headers=headers))
    return [m for m in body["items"] if m["memo_date"] == "20261201"]


def test_date_memo_upsert_and_list(isolated_memo):
    """메모를 쓰면 조회되고, 고치면 바뀐 대로 나온다."""
    headers = _auth_headers(isolated_memo, "memo-one")
    assert _memos(headers, isolated_memo) == []
    body = assert_ok(
        isolated_memo.put(
            "/api/v1/medications/date-memos/20261201", json={"text": "아침 꼭 챙기기"}, headers=headers
        )
    )
    assert body["item"]["text"] == "아침 꼭 챙기기"
    assert body["item"]["memo_date"] == "20261201"
    body = assert_ok(
        isolated_memo.put(
            "/api/v1/medications/date-memos/20261201", json={"text": "점심으로 변경"}, headers=headers
        )
    )
    assert body["item"]["text"] == "점심으로 변경"
    assert len(_memos(headers, isolated_memo)) == 1


def test_date_memo_empty_text_deletes(isolated_memo):
    """빈 글로 저장하면 지워진다."""
    headers = _auth_headers(isolated_memo, "memo-del")
    assert_ok(
        isolated_memo.put(
            "/api/v1/medications/date-memos/20261201", json={"text": "있다가"}, headers=headers
        )
    )
    body = assert_ok(
        isolated_memo.put("/api/v1/medications/date-memos/20261201", json={"text": "  "}, headers=headers)
    )
    assert body["item"] is None
    assert _memos(headers, isolated_memo) == []


def test_date_memo_isolation_and_bad_date(isolated_memo):
    """남의 메모는 안 보이고, 날짜가 이상하면 422다."""
    mine = _auth_headers(isolated_memo, "memo-mine")
    other = _auth_headers(isolated_memo, "memo-other")
    assert_ok(
        isolated_memo.put(
            "/api/v1/medications/date-memos/20261201", json={"text": "내 메모"}, headers=mine
        )
    )
    assert _memos(other, isolated_memo) == []
    assert_error(
        isolated_memo.put("/api/v1/medications/date-memos/20261345", json={"text": "x"}, headers=mine),
        422,
        "INVALID_REQUEST",
    )
    assert_error(
        isolated_memo.put("/api/v1/medications/date-memos/abcd", json={"text": "x"}, headers=mine),
        422,
        "INVALID_REQUEST",
    )

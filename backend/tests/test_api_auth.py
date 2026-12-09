"""health·로그인을 뺀 전 API가 토큰 없이 401을 돌려주는지 확인한다."""

import pytest

from tests.conftest import assert_error, assert_ok

# (메서드, 경로, 요청 몸통·쿼리). 전부 토큰 없이 호출하면 401이어야 한다.
LOCKED = [
    ("GET", "/api/v1/medications", None),
    ("POST", "/api/v1/medications", {"drug_id": 1, "time_slots": ["아침"]}),
    ("GET", "/api/v1/drugs/human", None),
    ("GET", "/api/v1/drugs/human/1", None),
    ("GET", "/api/v1/drugs/animal", None),
    ("GET", "/api/v1/supplements", None),
    ("GET", "/api/v1/foods", None),
    ("POST", "/api/v1/interactions", {"drug_ids": [1, 2]}),
    ("POST", "/api/v1/schedule", {"items": [{"drug_name": "A", "time_slots": ["아침"]}]}),
    ("GET", "/api/v1/search", None),
    ("GET", "/api/v1/summary", None),
    ("GET", "/api/v1/drugs/plant", None),
]


@pytest.mark.parametrize("method,path,payload", LOCKED)
def test_locked_without_token(client, method, path, payload):
    res = client.request(method, path, json=payload)
    assert_error(res, 401, "UNAUTHORIZED")


def test_health_stays_public(client):
    assert_ok(client.get("/health"))

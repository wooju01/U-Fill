from tests.conftest import assert_ok


def test_unified_search(client, auth_headers):
    body = assert_ok(client.get("/api/v1/search", params={"q": "와파린"}, headers=auth_headers))
    assert body["hits"] and body["hits"][0]["product_name"] == "항응고정 (예시)"

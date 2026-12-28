from tests.conftest import assert_ok


def test_foods(client, auth_headers):
    body = assert_ok(client.get("/api/v1/foods", params={"drug_id": 3}, headers=auth_headers))
    assert body["items"][0]["food"] == "비타민K가 많은 채소"

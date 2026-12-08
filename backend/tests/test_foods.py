from tests.conftest import assert_ok


def test_foods(client):
    body = assert_ok(client.get("/api/v1/foods", params={"drug_id": 3}))
    assert body["items"][0]["food"] == "비타민K가 많은 채소"

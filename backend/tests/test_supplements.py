from tests.conftest import assert_ok


def test_supplement_search(client):
    body = assert_ok(client.get("/api/v1/supplements", params={"q": "비타민"}))
    assert body["items"][0]["kind"] == "supplement"

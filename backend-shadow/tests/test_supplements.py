from tests.conftest import assert_ok


def test_supplement_search(client, auth_headers):
    body = assert_ok(client.get("/api/v1/supplements", params={"q": "비타민"}, headers=auth_headers))
    assert body["items"][0]["kind"] == "supplement"

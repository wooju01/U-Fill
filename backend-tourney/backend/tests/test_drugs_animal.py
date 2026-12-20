from tests.conftest import assert_ok


def test_animal_search(client, auth_headers):
    body = assert_ok(client.get("/api/v1/drugs/animal", headers=auth_headers))
    assert {d["kind"] for d in body["items"]} == {"animal"}

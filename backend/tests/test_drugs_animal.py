from tests.conftest import assert_ok


def test_animal_search(client):
    body = assert_ok(client.get("/api/v1/drugs/animal"))
    assert {d["kind"] for d in body["items"]} == {"animal"}

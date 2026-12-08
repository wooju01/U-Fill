from tests.conftest import assert_ok


def test_summary_lines(client):
    body = assert_ok(client.get("/api/v1/summary"))
    assert 1 <= len(body["lines"]) <= 3

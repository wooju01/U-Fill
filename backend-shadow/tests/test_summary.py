from tests.conftest import assert_ok


def test_summary_lines(client, auth_headers):
    body = assert_ok(client.get("/api/v1/summary", headers=auth_headers))
    assert 1 <= len(body["lines"]) <= 3

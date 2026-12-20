from tests.conftest import assert_ok


def test_health_reports_db_down(client):
    body = assert_ok(client.get("/health"))
    assert body["api"] == "up" and body["db"] == "down"

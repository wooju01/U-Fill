from tests.conftest import assert_error


def test_plant_disabled(client, auth_headers):
    assert_error(client.get("/api/v1/drugs/plant", headers=auth_headers), 501, "FEATURE_DISABLED")

from tests.conftest import assert_error


def test_plant_disabled(client):
    assert_error(client.get("/api/v1/drugs/plant"), 501, "FEATURE_DISABLED")

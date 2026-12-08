from tests.conftest import assert_error, assert_ok


def test_interactions_contra_and_duplicate(client):
    body = assert_ok(client.post("/api/v1/interactions", json={"drug_ids": [1, 2, 3, 4]}))
    assert len(body["contraindications"]) == 1  # F08 와파린+아스피린
    assert body["duplicates"][0]["efficacy_group"] == "해열진통제"  # F09


def test_interactions_validation_error(client):
    assert_error(client.post("/api/v1/interactions", json={"drug_ids": [1]}), 422, "VALIDATION_ERROR")

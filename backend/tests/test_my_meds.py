from tests.conftest import assert_ok


def test_add_and_list_my_meds(client):
    created = assert_ok(client.post("/api/v1/my-meds", json={"drug_id": 4, "time_slots": ["점심"]}), 201)
    assert created["item"]["drug_name"] == "소염진통정 (예시)"
    body = assert_ok(client.get("/api/v1/my-meds"))
    assert any(m["drug_id"] == 4 for m in body["items"])

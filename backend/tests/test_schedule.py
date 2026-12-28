from tests.conftest import assert_ok


def test_schedule_groups_by_slot(client, auth_headers):
    payload = {"items": [{"drug_name": "A", "time_slots": ["아침", "저녁"]}, {"drug_name": "B", "time_slots": ["저녁"]}]}
    body = assert_ok(client.post("/api/v1/schedule", json=payload, headers=auth_headers))
    slots = {s["time_slot"]: [e["drug_name"] for e in s["entries"]] for s in body["slots"]}
    assert slots == {"아침": ["A"], "점심": [], "저녁": ["A", "B"], "자기전": []}

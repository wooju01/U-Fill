from tests.conftest import assert_error, assert_ok


def test_human_search_and_detail(client):
    body = assert_ok(client.get("/api/v1/drugs/human", params={"q": "해열"}))
    assert body["total"] == 1
    detail = assert_ok(client.get("/api/v1/drugs/human/1"))
    assert len(detail["item"]["sections"]) == 6
    assert_error(client.get("/api/v1/drugs/human/11"), 404, "NOT_FOUND")  # 동물용 id

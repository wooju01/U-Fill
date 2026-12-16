from tests.conftest import assert_error, assert_ok


def test_interactions_contra_and_duplicate(client, auth_headers):
    body = assert_ok(client.post("/api/v1/interactions", json={"drug_ids": [1, 2, 3, 4]}, headers=auth_headers))
    assert len(body["contraindications"]) == 1  # F08 와파린+아스피린
    assert body["duplicates"][0]["efficacy_group"] == "해열진통제"  # F09
    # 약 데이터가 mock이면 예시 규칙으로 판정하고 DUR을 부르지 않는다
    assert body["unchecked"] == []
    # 같은 성분 중복: 해열진통정·종합감기시럽 둘 다 아세트아미노펜
    assert [(w["ingredient"], w["drugs"]) for w in body["same_ingredients"]] == [
        ("아세트아미노펜", ["해열진통정 500mg (예시)", "종합감기시럽 (예시)"])
    ]


def test_interactions_validation_error(client, auth_headers):
    assert_error(
        client.post("/api/v1/interactions", json={"drug_ids": [1]}, headers=auth_headers), 422, "VALIDATION_ERROR"
    )


def test_interactions_without_ai_explanation(client, auth_headers):
    """explain=false면 AI를 부르지 않고 판정과 정해진 문장만 준다."""
    from app.dependencies import llm_dep
    from app.main import app

    class BrokenLLM:
        def generate(self, system, user):
            raise AssertionError("AI를 부르면 안 된다")

    app.dependency_overrides[llm_dep] = lambda: BrokenLLM()
    try:
        body = assert_ok(
            client.post("/api/v1/interactions", json={"drug_ids": [1, 2, 3, 4], "explain": False}, headers=auth_headers)
        )
    finally:
        app.dependency_overrides.pop(llm_dep, None)
    assert len(body["contraindications"]) == 1
    assert "상의" in body["explanation"]

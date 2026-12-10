from tests.conftest import assert_error, assert_ok


def test_human_search_and_detail(client, auth_headers):
    body = assert_ok(client.get("/api/v1/drugs/human", params={"q": "해열"}, headers=auth_headers))
    assert body["total"] == 1
    detail = assert_ok(client.get("/api/v1/drugs/human/1", headers=auth_headers))
    assert len(detail["item"]["sections"]) == 6
    assert_error(client.get("/api/v1/drugs/human/11", headers=auth_headers), 404, "NOT_FOUND")  # 동물용 id


def test_combo_taboos_needs_dur_settings(client, auth_headers):
    # mock 설정에서는 공공 API를 부르지 않는다
    assert_error(client.get("/api/v1/drugs/human/1/combo-taboos", headers=auth_headers), 501, "NOT_IMPLEMENTED")


def test_combo_taboos_grouped_by_ingredient(client, auth_headers):
    from app.dependencies import combo_taboo_dep
    from app.main import app
    from app.providers.public_data.dur import group_combo_taboos

    rows = [
        {"MIXTURE_INGR_KOR_NAME": "피모짓", "MIXTURE_INGR_ENG_NAME": "Pimozide", "PROHBT_CONTENT": "QT연장\n", "MIXTURE_ITEM_NAME": "가정"},
        {"MIXTURE_INGR_KOR_NAME": "피모짓", "MIXTURE_INGR_ENG_NAME": "Pimozide", "PROHBT_CONTENT": "QT연장", "MIXTURE_ITEM_NAME": "나정"},
        {"MIXTURE_INGR_KOR_NAME": "피모짓", "PROHBT_CONTENT": "QT연장", "MIXTURE_ITEM_NAME": "가정"},
        {"MIXTURE_INGR_KOR_NAME": "미졸라스틴", "PROHBT_CONTENT": "심실부정맥", "MIXTURE_ITEM_NAME": "다정"},
    ]
    grouped = group_combo_taboos(rows)
    assert [(g["ingredient"], g["products"]) for g in grouped] == [("미졸라스틴", ["다정"]), ("피모짓", ["가정", "나정"])]

    app.dependency_overrides[combo_taboo_dep] = lambda: (lambda drug_id, code: (grouped, 4, False))
    try:
        body = assert_ok(client.get("/api/v1/drugs/human/1/combo-taboos", headers=auth_headers))
    finally:
        app.dependency_overrides.pop(combo_taboo_dep, None)
    assert [i["ingredient"] for i in body["items"]] == ["미졸라스틴", "피모짓"]
    assert body["items"][1]["reason"] == "QT연장"

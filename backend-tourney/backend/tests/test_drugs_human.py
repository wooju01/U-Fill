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


def test_drug_ids_by_name(client, auth_headers):
    """약 봉투 화면에서 이름을 누르면 상세 화면을 열려고 이름으로 약 번호를 찾는다."""
    url = "/api/v1/drugs/human/ids"
    names = ["해열진통정 500mg (예시)", "해열진통정500mg", "없는약정", "반려견 구충정 (예시)"]
    ids = assert_ok(client.post(url, json={"names": names}, headers=auth_headers))["ids"]
    # 똑같은 이름, 괄호·띄어쓰기만 다른 이름은 찾고, 없는 약·동물용 약은 빠진다
    assert ids == {"해열진통정 500mg (예시)": 1, "해열진통정500mg": 1}
    assert_error(client.post(url, json={"names": []}, headers=auth_headers), 422, "VALIDATION_ERROR")


def test_resolve_drug_by_name(client, auth_headers):
    """내 정보 화면에서 이름을 누르면: 우리 약 데이터에서 찾고, 없으면 공공 API 조회 뒤 다시 찾는다."""
    url = "/api/v1/drugs/human/resolve"
    body = assert_ok(client.post(url, json={"name": "해열진통정 500mg (예시)"}, headers=auth_headers))
    assert body["id"] == 1 and body["fetched"] is False
    # mock 설정에서는 공공 API를 부르지 않는다 → 못 찾음
    body = assert_ok(client.post(url, json={"name": "없는약정"}, headers=auth_headers))
    assert body["id"] is None
    assert_error(client.post(url, json={"name": ""}, headers=auth_headers), 422, "VALIDATION_ERROR")


def test_resolve_drug_fetches_then_finds():
    from app.services.drugs import base_drug_name, resolve_drug_id

    assert base_drug_name("무코스타정(레바미피드)_(0.1g/1정)") == "무코스타정"

    class Repo:
        saved: dict[str, int] = {}

        def ids_by_names(self, kind, names):
            return {n: self.saved[n] for n in names if n in self.saved}

    repo = Repo()
    asked = []

    def lookup(terms):
        asked.append(terms)
        repo.saved["무코스타정"] = 7  # 공공 API에서 찾아 저장했다고 침

    res = resolve_drug_id(repo, "무코스타정(레바미피드)_(0.1g/1정)", lookup)
    assert (res.id, res.fetched, asked) == (7, True, [["무코스타정"]])
    # 이미 있으면 다시 부르지 않는다
    assert resolve_drug_id(repo, "무코스타정", lookup).fetched is False and len(asked) == 1

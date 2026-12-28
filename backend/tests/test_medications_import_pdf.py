"""심평원 내 진료정보 열람(PDF) 가져오기 확인. 투약·진료를 따로 저장하고 각각 해시로 중복을 막는다."""

from app.dependencies import care_visits_repo_dep, consents_repo_dep, medications_repo_dep, users_repo_dep
from app.main import app
from app.repositories.consents import InMemoryConsentFormsRepository
from app.repositories.care_visits import InMemoryCareVisitsRepository
from app.repositories.consents import InMemoryConsentsRepository
from app.repositories.medications import InMemoryMedicationsRepository
from app.repositories.users import InMemoryUsersRepository
from tests.conftest import assert_error, assert_ok


def _dose(name, **over):
    base = {
        "dispense_date": "2026-07-25",
        "institution": "하늘병원",
        "origin": "외래",
        "product_name": name,
        "ingredient_text": "아스피린",
        "dose_once": "1",
        "doses_daily": "2",
        "days_total": "7",
    }
    base.update(over)
    return base


def _visit(**over):
    base = {
        "visit_date": "2026-07-25",
        "institution": "하늘병원",
        "department": "재활의학과",
        "visit_type": "외래",
        "disease_code": "M722",
        "disease_name": "발바닥근막섬유종증",
        "visit_days": "1",
        "total_cost": "39,790",
        "benefit_amount": "23,890",
        "self_cost": "15,900",
    }
    base.update(over)
    return base


DOSE_MATCHED = _dose("소염진통정 (예시)_(0.1g/1정)")
DOSE_UNMATCHED = _dose("낯선감기약_(0.1g/1정)", ingredient_text="없는성분")
DOSE_PHARMACY = _dose("낯선감기약_(0.1g/1정)", institution="하늘후문약국", origin="처방조제", ingredient_text="없는성분")


import pytest


@pytest.fixture
def isolated_pdf(client):
    """이 파일의 테스트는 분리된 사용자·복약·진료·동의 저장소를 쓴다 (해시 중복 방지)."""
    users = InMemoryUsersRepository()
    meds = InMemoryMedicationsRepository()
    visits = InMemoryCareVisitsRepository()
    consents = InMemoryConsentsRepository()
    app.dependency_overrides[users_repo_dep] = lambda: users
    app.dependency_overrides[medications_repo_dep] = lambda: meds
    app.dependency_overrides[care_visits_repo_dep] = lambda: visits
    app.dependency_overrides[consents_repo_dep] = lambda: consents
    yield client
    app.dependency_overrides.pop(users_repo_dep, None)
    app.dependency_overrides.pop(medications_repo_dep, None)
    app.dependency_overrides.pop(care_visits_repo_dep, None)
    app.dependency_overrides.pop(consents_repo_dep, None)


def _auth_headers(c, login_id):
    assert_ok(c.post("/api/v1/auth/signup", json={"login_id": login_id, "password": "hongpass-2026"}), 201)
    body = assert_ok(c.post("/api/v1/auth/login", json={"login_id": login_id, "password": "hongpass-2026"}))
    return {"Authorization": f"Bearer {body['access_token']}"}


# 지금 동의서 버전 (새 버전이 생겨도 테스트를 고치지 않게 씨앗에서 읽음)
CONSENT = InMemoryConsentFormsRepository().get("health_info").version


def _import(c, payload, headers):
    body = {"consent_version": CONSENT, **payload}
    return c.post("/api/v1/medications/import-pdf", json=body, headers=headers)


def test_import_pdf_saves_doses_and_visits(isolated_pdf):
    headers = _auth_headers(isolated_pdf, "pdf1")
    body = assert_ok(_import(isolated_pdf, {"doses": [DOSE_MATCHED, DOSE_UNMATCHED], "visits": [_visit()]}, headers), 201)
    assert body["dose_skipped"] == [] and body["dose_duplicates"] == []
    assert body["visit_skipped"] == [] and body["visit_duplicates"] == []
    matched, raw = body["dose_items"]
    # 규격 괄호가 붙어도 기본 이름으로 카탈로그와 묶는다
    assert matched["drug_id"] == 4 and matched["drug_name"] == "소염진통정 (예시)"
    assert matched["origin"] == "외래" and matched["prescriber"] == "하늘병원" and matched["dispenser"] == ""
    assert raw["drug_id"] is None and raw["origin"] == "외래"
    assert len(body["visit_items"]) == 1
    assert body["visit_items"][0]["disease_name"] == "발바닥근막섬유종증"


def test_import_pdf_pharmacy_goes_to_dispenser(isolated_pdf):
    """약국 행은 조제기관에, 병원 행은 처방기관에 둔다."""
    headers = _auth_headers(isolated_pdf, "pdf2")
    body = assert_ok(_import(isolated_pdf, {"doses": [DOSE_PHARMACY], "visits": []}, headers), 201)
    assert body["dose_items"][0]["dispenser"] == "하늘후문약국"
    assert body["dose_items"][0]["prescriber"] == ""
    assert body["dose_items"][0]["origin"] == "처방조제"


def test_import_pdf_dedupes_each_table(isolated_pdf):
    """같은 투약·진료 행은 각각 한 번만 저장한다."""
    headers = _auth_headers(isolated_pdf, "pdf3")
    first = assert_ok(_import(isolated_pdf, {"doses": [DOSE_MATCHED], "visits": [_visit()]}, headers), 201)
    assert len(first["dose_items"]) == 1 and len(first["visit_items"]) == 1
    second = assert_ok(_import(isolated_pdf, {"doses": [DOSE_MATCHED], "visits": [_visit()]}, headers), 201)
    assert second["dose_items"] == [] and second["visit_items"] == []
    assert second["dose_duplicates"] == ["소염진통정 (예시)_(0.1g/1정)"]
    assert second["visit_duplicates"] == ["발바닥근막섬유종증"]


def test_import_pdf_skips_empty_rows(isolated_pdf):
    headers = _auth_headers(isolated_pdf, "pdf4")
    body = assert_ok(
        _import(
            isolated_pdf,
            {"doses": [_dose("")], "visits": [_visit(disease_name="", institution="")]},
            headers,
        ),
        201,
    )
    assert body["dose_skipped"] == [1] and body["visit_skipped"] == [1]
    assert body["dose_items"] == [] and body["visit_items"] == []


def test_import_pdf_rejects_bad_payload(isolated_pdf):
    headers = _auth_headers(isolated_pdf, "pdf5")
    assert_error(_import(isolated_pdf, {"doses": [], "visits": []}, headers), 422, "VALIDATION_ERROR")
    assert_error(_import(isolated_pdf, {"doses": [_dose("약", dispense_date="2026-13-40")], "visits": []}, headers), 422, "VALIDATION_ERROR")


def _hospital_dose(name="무코스타정_(0.1g/1정)"):
    """병원 처방 행: 처방기관에 병원이 들어간다."""
    return _dose(name, institution="하늘병원", origin="외래", ingredient_text="레바미피드")


def _pharmacy_dose(name="무코스타정_(0.1g/1정)"):
    """같은 약의 약국 조제 행: 조제기관에 약국이 들어간다."""
    return _dose(name, institution="하늘후문약국", origin="처방조제", ingredient_text="레바미피드")


def test_import_pdf_merges_prescription_and_dispense(isolated_pdf):
    """같은 약의 처방 행·조제 행은 하나로 합쳐 저장한다 (중복 카드 방지)."""
    headers = _auth_headers(isolated_pdf, "pdfmerge1")
    body = assert_ok(
        _import(isolated_pdf, {"doses": [_hospital_dose(), _pharmacy_dose()], "visits": []}, headers),
        201,
    )
    assert len(body["dose_items"]) == 1
    item = body["dose_items"][0]
    assert item["prescriber"] == "하늘병원" and item["dispenser"] == "하늘후문약국"
    assert "외래" in item["origin"] and "처방조제" in item["origin"]
    assert any("합침" in d for d in body["dose_duplicates"])


def test_import_pdf_merged_reimport_is_duplicate(isolated_pdf):
    """합쳐 저장한 약을 같은 파일로 다시 가져오면 새로 만들지 않는다."""
    headers = _auth_headers(isolated_pdf, "pdfmerge2")
    first = assert_ok(
        _import(isolated_pdf, {"doses": [_hospital_dose(), _pharmacy_dose()], "visits": []}, headers),
        201,
    )
    assert len(first["dose_items"]) == 1
    second = assert_ok(
        _import(isolated_pdf, {"doses": [_hospital_dose(), _pharmacy_dose()], "visits": []}, headers),
        201,
    )
    assert second["dose_items"] == []
    assert second["dose_duplicates"] == ["무코스타정_(0.1g/1정)"]


def _hospital_visit():
    return _visit()


def _pharmacy_visit():
    """같은 날짜·상병의 약국 청구 행: 진찰이 아니라 같은 진료의 비용 정보다."""
    return _visit(
        institution="하늘후문약국",
        department="일반의",
        total_cost="16,530",
        benefit_amount="11,630",
        self_cost="4,900",
    )


def test_import_pdf_merges_pharmacy_visit_row(isolated_pdf):
    """같은 날짜·상병의 병원 행·약국 행은 진료 하나로 합친다."""
    headers = _auth_headers(isolated_pdf, "pdfmerge3")
    body = assert_ok(
        _import(
            isolated_pdf,
            {"doses": [], "visits": [_hospital_visit(), _pharmacy_visit()]},
            headers,
        ),
        201,
    )
    assert len(body["visit_items"]) == 1
    assert body["visit_items"][0]["institution"] == "하늘병원"
    assert any("합침" in d for d in body["visit_duplicates"])


def test_import_pdf_requires_login(isolated_pdf):
    assert_error(
        _import(isolated_pdf, {"doses": [DOSE_MATCHED], "visits": []}, {}),
        401,
        "UNAUTHORIZED",
    )


def test_import_pdf_requires_consent(isolated_pdf):
    """동의 버전이 없으면 행을 저장하지 않고 422로 막는다."""
    headers = _auth_headers(isolated_pdf, "pdf6")
    res = isolated_pdf.post(
        "/api/v1/medications/import-pdf",
        json={"doses": [DOSE_MATCHED], "visits": []},
        headers=headers,
    )
    assert_error(res, 422, "VALIDATION_ERROR")


def test_import_pdf_rejects_old_consent(isolated_pdf):
    """바뀐 동의서 버전이면 행을 저장하지 않고 422로 막는다."""
    headers = _auth_headers(isolated_pdf, "pdf7")
    res = isolated_pdf.post(
        "/api/v1/medications/import-pdf",
        json={"doses": [DOSE_MATCHED], "visits": [], "consent_version": "2020-01-01"},
        headers=headers,
    )
    body = assert_error(res, 422, "INVALID_REQUEST")
    assert "동의서" in body["message"]

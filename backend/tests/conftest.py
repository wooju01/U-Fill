"""테스트 설정: DB 없이 mock 모드로 실행한다."""

import os

# 앱을 불러오기 전에 테스트용 설정을 넣는다 (.env보다 우선)
os.environ.update(
    {
        "DATABASE_URL": "postgresql+psycopg://test:test@localhost:5432/test",
        # 부분별 mock은 적지 않으면 실제라, 테스트는 모두 true로 고정한다
        # .env에 예전 이름(USE_MOCK_LLM=false 등)이 있어도 테스트는 항상 mock
        "USE_MOCK_LLM": "true",
        "USE_MOCK_WEB": "true",
        "MOCK_WEB": "true",
        "LLM_BASE_URL": "http://localhost:8080/v1",
        # 로컬 .env의 부분 전환(MOCK_*)이 테스트에 섞이지 않게 모두 mock으로 고정
        "MOCK_LLM": "true",
        "MOCK_EMBEDDING": "true",
        "MOCK_DRUG_DB": "true",
        "MOCK_OCR": "true",
        "MOCK_PHARMACY": "true",
        "MOCK_VISION": "true",
        # 사용자·복약 저장소는 메모리
        "USE_MOCK_DB": "true",
        "EMBEDDING_DIM": "8",
        "REQUEST_TIMEOUT_SECONDS": "1",
        "ENABLE_PLANT": "false",
        "JWT_SECRET_KEY": "test-only-secret-key-for-ufill-0123456789",
        "JWT_EXPIRE_MINUTES": "60",
    }
)

import pytest  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

from app.core.rate_limit import reset_for_tests  # noqa: E402
from app.dependencies import db_status_dep, users_repo_dep  # noqa: E402
from app.main import app  # noqa: E402
from app.repositories.users import InMemoryUsersRepository  # noqa: E402
from app.schemas.common import DISCLAIMER  # noqa: E402


@pytest.fixture(autouse=True)
def _ignore_machine_models_local(monkeypatch, tmp_path_factory):
    """테스트는 이 PC의 models.local.jsonc(기계별 GPU·미리 받기 설정)를 읽지 않는다 — 팀 공용 models.jsonc만 보고 같은 결과가 나오게.
    tmp 경로로 따로 넘긴 기계별 파일은 그대로 읽는다 (그 기능 자체를 보는 테스트)."""
    from app.core import llm_server
    from app.prompts import loader

    original = loader.load_packs
    missing = tmp_path_factory.mktemp("no-local") / "models.local.jsonc"

    def team_only(path=loader.MODELS_FILE, local_path=None):
        if local_path is None and path == loader.MODELS_FILE:
            local_path = missing
        return original(path, local_path)

    monkeypatch.setattr(loader, "load_packs", team_only)
    monkeypatch.setattr(llm_server, "load_packs", team_only)


@pytest.fixture(autouse=True)
def _strict_chat_rules(monkeypatch):
    """채팅 규칙을 푼 스위치(정식 방식, 2026-12-21)(chat_tools/base.LOOSE_RULES)를 테스트에서는 끈다 — 기존 테스트가 예전 규칙을 그대로 확인한다.
    푼 상태는 tests/test_chat_loose.py가 스위치를 켜고 따로 확인한다."""
    from app.services.chat_tools import base as switch

    monkeypatch.setattr(switch, "LOOSE_RULES", False)


@pytest.fixture
def client():
    # DB가 꺼져 있는 상황으로 고정 + 속도 제한 기록 초기화 (테스트끼리 횟수 공유 방지)
    reset_for_tests()
    app.dependency_overrides[db_status_dep] = lambda: False
    with TestClient(app) as c:
        yield c
    app.dependency_overrides.clear()


@pytest.fixture
def auth_headers(client):
    """로그인된 사용자의 Authorization 헤더 (사용자 저장소는 테스트마다 분리)."""
    repo = InMemoryUsersRepository()
    app.dependency_overrides[users_repo_dep] = lambda: repo
    try:
        assert client.post(
            "/api/v1/auth/signup", json={"login_id": "testuser", "password": "hongpass-2026"}
        ).status_code == 201
        res = client.post("/api/v1/auth/login", json={"login_id": "testuser", "password": "hongpass-2026"})
        assert res.status_code == 200
        yield {"Authorization": f"Bearer {res.json()['access_token']}"}
    finally:
        app.dependency_overrides.pop(users_repo_dep, None)


@pytest.fixture
def health_consent(client, auth_headers):
    """건강정보 동의를 마친 사용자 (약 봉투·알약 사진 분석은 동의가 있어야 한다, 2026-12-29).
    이 테스트만 쓰는 빈 동의 저장소·분석 사진 저장소를 쓰고, 분석 사진 저장소를 돌려준다."""
    from app.dependencies import analysis_photos_repo_dep, consents_repo_dep
    from app.repositories.analysis_photos import InMemoryAnalysisPhotosRepository
    from app.repositories.consents import InMemoryConsentFormsRepository, InMemoryConsentsRepository
    from app.services.consents import HEALTH_INFO_KEY

    consents = InMemoryConsentsRepository()
    photos = InMemoryAnalysisPhotosRepository()
    app.dependency_overrides[consents_repo_dep] = lambda: consents
    app.dependency_overrides[analysis_photos_repo_dep] = lambda: photos
    version = InMemoryConsentFormsRepository().get(HEALTH_INFO_KEY).version
    res = client.post(f"/api/v1/consents/{HEALTH_INFO_KEY}", json={"version": version}, headers=auth_headers)
    assert res.status_code == 200, res.text
    yield photos
    app.dependency_overrides.pop(consents_repo_dep, None)
    app.dependency_overrides.pop(analysis_photos_repo_dep, None)


def assert_ok(res, status: int = 200) -> dict:
    """성공 응답이고 안내 문구가 들어 있는지 확인한다."""
    assert res.status_code == status, res.text
    body = res.json()
    assert body["disclaimer"] == DISCLAIMER
    return body


def assert_error(res, status: int, code: str) -> dict:
    """표준 오류 형식인지 확인한다."""
    assert res.status_code == status, res.text
    body = res.json()
    assert set(body) == {"code", "message", "status", "request_id", "details"}
    assert body["code"] == code and body["status"] == status
    return body

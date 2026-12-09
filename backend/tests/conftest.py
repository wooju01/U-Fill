"""테스트 설정: DB 없이 mock 모드로 실행한다."""

import os

# 앱을 불러오기 전에 테스트용 설정을 넣는다 (.env보다 우선)
os.environ.update(
    {
        "DATABASE_URL": "postgresql+psycopg://test:test@localhost:5432/test",
        "USE_MOCK": "true",
        # .env에 예전 이름(USE_MOCK_LLM=false 등)이 있어도 테스트는 항상 mock
        "USE_MOCK_LLM": "true",
        "USE_MOCK_WEB": "true",
        "MOCK_WEB": "true",
        "LLM_BASE_URL": "http://localhost:8080/v1",
        "CHAT_MODEL": "medgemma",
        "EMBED_MODEL": "bge-m3",
        # 로컬 .env의 부분 전환(MOCK_*)이 테스트에 섞이지 않게 모두 mock으로 고정
        "MOCK_LLM": "true",
        "MOCK_EMBEDDING": "true",
        "MOCK_DRUG_DB": "true",
        "EMBEDDING_DIM": "8",
        "REQUEST_TIMEOUT_SECONDS": "1",
        "ENABLE_PLANT": "false",
    }
)

import pytest  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

from app.dependencies import db_status_dep  # noqa: E402
from app.main import app  # noqa: E402
from app.schemas.common import DISCLAIMER  # noqa: E402


@pytest.fixture
def client():
    # DB가 꺼져 있는 상황으로 고정
    app.dependency_overrides[db_status_dep] = lambda: False
    with TestClient(app) as c:
        yield c
    app.dependency_overrides.clear()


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

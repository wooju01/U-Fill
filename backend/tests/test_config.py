from app.core.config import Settings

BASE = dict(
    _env_file=None,
    database_url="postgresql+psycopg://x:x@localhost/x", llm_base_url="",
    embedding_dim=8, request_timeout_seconds=1,
)


import pytest


@pytest.fixture(autouse=True)
def _no_mock_env(monkeypatch):
    """conftest가 넣은 MOCK_* 환경 변수를 빼고 기본값을 본다."""
    for name in ("MOCK_LLM", "USE_MOCK_LLM", "MOCK_EMBEDDING", "MOCK_DRUG_DB", "MOCK_WEB", "USE_MOCK_WEB", "MOCK_OCR", "USE_MOCK"):
        monkeypatch.delenv(name, raising=False)


def test_parts_are_real_unless_marked_mock():
    # USE_MOCK은 없앰: 적지 않은 부분은 실제, true로 적은 부분만 mock
    s = Settings(**BASE)
    assert not any(s.is_mock(p) for p in ("llm", "embedding", "drug_db", "web", "ocr"))
    assert s.mock_parts() == []


def test_embedding_follows_llm_unless_set():
    s = Settings(**BASE, mock_llm=True)
    assert s.is_mock("llm") and s.is_mock("embedding")
    assert Settings(**BASE, mock_llm=True, mock_embedding=False).is_mock("embedding") is False
    assert Settings(**BASE, mock_ocr=True).mock_parts() == ["ocr"]


def test_old_use_mock_is_ignored():
    # 예전 .env에 USE_MOCK=true가 남아 있어도 오류 없이 무시한다
    s = Settings(**BASE, use_mock=True)
    assert s.mock_parts() == []


def test_startup_warns_without_data_go_kr_key():
    from app.main import startup_warnings

    assert any("DATA_GO_KR_API_KEY" in w for w in startup_warnings(Settings(**BASE)))
    assert startup_warnings(Settings(**BASE, mock_web=True)) == []
    assert startup_warnings(Settings(**BASE, data_go_kr_api_key="키")) == []

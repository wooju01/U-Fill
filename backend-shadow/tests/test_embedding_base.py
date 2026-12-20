"""EMBEDDING_BASE_URL 격리 설정 단위 테스트. 비우면 llm_base_url을 쓴다."""

from app.providers import factory


def _settings(base="http://127.0.0.1:8080/v1", emb=""):
    from app.core.config import Settings
    return Settings(
        database_url="postgresql+psycopg://u:p@localhost:5432/db",
        llm_base_url=base,
        embedding_base_url=emb,
        embedding_dim=8,
        jwt_secret_key="test-only-secret-key-for-ufill-0123456789",
        request_timeout_seconds=5,
        mock_llm=False,
        mock_embedding=False,
    )


def test_embedding_defaults_to_llm_router(monkeypatch):
    seen = {}
    monkeypatch.setattr(factory, "LlamaCppEmbedding", lambda *a, **k: seen.setdefault("args", a))
    factory.make_embedding(_settings())
    assert seen["args"][0] == "http://127.0.0.1:8080/v1"


def test_embedding_uses_dedicated_router(monkeypatch):
    seen = {}
    monkeypatch.setattr(factory, "LlamaCppEmbedding", lambda *a, **k: seen.setdefault("args", a))
    factory.make_embedding(_settings(emb="http://127.0.0.1:8082/v1"))
    assert seen["args"][0] == "http://127.0.0.1:8082/v1"

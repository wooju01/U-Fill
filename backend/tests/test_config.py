from app.core.config import Settings

BASE = dict(
    _env_file=None,
    database_url="postgresql+psycopg://x:x@localhost/x", llm_base_url="", chat_model="", embed_model="",
    embedding_dim=8, request_timeout_seconds=1,
)


def test_is_mock_follows_use_mock_unless_overridden():
    s = Settings(**BASE, use_mock=True, mock_llm=None, mock_embedding=False)
    assert s.is_mock("llm") is True
    assert s.is_mock("embedding") is False
    assert Settings(**BASE, use_mock=False, mock_drug_db=None).is_mock("drug_db") is False

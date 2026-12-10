"""llama 서버 자동 실행 (app/core/llm_server.py). 진짜 llama 서버 대신 가짜 스크립트를 띄운다."""

import time

import pytest

from app.core import llm_server
from app.core.config import Settings


def _settings(**kw):
    base = dict(database_url="sqlite://", use_mock=True, llm_base_url="http://localhost:18080/v1",
                chat_model="medgemma", embed_model="bge-m3", embedding_dim=1024)
    return Settings(**{**base, **kw})


@pytest.fixture
def state(tmp_path, monkeypatch):
    script = tmp_path / "start_llm.sh"
    script.write_text('echo "port=$LLM_PORT"\nsleep 5\n')
    monkeypatch.setattr(llm_server, "ROOT", tmp_path)
    monkeypatch.setattr(llm_server, "SCRIPT", script)
    monkeypatch.setattr(llm_server, "STATE_DIR", tmp_path / ".llm")
    monkeypatch.setattr(llm_server, "PID_FILE", tmp_path / ".llm" / "llama-server.pid")
    monkeypatch.setattr(llm_server, "LOG_FILE", tmp_path / ".llm" / "llama-server.log")
    monkeypatch.setattr(llm_server, "is_healthy", lambda url: False)
    yield tmp_path
    llm_server.stop()


def test_root_url_uses_ipv4_for_localhost():
    assert llm_server._root_url("http://localhost:8080/v1") == "http://127.0.0.1:8080"
    assert llm_server._root_url("http://127.0.0.1:8081/v1") == "http://127.0.0.1:8081"


def test_start_runs_script_with_port_and_keeps_pid(state):
    assert llm_server.start(_settings()).startswith("띄움")
    pid = llm_server.running_pid()
    assert pid
    # 띄운 직후 다시 켜져도(--reload) 두 번 띄우지 않는다
    assert llm_server.start(_settings()) == f"켜지는 중 (pid {pid})"
    time.sleep(0.3)
    assert "port=18080" in (state / ".llm" / "llama-server.log").read_text()
    assert llm_server.stop() == f"끔 (pid {pid})" and llm_server.running_pid() is None


def test_start_skips_when_already_healthy(state, monkeypatch):
    monkeypatch.setattr(llm_server, "is_healthy", lambda url: True)
    assert llm_server.start(_settings()) == "이미 떠 있음" and llm_server.running_pid() is None


def test_autostart_only_when_ai_is_real(state):
    llm_server.autostart(_settings())  # USE_MOCK=true → AI를 쓰지 않음
    assert llm_server.running_pid() is None
    llm_server.autostart(_settings(mock_llm=False))
    assert llm_server.running_pid()


def test_stop_without_our_server(state):
    assert "없음" in llm_server.stop()

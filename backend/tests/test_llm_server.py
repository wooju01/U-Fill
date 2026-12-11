"""llama 서버 자동 실행 (app/core/llm_server.py). 진짜 llama 서버 대신 가짜 스크립트를 띄운다."""

import time

import pytest

from app.core import llm_server
from app.core.config import Settings


def _settings(**kw):
    base = dict(database_url="sqlite://", mock_llm=True, llm_base_url="http://localhost:18080/v1",
                chat_model="medgemma", embed_model="bge-m3", embedding_dim=1024, llm_preload_extra="")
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
    monkeypatch.setattr(llm_server, "READY_FILE", tmp_path / ".llm" / "models-ready")
    monkeypatch.setattr(llm_server, "PRESETS", tmp_path / "llm-models.ini")
    monkeypatch.setattr(llm_server, "is_healthy", lambda url: False)
    monkeypatch.setattr(llm_server, "POLL_SECONDS", 0)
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


def test_autostart_only_when_ai_is_real(state, monkeypatch):
    preloads = []
    monkeypatch.setattr(llm_server, "_preload_in_background", preloads.append)
    llm_server.autostart(_settings())  # MOCK_LLM=true(임베딩도 따름) → AI를 쓰지 않음
    assert llm_server.running_pid() is None and preloads == []
    llm_server.autostart(_settings(mock_llm=False))
    # 띄운 뒤 기본 모델 미리 올리기를 뒤에서 시작한다
    assert llm_server.running_pid() and len(preloads) == 1


def test_stop_without_our_server(state):
    assert "없음" in llm_server.stop()


class _FakeRouter:
    """llama 라우터의 /models·/models/load 흉내. load를 받으면 loading을 몇 번 보인 뒤 loaded (받는 중을 흉내)."""

    def __init__(self, states: dict[str, str], fail: set[str] = frozenset()):
        self.states, self.fail, self.loads, self.ticks = dict(states), set(fail), [], {}

    def get(self, url, timeout=None):
        for model, left in list(self.ticks.items()):
            if left == 0:
                self.states[model] = "unloaded" if model in self.fail else "loaded"
                del self.ticks[model]
            else:
                self.ticks[model] = left - 1
        data = [{"id": m, "status": {"value": v}} for m, v in self.states.items()]
        return type("R", (), {"json": lambda _self: {"data": data}})()

    def post(self, url, json=None, timeout=None):
        model = json["model"]
        self.loads.append(model)
        self.states[model] = "loading"
        self.ticks[model] = 2


@pytest.fixture
def router(state, monkeypatch):
    monkeypatch.setattr(llm_server, "is_healthy", lambda url: True)

    def make(states, fail=()):
        fake = _FakeRouter(states, set(fail))
        monkeypatch.setattr(llm_server.httpx, "get", fake.get)
        monkeypatch.setattr(llm_server.httpx, "post", fake.post)
        return fake

    return make


def test_preload_downloads_missing_models_once(router, state):
    fake = router({"bge-m3": "unloaded", "medgemma": "unloaded"})
    settings = _settings(mock_llm=False, mock_embedding=False)
    assert llm_server.preload(settings) == "준비됨: bge-m3, medgemma"
    # 임베딩 먼저, 채팅 모델을 마지막에 (첫 질문을 바로 받게)
    assert fake.loads == ["bge-m3", "medgemma"]
    # --reload로 다시 켜져도 다시 하지 않는다
    assert llm_server.preload(settings) == "이미 준비됨" and fake.loads == ["bge-m3", "medgemma"]
    # 프리셋 파일이 바뀌면 다시 확인한다
    (state / "llm-models.ini").write_text("[medgemma]\n")
    fake.states = {"bge-m3": "unloaded", "medgemma": "loaded"}
    assert llm_server.preload(settings) == "준비됨: bge-m3, medgemma"
    assert fake.loads == ["bge-m3", "medgemma", "bge-m3"]


def test_preload_waits_for_model_already_loading(router):
    # 앞서 켜진 백엔드가 받기 시작한 모델은 다시 요청하지 않고 기다린다
    fake = router({"bge-m3": "loaded", "medgemma": "loading"})
    fake.ticks["medgemma"] = 1
    assert llm_server.preload(_settings(mock_llm=False, mock_embedding=False)) == "준비됨: bge-m3, medgemma"
    assert fake.loads == []


def test_preload_reports_failure_and_retries_next_time(router, state):
    fake = router({"bge-m3": "unloaded", "medgemma": "unloaded"}, fail={"medgemma"})
    settings = _settings(mock_llm=False, mock_embedding=False)
    assert llm_server.preload(settings) == "준비 못 함: medgemma"
    assert not (state / ".llm" / "models-ready").exists()
    # 프리셋에 없는 이름이면 요청하지 않는다
    router({"bge-m3": "loaded"})
    assert llm_server.preload(settings) == "준비 못 함: medgemma"


def test_preload_skips_mock_parts(router):
    fake = router({"bge-m3": "unloaded", "medgemma": "unloaded"})
    assert llm_server.preload(_settings(mock_llm=False, mock_embedding=True)) == "준비됨: medgemma"
    assert fake.loads == ["medgemma"]
    assert llm_server.preload(_settings()) == "mock이라 건너뜀"


def test_preload_extra_models_before_default_chat(router):
    """LLM_PRELOAD_EXTRA(예: medgemma2)도 받아 두고, 기본 채팅 모델을 마지막에 올려 메모리에 남긴다. 기본 모델과 같은 이름은 한 번만."""
    fake = router({"bge-m3": "unloaded", "medgemma": "unloaded", "medgemma2": "unloaded"})
    settings = _settings(mock_llm=False, mock_embedding=False, llm_preload_extra="medgemma2, medgemma")
    assert llm_server.preload(settings) == "준비됨: bge-m3, medgemma2, medgemma"
    assert fake.loads == ["bge-m3", "medgemma2", "medgemma"]
    # 채팅이 mock이면 추가 채팅 모델도 받지 않는다
    fake2 = router({"bge-m3": "unloaded", "medgemma2": "unloaded"})
    assert llm_server.preload(_settings(mock_llm=True, mock_embedding=False, llm_preload_extra="medgemma2")) == "준비됨: bge-m3"
    assert fake2.loads == ["bge-m3"]

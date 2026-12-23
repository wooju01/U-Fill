"""llama 서버 자동 실행 (app/core/llm_server.py). 진짜 llama 서버 대신 가짜 스크립트를 띄운다."""

import os
import shutil
import time

import pytest

from app.core import llm_server
from app.core.config import Settings


def _settings(**kw):
    base = dict(database_url="sqlite://", mock_llm=True, llm_base_url="http://localhost:18080/v1",
                embedding_dim=1024)
    return Settings(**{**base, **kw})


@pytest.fixture
def state(tmp_path, monkeypatch):
    script = tmp_path / "start_llm.sh"
    script.write_text('echo "port=$LLM_PORT"\nsleep 5\n')
    # 모델 묶음 파일은 테스트가 바꿀 때 만든다 (바뀌기 전 mtime=0, 바뀐 뒤 0이 아님)
    monkeypatch.setattr(llm_server, "ROOT", tmp_path)
    monkeypatch.setattr(llm_server, "SCRIPT", script)
    monkeypatch.setattr(llm_server, "STATE_DIR", tmp_path / ".llm")
    monkeypatch.setattr(llm_server, "PID_FILE", tmp_path / ".llm" / "llama-server.pid")
    monkeypatch.setattr(llm_server, "LOG_FILE", tmp_path / ".llm" / "llama-server.log")
    monkeypatch.setattr(llm_server, "READY_FILE", tmp_path / ".llm" / "models-ready")
    monkeypatch.setattr(llm_server, "MODELS_FILE", tmp_path / "models.jsonc")
    monkeypatch.setattr(llm_server, "PRESETS", tmp_path / "llm-models.ini")
    monkeypatch.setattr(llm_server, "MODELS_LOCAL_FILE", tmp_path / "models.local.jsonc")
    monkeypatch.setattr(llm_server, "is_healthy", lambda url: False)
    monkeypatch.setattr(llm_server, "POLL_SECONDS", 0)
    monkeypatch.setattr(shutil, "which", lambda exe: "/가짜/llama-server")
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
    monkeypatch.setattr(llm_server, "_ensure_in_background", preloads.append)
    llm_server.autostart(_settings())  # MOCK_LLM=true(임베딩도 따름) → AI를 쓰지 않음
    assert llm_server.running_pid() is None and preloads == []
    llm_server.autostart(_settings(mock_llm=False))
    # 띄운 뒤 기본 모델 조절·미리 올리기를 뒤에서 시작한다
    assert llm_server.running_pid() and len(preloads) == 1


def test_autostart_exits_without_llama_binary(state, monkeypatch):
    """서버가 꺼져 있는데 실행 파일도 없으면 안내만 남기고 끝낸다."""
    monkeypatch.setattr(shutil, "which", lambda exe: None)
    with pytest.raises(SystemExit, match="llama-server가 없음"):
        llm_server.autostart(_settings(mock_llm=False, mock_embedding=False))


def test_autostart_waits_for_models_when_asked(state, monkeypatch):
    """wait_for_models=true면 모델 조절까지 다 끝낸 뒤 돌아오고, 뒤에서 받지 않는다."""
    calls = []
    monkeypatch.setattr(llm_server, "ensure", lambda settings: calls.append("ensure") or "준비됨")
    monkeypatch.setattr(llm_server, "_ensure_in_background", lambda settings: calls.append("background"))
    llm_server.autostart(_settings(mock_llm=False, mock_embedding=False), True)
    assert calls == ["ensure"]


def test_ensure_in_background_runs_ensure(state, monkeypatch):
    """뒤에서 돌 때도 조절까지 함께 한다 (preload만이 아님)."""
    calls = []
    monkeypatch.setattr(llm_server, "ensure", lambda settings: calls.append("ensure") or "준비됨")
    llm_server._ensure_in_background(_settings(mock_llm=False, mock_embedding=False))
    deadline = time.monotonic() + 5
    while not calls and time.monotonic() < deadline:
        time.sleep(0.05)
    assert calls == ["ensure"]


def _ready_setup(state, monkeypatch):
    """ensure 캐시 테스트용: 모델 목록은 m1 하나로 고정한다."""
    monkeypatch.setattr(llm_server, "preload_order", lambda *a: ["m1"])
    monkeypatch.setattr(llm_server, "load_packs", lambda *a, **k: {})
    return _settings(mock_llm=False, mock_embedding=False)


def test_ensure_skips_tune_and_preload_when_ready(state, monkeypatch):
    """준비됐으면(표시+실제 로드) 조절·올리기를 통째로 건너뛴다."""
    settings = _ready_setup(state, monkeypatch)
    calls = []
    monkeypatch.setattr(llm_server, "_ready_ok", lambda *a, **k: True)
    monkeypatch.setattr(llm_server, "tune", lambda *a, **k: calls.append("tune") or "t")
    monkeypatch.setattr(llm_server, "_preload_inner",
                        lambda *a, **k: calls.append("inner") or ("p", []))
    assert llm_server.ensure(settings) == "이미 준비됨"
    assert calls == []


def test_ready_ok_needs_loaded_models(router, state):
    """표시가 맞아도 라우터에 안 올라가 있으면 False."""
    settings = _settings(mock_llm=False, mock_embedding=False)
    (state / ".llm").mkdir(exist_ok=True)
    (state / ".llm" / "models-ready").write_text(llm_server._ready_key(settings, ["m1"]))
    router({"m1": "unloaded"})
    assert llm_server._ready_ok(settings, ["m1"]) is False
    router({"m1": "loaded"})
    assert llm_server._ready_ok(settings, ["m1"]) is True


def test_ready_ok_checks_last_model_only(router, state):
    """--models-max 1이라 마지막(기본 채팅)만 상주한다. 앞이 비어도 준비됨."""
    settings = _settings(mock_llm=False, mock_embedding=False)
    (state / ".llm").mkdir(exist_ok=True)
    (state / ".llm" / "models-ready").write_text(llm_server._ready_key(settings, ["m1", "m2"]))
    router({"m1": "unloaded", "m2": "loaded"})
    assert llm_server._ready_ok(settings, ["m1", "m2"]) is True
    router({"m1": "loaded", "m2": "unloaded"})
    assert llm_server._ready_ok(settings, ["m1", "m2"]) is False


def test_ensure_reloads_when_router_empty_despite_ready(router, state, monkeypatch):
    """표시는 맞는데 라우터가 비었으면(재부팅 뒤) 조절·올리기를 돌린다."""
    settings = _ready_setup(state, monkeypatch)
    (state / ".llm").mkdir(exist_ok=True)
    (state / ".llm" / "models-ready").write_text(llm_server._ready_key(settings, ["m1"]))
    router({"m1": "unloaded"})
    calls = []
    monkeypatch.setattr(llm_server, "tune", lambda *a, **k: calls.append("tune") or "t")
    monkeypatch.setattr(llm_server, "_preload_inner",
                        lambda *a, **k: calls.append("inner") or ("p", []))
    assert llm_server.ensure(settings) == "t\np"
    assert calls == ["tune", "inner"]


def test_ensure_tunes_and_preloads_when_not_ready(state, monkeypatch):
    """READY 표시가 안 맞으면 조절부터 돌린다."""
    settings = _ready_setup(state, monkeypatch)
    calls = []
    monkeypatch.setattr(llm_server, "tune", lambda *a, **k: calls.append("tune") or "t")
    monkeypatch.setattr(llm_server, "_preload_inner",
                        lambda *a, **k: calls.append("inner") or ("p", []))
    assert llm_server.ensure(settings) == "t\np"
    assert calls == ["tune", "inner"]


def test_ensure_retries_after_dropping_failed(state, monkeypatch, caplog):
    """낡은 조절값으로 실패하면 버리고 같은 실행에서 다시 잰다."""
    import logging

    settings = _ready_setup(state, monkeypatch)
    (state / "models.local.jsonc").write_text(
        '{"models": {"m1": {"server": {"options": {"n-gpu-layers": 16}}}}}')
    tunes = []
    monkeypatch.setattr(llm_server, "tune", lambda *a, **k: tunes.append(1) or "t")
    loads = iter([("준비 못 함: m1", ["m1"]), ("준비됨: m1", [])])
    monkeypatch.setattr(llm_server, "_preload_inner", lambda *a, **k: next(loads))
    with caplog.at_level(logging.INFO, logger="app.core.llm_server"):
        assert llm_server.ensure(settings) == "t\nt\n준비됨: m1"
    assert tunes == [1, 1]
    assert "m1" not in llm_server._read_local().get("models", {})
    assert "다시 조절" in caplog.text


def test_tune_ignores_local_when_ram_changes(state, monkeypatch, caplog):
    """기계 메모리가 바뀌면 기록된 조절값을 무시하고 다시 잰다."""
    import json
    import logging

    (state / "models.local.jsonc").write_text(
        '{"system": {"ram_total": 1}, "models": {"m1": {"server": {"options": {"n-gpu-layers": 8}}}}}')
    monkeypatch.setattr(llm_server, "_system_ram_total", lambda: 2 * 1024 ** 3)
    monkeypatch.setattr(llm_server, "preload_order", lambda: ["m1"])
    monkeypatch.setattr(llm_server, "load_packs", _tune_packs)
    monkeypatch.setattr(llm_server, "_restart", lambda settings: True)
    monkeypatch.setattr(llm_server, "_ensure_model", lambda root, model: True)
    with caplog.at_level(logging.INFO, logger="app.core.llm_server"):
        assert llm_server.tune(_settings(mock_llm=False, mock_embedding=False)) == "m1: 전부 GPU로"
    assert "달라짐" in caplog.text
    saved = json.loads((state / "models.local.jsonc").read_text())
    assert saved["models"]["m1"]["server"]["options"]["n-gpu-layers"] == 999
    assert saved["system"]["ram_total"] == 2 * 1024 ** 3


def test_ensure_skips_tune_when_all_mock(state, monkeypatch):
    """전부 mock이면 조절도 안 한다."""
    monkeypatch.setattr(llm_server, "preload_order", lambda *a: ["m1"])
    monkeypatch.setattr(llm_server, "load_packs", lambda *a, **k: {})
    calls = []
    monkeypatch.setattr(llm_server, "tune", lambda *a, **k: calls.append("tune") or "t")
    assert llm_server.ensure(_settings()) == "mock이라 건너뜀"
    assert calls == []


def test_tune_saves_full_gpu_and_skips_next_time(state, monkeypatch):
    """999로 된 값도 남겨 다음부터 건너뛴다."""
    import json

    monkeypatch.setattr(llm_server, "preload_order", lambda: ["m1"])
    monkeypatch.setattr(llm_server, "load_packs", _tune_packs)
    restarts = []
    monkeypatch.setattr(llm_server, "_restart", lambda settings: restarts.append(1) or True)
    monkeypatch.setattr(llm_server, "_ensure_model", lambda root, model: True)
    assert llm_server.tune(_settings(mock_llm=False, mock_embedding=False)) == "m1: 전부 GPU로"
    saved = json.loads((state / "models.local.jsonc").read_text())
    assert saved["models"]["m1"]["server"]["options"]["n-gpu-layers"] == 999
    assert llm_server.tune(_settings(mock_llm=False, mock_embedding=False)) == "m1: 이미 조절됨"
    assert restarts == [1]


def test_stop_without_our_server(state):
    assert "없음" in llm_server.stop()


def test_start_windows_launches_llama_server_detached(state, monkeypatch):
    """Windows: start_llm.ps1과 같은 인자로 llama-server를 콘솔 없이 떼어 띄운다."""
    import shutil

    monkeypatch.setattr(os, "name", "nt")
    monkeypatch.setattr(shutil, "which", lambda exe: "C:\\llama\\llama-server.exe" if exe == "llama-server" else None)
    calls = []

    class FakeProc:
        pid = 4242

    def fake_popen(args, **kw):
        calls.append((args, kw))
        return FakeProc()

    monkeypatch.setattr(llm_server.subprocess, "Popen", fake_popen)
    monkeypatch.setattr(llm_server, "_alive", lambda pid: pid == 4242)
    assert llm_server.start(_settings()).startswith("띄움")
    (args, kw), = calls
    assert args[:5] == ["C:\\llama\\llama-server.exe", "--models-preset", str(state / "llm-models.ini"),
                        "--models-max", "1"]
    assert args[-4:] == ["--host", "127.0.0.1", "--port", "18080"]
    assert kw["creationflags"] == 0x00000008 | 0x00020000  # DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
    assert kw["stdout"] is not None and kw["stderr"] == llm_server.subprocess.STDOUT
    assert llm_server.running_pid() == 4242
    (state / ".llm" / "llama-server.pid").unlink()  # 가짜 pid가 teardown의 stop()까지 남지 않게


def test_start_windows_without_llama_server(state, monkeypatch):
    import shutil

    monkeypatch.setattr(os, "name", "nt")
    monkeypatch.setattr(shutil, "which", lambda exe: None)
    assert "llama-server가 없음" in llm_server.start(_settings())
    assert llm_server.running_pid() is None


def test_alive_windows_uses_process_handle(monkeypatch):
    """Windows: 핸들이 열리면 살아 있음, 없으면 죽음(접근 거부는 살아 있음)."""
    import ctypes

    monkeypatch.setattr(os, "name", "nt")

    class FakeKernel32:
        def OpenProcess(self, access, inherit, pid):
            self.opened = pid
            return 1234 if pid == 4242 else 0

        def CloseHandle(self, handle):
            pass

        def GetLastError(self):
            return 2 if self.opened == 9999 else 5

    fake = FakeKernel32()
    monkeypatch.setattr(ctypes, "windll", type("W", (), {"kernel32": fake})(), raising=False)
    assert llm_server._alive(4242) is True
    assert llm_server._alive(9999) is False
    fake.opened = 7777
    assert llm_server._alive(7777) is True


def test_stop_windows_kills_process_tree(state, monkeypatch):
    """Windows: SIGTERM 대신 taskkill /T /F로 자식(모델별 서버)까지 끈다."""
    monkeypatch.setattr(os, "name", "nt")
    (state / ".llm").mkdir(exist_ok=True)
    (state / ".llm" / "llama-server.pid").write_text("4242")
    monkeypatch.setattr(llm_server, "_alive", lambda pid: True)
    runs = []
    monkeypatch.setattr(llm_server.subprocess, "run",
                        lambda *a, **k: runs.append((a, k)) or type("R", (), {"returncode": 0})())
    assert llm_server.stop() == "끔 (pid 4242)"
    (a, k), = runs
    assert a[0] == ["taskkill", "/PID", "4242", "/T", "/F"]
    assert llm_server.running_pid() is None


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
    assert llm_server.preload(settings, ["bge-m3", "medgemma"]) == "준비됨: bge-m3, medgemma"
    # 임베딩 먼저, 채팅 모델을 마지막에 (첫 질문을 바로 받게)
    assert fake.loads == ["bge-m3", "medgemma"]
    # --reload로 다시 켜져도 다시 하지 않는다
    assert llm_server.preload(settings, ["bge-m3", "medgemma"]) == "이미 준비됨" and fake.loads == ["bge-m3", "medgemma"]
    # 모델 묶음 파일이 바뀌면 다시 확인한다
    (state / "models.jsonc").write_text('{"default_chat": "medgemma", "default_embedding": "bge-m3", "models": {}}')
    fake.states = {"bge-m3": "unloaded", "medgemma": "loaded"}
    assert llm_server.preload(settings, ["bge-m3", "medgemma"]) == "준비됨: bge-m3, medgemma"
    assert fake.loads == ["bge-m3", "medgemma", "bge-m3"]


def test_preload_waits_for_model_already_loading(router):
    # 앞서 켜진 백엔드가 받기 시작한 모델은 다시 요청하지 않고 기다린다
    fake = router({"bge-m3": "loaded", "medgemma": "loading"})
    fake.ticks["medgemma"] = 1
    assert llm_server.preload(_settings(mock_llm=False, mock_embedding=False), ["bge-m3", "medgemma"]) == "준비됨: bge-m3, medgemma"
    assert fake.loads == []


def test_preload_reports_failure_and_retries_next_time(router, state):
    fake = router({"bge-m3": "unloaded", "medgemma": "unloaded"}, fail={"medgemma"})
    settings = _settings(mock_llm=False, mock_embedding=False)
    assert llm_server.preload(settings, ["bge-m3", "medgemma"]) == "준비 못 함: medgemma"
    assert not (state / ".llm" / "models-ready").exists()
    # 목록에 없는 이름이면 요청하지 않는다
    router({"bge-m3": "loaded"})
    assert llm_server.preload(settings, ["bge-m3", "medgemma"]) == "준비 못 함: medgemma"


def test_preload_skips_mock_parts(router):
    fake = router({"bge-m3": "unloaded", "medgemma": "unloaded"})
    assert llm_server.preload(_settings(mock_llm=False, mock_embedding=True), ["bge-m3", "medgemma"]) == "준비됨: medgemma"
    assert fake.loads == ["medgemma"]
    assert llm_server.preload(_settings(), ["bge-m3", "medgemma"]) == "mock이라 건너뜀"


def test_preload_extra_models_before_default_chat(router):
    """같이 쓰는 채팅 모델도 받아 두고, 기본 채팅 모델을 마지막에 올려 메모리에 남긴다. 같은 이름은 한 번만."""
    fake = router({"bge-m3": "unloaded", "medgemma": "unloaded", "medgemma2": "unloaded"})
    settings = _settings(mock_llm=False, mock_embedding=False)
    assert llm_server.preload(settings, ["bge-m3", "medgemma2", "medgemma"]) == "준비됨: bge-m3, medgemma2, medgemma"
    assert fake.loads == ["bge-m3", "medgemma2", "medgemma"]
    # 채팅이 mock이면 추가 채팅 모델도 받지 않는다
    fake2 = router({"bge-m3": "unloaded", "medgemma2": "unloaded"})
    assert llm_server.preload(_settings(mock_llm=True, mock_embedding=False), ["bge-m3", "medgemma2"]) == "준비됨: bge-m3"
    assert fake2.loads == ["bge-m3"]


def test_ensure_model_reports_progress_while_waiting(router, monkeypatch, caplog):
    import logging

    fake = router({"m": "loading"})
    fake.ticks["m"] = 3
    monkeypatch.setattr(llm_server, "HEARTBEAT_SECONDS", 0)
    with caplog.at_level(logging.INFO, logger="app.core.llm_server"):
        assert llm_server._ensure_model("http://x", "m") is True
    assert "모델 'm' 준비 중" in caplog.text


def test_preload_default_follows_models_jsonc(router):
    """목록을 비우면 models.jsonc 순서(임베딩 → 같이 쓰는 모델 → 기본 채팅)대로 받는다."""
    from app.prompts.loader import preload_order

    # 기본 채팅 모델(medgemma2, 2026-12-18부터)은 preload가 있어도 맨 뒤 — 메모리에 남아 첫 질문을 바로 받게
    assert preload_order() == ["bge-m3", "surya", "qwen-vl", "medgemma2"]
    fake = router({"bge-m3": "unloaded", "medgemma": "unloaded", "medgemma2": "unloaded", "surya": "unloaded", "qwen-vl": "unloaded"})
    settings = _settings(mock_llm=False, mock_embedding=False)
    assert llm_server.preload(settings) == "준비됨: bge-m3, surya, qwen-vl, medgemma2"
    assert fake.loads == ["bge-m3", "surya", "qwen-vl", "medgemma2"]


def _tune_packs():
    import copy

    return copy.deepcopy({
        "m1": {"server": {"options": {"hf-repo": "o/m:Q4", "c": 1, "gpu": True}}},
        "m2": {"server": {"options": {"hf-repo": "o/m:Q4", "c": 1}}},
    })


def test_tune_steps_down_and_saves_local(state, monkeypatch):
    import json
    import re

    monkeypatch.setattr(llm_server, "preload_order", lambda: ["m1"])
    monkeypatch.setattr(llm_server, "load_packs", _tune_packs)
    monkeypatch.setattr(llm_server, "_restart", lambda settings: True)

    def fake_ensure(root, model):
        layers = int(re.search(r"n-gpu-layers = (\d+)", llm_server.PRESETS.read_text()).group(1))
        return layers <= 16

    monkeypatch.setattr(llm_server, "_ensure_model", fake_ensure)
    out = llm_server.tune(_settings(mock_llm=False, mock_embedding=False))
    assert out == "m1: 16개 레이어로 조절됨"
    saved = json.loads((state / "models.local.jsonc").read_text())
    assert saved["models"]["m1"]["server"]["options"]["n-gpu-layers"] == 16


def test_tune_logs_each_attempt(state, monkeypatch, caplog):
    """조절 과정을 로그에 남긴다 (999 시도 → 실패 → 32 시도 …)."""
    import logging
    import re

    monkeypatch.setattr(llm_server, "preload_order", lambda: ["m1"])
    monkeypatch.setattr(llm_server, "load_packs", _tune_packs)
    monkeypatch.setattr(llm_server, "_restart", lambda settings: True)

    def fake_ensure(root, model):
        layers = int(re.search(r"n-gpu-layers = (\d+)", llm_server.PRESETS.read_text()).group(1))
        return layers <= 16

    monkeypatch.setattr(llm_server, "_ensure_model", fake_ensure)
    with caplog.at_level(logging.INFO, logger="app.core.llm_server"):
        assert llm_server.tune(_settings(mock_llm=False, mock_embedding=False)) == "m1: 16개 레이어로 조절됨"
    assert "GPU 레이어 999 시도" in caplog.text
    assert "레이어 999 실패 → 낮춰서 다시 시도" in caplog.text
    assert "GPU 레이어 32 시도" in caplog.text
    assert "GPU 레이어 16 시도" in caplog.text


def test_model_processes_lists_router_children(state, monkeypatch):
    """라우터 자식만 --alias로 골라 pid·RSS를 돌려준다."""
    class R:
        returncode = 0
        stdout = (
            "  100     1   1000   2000 10:00 llama-server --models-preset x --port 8080\n"
            "  101   100 204800 409600 00:30 llama-server --alias m1 --port 0\n"
            "  102    50   1000   2000 00:01 something else\n"
            "  103   100   1000   2000 00:01 llama-server --port 0\n"  # alias 없음
        )

    monkeypatch.setattr(llm_server.subprocess, "run", lambda *a, **k: R())
    monkeypatch.setattr(llm_server, "running_pid", lambda: 100)
    assert llm_server.model_processes() == {
        "m1": {"pid": 101, "rss_mb": 200, "vsz_mb": 400, "etime": "00:30"}}
    assert llm_server.children() == "m1: pid 101, RSS 200MB"
    monkeypatch.setattr(llm_server, "running_pid", lambda: None)
    assert llm_server.model_processes() == {}
    assert llm_server.children() == "실행 중인 모델 없음"


def test_ensure_logs_peak_rss(router, monkeypatch, caplog):
    """실패할 때 자식이 먹던 최대 RSS를 함께 남긴다."""
    import logging

    calls = {"n": 0}

    def get(url, timeout=None):
        calls["n"] += 1
        value = "loading" if calls["n"] <= 2 else "unloaded"
        status = {"value": value}
        if value == "unloaded":
            status["failed"] = True
        return type("R", (), {"json": lambda _self: {"data": [{"id": "m", "status": status}]}})()

    def post(url, json=None, timeout=None):
        return type("R", (), {"status_code": 200, "text": "ok"})()

    monkeypatch.setattr(llm_server.httpx, "get", get)
    monkeypatch.setattr(llm_server.httpx, "post", post)
    monkeypatch.setattr(llm_server, "model_processes",
                        lambda *a, **k: {"m": {"pid": 5, "rss_mb": 1234, "vsz_mb": 2000, "etime": "00:01"}})
    with caplog.at_level(logging.WARNING, logger="app.core.llm_server"):
        assert llm_server._ensure_model("http://x", "m") is False
    assert "최대 RSS 1234MB" in caplog.text


def test_tune_skips_tuned_and_cpu_models(state, monkeypatch):
    (state / "models.local.jsonc").write_text('{"models": {"m1": {"server": {"options": {"n-gpu-layers": 8}}}}}')
    monkeypatch.setattr(llm_server, "preload_order", lambda: ["m1", "m2"])
    monkeypatch.setattr(llm_server, "load_packs", _tune_packs)

    def no_restart(settings):
        raise AssertionError("서버를 건드리면 안 됨")

    monkeypatch.setattr(llm_server, "_restart", no_restart)
    out = llm_server.tune(_settings(mock_llm=False, mock_embedding=False))
    assert out == "m1: 이미 조절됨\nm2: CPU만"


def test_tune_reports_missing_local_file(state, monkeypatch):
    import copy

    monkeypatch.setattr(llm_server, "preload_order", lambda: ["m3"])
    packs = {"m3": {"server": {"options": {"file-path": "/없음/model.gguf", "c": 1, "gpu": True}}}}
    monkeypatch.setattr(llm_server, "load_packs", lambda: copy.deepcopy(packs))
    out = llm_server.tune(_settings(mock_llm=False, mock_embedding=False))
    assert out == "m3: 파일 없음"


def test_ensure_waits_for_other_loading_before_post(router, monkeypatch, caplog):
    """a. 다른 모델이 loading 중이면 끝난 뒤 load를 요청하고 성공한다."""
    import logging

    fake = router({"bge-m3": "unloaded", "medgemma2": "loading"})
    fake.ticks["medgemma2"] = 4
    seen = {}

    def post(url, json=None, timeout=None):
        # load 요청 시점에는 다른 모델 로딩이 끝나 있어야 한다
        seen["medgemma2"] = fake.states.get("medgemma2")
        return fake.post(url, json=json, timeout=timeout)

    monkeypatch.setattr(llm_server.httpx, "post", post)
    with caplog.at_level(logging.INFO, logger="app.core.llm_server"):
        assert llm_server._ensure_model("http://x", "bge-m3") is True
    assert fake.loads == ["bge-m3"]
    assert seen["medgemma2"] != "loading"
    assert "medgemma2" in caplog.text and "기다림" in caplog.text


def test_ensure_retries_after_limit_error(router, monkeypatch):
    """b. POST가 model limit reached로 한 번 거부돼도 다시 요청해 성공한다."""
    fake = router({"bge-m3": "unloaded", "medgemma2": "loading"})
    fake.ticks["medgemma2"] = 4
    calls: list[str] = []

    def post(url, json=None, timeout=None):
        calls.append(json["model"])
        if len(calls) == 1:
            # 겹침 거부 흉내: 상태는 그대로 두고 500만 돌려준다
            return type("R", (), {"status_code": 500, "text": "model limit reached, try again later"})()
        fake.states[json["model"]] = "loading"
        fake.ticks[json["model"]] = 1
        return type("R", (), {"status_code": 200, "text": "ok"})()

    monkeypatch.setattr(llm_server.httpx, "post", post)
    assert llm_server._ensure_model("http://x", "bge-m3") is True
    assert calls == ["bge-m3", "bge-m3"]


def test_ensure_fails_after_60s_quiet_unloaded(router, monkeypatch):
    """c. 아무것도 로딩 중이 아닌데 대상이 60초 넘게 unloaded면 기존처럼 실패한다."""
    fake = router({"m": "unloaded"})

    def post(url, json=None, timeout=None):
        fake.loads.append(json["model"])  # 받아도 loading에 안 들어가는 상황 흉내
        return type("R", (), {"status_code": 200, "text": "ok"})()

    monkeypatch.setattr(llm_server.httpx, "post", post)
    now = [1000.0]

    def fake_clock():
        value = now[0]
        now[0] += 30.0
        return value

    monkeypatch.setattr(llm_server.time, "monotonic", fake_clock)
    assert llm_server._ensure_model("http://x", "m") is False
    assert fake.loads == ["m"]


def test_ensure_fails_fast_on_router_failed_flag(router, monkeypatch, caplog):
    """e. loading 뒤 unloaded+failed면 60초를 기다리지 않고 바로 실패한다."""
    import logging

    calls = {"n": 0}

    def get(url, timeout=None):
        calls["n"] += 1
        value = "loading" if calls["n"] <= 2 else "unloaded"
        status = {"value": value}
        if value == "unloaded":
            status["failed"] = True  # 라우터가 자식 실패를 알림
        return type("R", (), {"json": lambda _self: {"data": [{"id": "m", "status": status}]}})()

    def post(url, json=None, timeout=None):
        return type("R", (), {"status_code": 200, "text": "ok"})()

    monkeypatch.setattr(llm_server.httpx, "get", get)
    monkeypatch.setattr(llm_server.httpx, "post", post)
    started = time.monotonic()
    with caplog.at_level(logging.WARNING, logger="app.core.llm_server"):
        assert llm_server._ensure_model("http://x", "m") is False
    assert time.monotonic() - started < 10
    assert "라우터가 실패를 알림" in caplog.text


def test_ensure_ignores_failed_flag_without_loading(router, monkeypatch, caplog):
    """f. loading을 본 적 없는 failed 표시는 낡은 것으로 보고 60초 규칙을 따른다."""
    import logging

    def get(url, timeout=None):
        return type("R", (), {"json": lambda _self: {
            "data": [{"id": "m", "status": {"value": "unloaded", "failed": True}}]}})()

    loads = []

    def post(url, json=None, timeout=None):
        loads.append(json["model"])
        return type("R", (), {"status_code": 200, "text": "ok"})()

    monkeypatch.setattr(llm_server.httpx, "get", get)
    monkeypatch.setattr(llm_server.httpx, "post", post)
    now = [1000.0]

    def fake_clock():
        value = now[0]
        now[0] += 30.0
        return value

    monkeypatch.setattr(llm_server.time, "monotonic", fake_clock)
    with caplog.at_level(logging.WARNING, logger="app.core.llm_server"):
        assert llm_server._ensure_model("http://x", "m") is False
    assert loads == ["m"]
    assert "라우터가 실패를 알림" not in caplog.text
    assert "올리지 못함" in caplog.text


def test_ensure_loaded_and_missing_kept(router):
    """d. 이미 loaded면 바로 True, 목록에 없으면 경고 후 False."""
    fake = router({"a": "loaded"})
    assert llm_server._ensure_model("http://x", "a") is True
    assert fake.loads == []
    fake2 = router({"a": "loaded"})
    assert llm_server._ensure_model("http://x", "없음") is False
    assert fake2.loads == []


class _Stopping:
    """watch 반복을 정해진 횟수만 돌리는 가짜 Event. 기다린 시간을 적어 둔다."""

    def __init__(self, rounds):
        self.left, self.waits = rounds, []

    def wait(self, seconds):
        self.waits.append(seconds)
        self.left -= 1
        return self.left < 0


@pytest.fixture
def watch_env(state, monkeypatch):
    revived = []
    monkeypatch.setattr(llm_server, "_revive", lambda settings: revived.append(1) or True)
    monkeypatch.setattr(llm_server, "running_pid", lambda: None)
    return revived


def test_watch_revives_after_two_failures(watch_env):
    llm_server._watch_loop(_settings(), _Stopping(1))
    assert watch_env == []
    llm_server._watch_loop(_settings(), _Stopping(2))
    assert watch_env == [1]


def test_watch_leaves_healthy_or_intentionally_stopped(watch_env, state, monkeypatch):
    llm_server.stop()  # 일부러 끔 → 다시 켜지 않는다
    llm_server._watch_loop(_settings(), _Stopping(30))
    assert watch_env == []
    monkeypatch.setattr(llm_server, "is_healthy", lambda url: True)
    llm_server.start(_settings())  # 다시 켜면 표시가 지워진다
    assert not (state / ".llm" / "stopped").exists()
    llm_server._watch_loop(_settings(), _Stopping(30))
    assert watch_env == []


def test_watch_waits_longer_when_process_is_alive(watch_env, monkeypatch):
    # 가짜 pid는 이 블록 안에서만 — 밖에 두면 state 정리(stop)가 진짜 pid 4242에 SIGTERM을 보낸다
    # (그 번호가 없으면 ProcessLookupError, 있으면 다른 프로그램을 끔)
    with monkeypatch.context() as m:
        m.setattr(llm_server, "running_pid", lambda: 4242)
        m.setattr(llm_server, "_is_llama", lambda pid: True)
        llm_server._watch_loop(_settings(), _Stopping(llm_server.HUNG_CHECKS - 1))
        assert watch_env == []
        llm_server._watch_loop(_settings(), _Stopping(llm_server.HUNG_CHECKS))
        assert watch_env == [1]


def test_watch_backs_off_when_revive_fails(watch_env, monkeypatch):
    def broken(settings):
        raise OSError("못 띄움")

    monkeypatch.setattr(llm_server, "_revive", broken)
    stopping = _Stopping(9)
    llm_server._watch_loop(_settings(), stopping)
    assert [w for w in stopping.waits if w != llm_server.WATCH_SECONDS] == [30, 60, 120]


def test_revive_does_not_kill_other_program(state, monkeypatch):
    """pid 파일의 번호를 다른 프로그램이 쓰고 있으면 끄지 않고 새로 띄운다."""
    calls = []
    monkeypatch.setattr(llm_server, "running_pid", lambda: 4242)
    monkeypatch.setattr(llm_server, "_kill", lambda: calls.append("kill"))
    monkeypatch.setattr(llm_server, "start", lambda settings: calls.append("start") or "띄움")
    monkeypatch.setattr(llm_server, "_wait_server", lambda url: True)
    monkeypatch.setattr(llm_server, "_wanted_models", lambda settings: ["bge-m3", "medgemma2"])
    monkeypatch.setattr(llm_server, "_ensure_model", lambda root, model: calls.append(model))
    monkeypatch.setattr(llm_server, "_is_llama", lambda pid: False)
    assert llm_server._revive(_settings()) and calls == ["start", "medgemma2"]
    calls.clear()
    monkeypatch.setattr(llm_server, "_is_llama", lambda pid: True)
    assert llm_server._revive(_settings()) and calls == ["kill", "start", "medgemma2"]


def test_watch_does_nothing_when_all_mock(state, monkeypatch):
    started = []
    monkeypatch.setattr(llm_server, "_watch_loop", lambda *a: started.append(1))
    llm_server.watch(_settings())
    assert started == []

"""llama.cpp 라우터 서버(scripts/start_llm.sh)를 띄우고·확인하고·끈다.

- 백엔드가 켜질 때 AI를 실제로 쓰면(MOCK_LLM·MOCK_EMBEDDING 중 하나가 false) 꺼져 있을 때만 띄운다.
  따로 켜는 설정은 없다 — 이미 떠 있으면(직접 켠 서버) 그대로 쓴다
- 백엔드가 꺼져도 llama 서버는 끄지 않는다 (`--reload`로 백엔드가 다시 켜질 때마다 모델을 다시 올리면 수십 초씩 걸림)
- 상태 파일은 저장소의 `.llm/`에 둔다: `llama-server.pid`(번호), `llama-server.log`(출력). git에는 올리지 않는다
- 띄운 뒤 기본 모델 2개(EMBED_MODEL·CHAT_MODEL)를 뒤에서 미리 올린다. 모델 파일이 없으면 llama 서버가 이때
  Hugging Face에서 받는다(첫 질문에서 받느라 시간 초과가 나지 않게). 다 되면 `.llm/models-ready`에 남겨
  `--reload`로 다시 켜질 때는 건너뛰고, 모델 이름·주소·scripts/llm-models.ini가 바뀌면 다시 한다
- 직접 다룰 때: `cd backend && uv run python -m app.core.llm_server status|start|stop|preload`
- Windows는 아직 직접 켠다 (`scripts/start_llm.ps1`)
"""

from __future__ import annotations

import logging
import os
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path
from urllib.parse import urlparse

import httpx

from app.core.config import Settings, get_settings

logger = logging.getLogger(__name__)

# backend/app/core/llm_server.py → 저장소 맨 위
ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts" / "start_llm.sh"
STATE_DIR = ROOT / ".llm"
PID_FILE = STATE_DIR / "llama-server.pid"
LOG_FILE = STATE_DIR / "llama-server.log"
READY_FILE = STATE_DIR / "models-ready"
PRESETS = ROOT / "scripts" / "llm-models.ini"
HEALTH_TIMEOUT = 2.0
# 미리 올리기: llama 서버가 켜지기를 기다리는 시간, 모델 하나를 받고 올리기를 기다리는 시간(몇 GB를 받을 수 있음)
WAIT_SERVER_SECONDS = 120
WAIT_MODEL_SECONDS = 60 * 60
POLL_SECONDS = 3.0


def _root_url(base_url: str) -> str:
    """'http://127.0.0.1:8080/v1' → 'http://127.0.0.1:8080' (health는 /v1 밖에 있다)."""
    u = urlparse(base_url)
    # llama 서버는 127.0.0.1에만 열린다. localhost는 IPv6(::1)로 먼저 붙어 응답이 없을 수 있다
    host = "127.0.0.1" if u.hostname == "localhost" else u.hostname
    return f"{u.scheme}://{host}:{_port(base_url)}"


def _port(base_url: str) -> int:
    return urlparse(base_url).port or 8080


def is_healthy(base_url: str) -> bool:
    try:
        return httpx.get(f"{_root_url(base_url)}/health", timeout=HEALTH_TIMEOUT).status_code == 200
    except httpx.HTTPError:
        return False


def _alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)  # 신호를 보내지 않고 있는지만 본다
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def running_pid() -> int | None:
    """우리가 띄운 llama 서버 번호 (살아 있을 때만). 죽었으면 pid 파일을 지운다."""
    try:
        pid = int(PID_FILE.read_text().strip())
    except (OSError, ValueError):
        return None
    if _alive(pid):
        return pid
    PID_FILE.unlink(missing_ok=True)
    return None


def start(settings: Settings) -> str:
    """꺼져 있으면 띄우고 무엇을 했는지 한 줄로 돌려준다. 이미 떠 있으면 그대로 둔다."""
    if is_healthy(settings.llm_base_url):
        return "이미 떠 있음"
    pid = running_pid()
    if pid:
        # 띄운 지 얼마 안 돼 아직 health에 답하지 않는 중 (--reload로 백엔드가 곧바로 다시 켜진 경우)
        return f"켜지는 중 (pid {pid})"
    if os.name == "nt":
        return "Windows는 자동 실행을 지원하지 않음 — scripts/start_llm.ps1을 직접 실행하세요"
    if not SCRIPT.exists():
        return f"스크립트가 없음: {SCRIPT}"
    STATE_DIR.mkdir(exist_ok=True)
    env = {**os.environ, "LLM_PORT": str(_port(settings.llm_base_url))}
    with LOG_FILE.open("ab") as log:
        proc = subprocess.Popen(
            ["bash", str(SCRIPT)],
            cwd=ROOT,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=subprocess.STDOUT,
            start_new_session=True,  # 백엔드(또는 --reload 감시 프로세스)가 꺼져도 같이 꺼지지 않게
        )
    PID_FILE.write_text(str(proc.pid))
    return f"띄움 (pid {proc.pid}, 로그 {LOG_FILE.relative_to(ROOT)})"


def stop() -> str:
    pid = running_pid()
    if not pid:
        return "우리가 띄운 llama 서버가 없음 (직접 켠 서버는 그 터미널에서 끄세요)"
    os.kill(pid, signal.SIGTERM)
    PID_FILE.unlink(missing_ok=True)
    return f"끔 (pid {pid})"


def status(settings: Settings) -> str:
    pid = running_pid()
    health = "응답함" if is_healthy(settings.llm_base_url) else "응답 없음"
    return f"{_root_url(settings.llm_base_url)} {health}" + (f", 우리가 띄운 서버 pid {pid}" if pid else "")


def _ready_key(settings: Settings, models: list[str]) -> str:
    """미리 올리기를 다시 할지 정하는 표시: 주소·모델 이름·프리셋 파일 수정 시각."""
    try:
        mtime = int(PRESETS.stat().st_mtime)
    except OSError:
        mtime = 0
    return f"{_root_url(settings.llm_base_url)} {' '.join(models)} {mtime}"


def _model_state(root: str, model: str) -> str | None:
    """llama 라우터의 모델 상태 ('loaded'·'loading'·'unloaded' …). 목록에 없거나 묻지 못하면 None."""
    try:
        data = httpx.get(f"{root}/models", timeout=10).json().get("data", [])
    except (httpx.HTTPError, ValueError):
        return None
    for item in data:
        if item.get("id") == model:
            return (item.get("status") or {}).get("value")
    return None


def served_models(base_url: str) -> set[str] | None:
    """llama 라우터가 내놓는 모델 이름들 (scripts/llm-models.ini 섹션 등). 묻지 못하면 None."""
    try:
        data = httpx.get(f"{_root_url(base_url)}/models", timeout=5).json().get("data", [])
    except (httpx.HTTPError, ValueError):
        return None
    return {str(item.get("id")) for item in data if item.get("id")}


def _wait_server(base_url: str) -> bool:
    deadline = time.monotonic() + WAIT_SERVER_SECONDS
    while time.monotonic() < deadline:
        if is_healthy(base_url):
            return True
        time.sleep(POLL_SECONDS)
    return False


def _ensure_model(root: str, model: str) -> bool:
    """모델을 올린다(파일이 없으면 llama 서버가 받는다). 이미 올라가 있거나 받는 중이면 기다리기만 한다."""
    state = _model_state(root, model)
    if state == "loaded":
        return True
    if state is None:
        logger.warning("llama 서버 모델 목록에 '%s'가 없음 — scripts/llm-models.ini 섹션 이름을 확인하세요", model)
        return False
    if state != "loading":
        logger.info("모델 '%s' 준비 시작 (처음이면 Hugging Face에서 받느라 몇 분 걸릴 수 있음)", model)
        try:
            httpx.post(f"{root}/models/load", json={"model": model}, timeout=30)
        except httpx.HTTPError as exc:
            logger.warning("모델 '%s' 올리기 요청 실패: %s", model, exc)
            return False
    started = time.monotonic()
    seen_loading = False
    while time.monotonic() - started < WAIT_MODEL_SECONDS:
        state = _model_state(root, model)
        if state == "loaded":
            logger.info("모델 '%s' 준비됨 (%.0f초)", model, time.monotonic() - started)
            return True
        if state == "loading":
            seen_loading = True
        elif seen_loading or time.monotonic() - started > 60:
            # 올리다가 내려갔거나(받기 실패 등) 1분이 지나도 시작하지 않으면 그만둔다
            logger.warning("모델 '%s'를 올리지 못함 (상태 %s) — llama 서버 로그를 확인하세요", model, state)
            return False
        time.sleep(POLL_SECONDS)
    logger.warning("모델 '%s' 준비가 %d분 안에 끝나지 않음", model, WAIT_MODEL_SECONDS // 60)
    return False


def preload(settings: Settings) -> str:
    """기본 모델 2개 + LLM_PRELOAD_EXTRA를 미리 올린다(파일이 없으면 받음).

    순서: 임베딩 → 추가 채팅 모델(받아 두기만) → 기본 채팅 모델. 한 번에 하나만 올리므로(--models-max 1)
    마지막에 올린 기본 채팅 모델이 메모리에 남아 첫 질문을 바로 받는다.
    """
    extra = [m.strip() for m in settings.llm_preload_extra.split(",") if m.strip() and m.strip() != settings.chat_model]
    models = (
        ([settings.embed_model] if not settings.is_mock("embedding") else [])
        + ([*dict.fromkeys(extra), settings.chat_model] if not settings.is_mock("llm") else [])
    )
    if not models:
        return "mock이라 건너뜀"
    key = _ready_key(settings, models)
    try:
        if READY_FILE.read_text().strip() == key:
            return "이미 준비됨"
    except OSError:
        pass
    if not _wait_server(settings.llm_base_url):
        return "llama 서버가 응답하지 않아 건너뜀"
    root = _root_url(settings.llm_base_url)
    failed = [m for m in models if not _ensure_model(root, m)]
    if failed:
        return f"준비 못 함: {', '.join(failed)}"
    STATE_DIR.mkdir(exist_ok=True)
    READY_FILE.write_text(key)
    return f"준비됨: {', '.join(models)}"


def _preload_in_background(settings: Settings) -> None:
    def work() -> None:
        try:
            logger.info("기본 모델 미리 올리기: %s", preload(settings))
        except Exception:  # 뒤에서 도는 작업이라 실패해도 백엔드에는 영향이 없게
            logger.exception("기본 모델 미리 올리기 실패")

    threading.Thread(target=work, name="llm-preload", daemon=True).start()


def autostart(settings: Settings) -> None:
    """백엔드 시작 때 부른다. AI를 mock으로 쓰면 아무것도 하지 않는다."""
    if settings.is_mock("llm") and settings.is_mock("embedding"):
        return
    try:
        logger.info("llama 서버 자동 실행: %s", start(settings))
    except OSError as exc:
        # 띄우지 못해도 백엔드는 켜진다 (채팅이 'AI 서버에 연결할 수 없습니다'로 알려 줌)
        logger.warning("llama 서버 자동 실행 실패: %s", exc)
        return
    # 기본 모델은 뒤에서 받고 올린다 (몇 GB를 받는 동안 백엔드 시작을 붙잡지 않게)
    _preload_in_background(settings)


if __name__ == "__main__":
    command = sys.argv[1] if len(sys.argv) > 1 else "status"
    current = get_settings()
    actions = {
        "start": lambda: start(current),
        "stop": stop,
        "status": lambda: status(current),
        "preload": lambda: preload(current),
    }
    if command not in actions:
        sys.exit("사용: python -m app.core.llm_server status|start|stop|preload")
    print(actions[command]())

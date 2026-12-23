"""llama.cpp 라우터 서버(scripts/start_llm.sh)를 띄우고·확인하고·끈다.

- 백엔드가 켜질 때 AI를 실제로 쓰면(MOCK_LLM·MOCK_EMBEDDING 중 하나가 false) 꺼져 있을 때만 띄운다.
  따로 켜는 설정은 없다 — 이미 떠 있으면(직접 켠 서버) 그대로 쓴다
- 백엔드가 꺼져도 llama 서버는 끄지 않는다 (`--reload`로 백엔드가 다시 켜질 때마다 모델을 다시 올리면 수십 초씩 걸림)
- 백엔드가 켜져 있는 동안 llama 서버가 꺼지거나 멈추면 다시 켠다(`watch`). `stop`으로 일부러 끈 것은 켜지 않는다
- 상태 파일은 저장소의 `.llm/`에 둔다: `llama-server.pid`(번호), `llama-server.log`(출력),
  `stopped`(`stop`으로 끈 표시). git에는 올리지 않는다
- 띄운 뒤 쓸 모델들을 VRAM에 맞게 조절하고(models.jsonc 순서대로 전부(999)부터 낮춰 올리기,
  결과는 models.local.jsonc) 미리 올린다. 임베딩 → 같이 쓰는 채팅 모델 → 기본 채팅 모델 순이다.
  모델 파일이 없으면 llama 서버가 이때 Hugging Face에서 받는다(첫 질문에서 받느라 시간 초과가 나지 않게).
  다 되면 `.llm/models-ready`에 남겨 `--reload`로 다시 켜질 때는 건너뛴다. 백엔드 실행 전에는
  `python scripts/ensure_models.py`로 ini 만들기·모델 확인+받기를 미리 끝낼 수 있다
- 직접 다룰 때: `cd backend && uv run python -m app.core.llm_server status|start|stop|preload`
- Windows도 자동으로 켜고 끈다 (llama-server가 PATH에 있어야 — 없으면 scripts/start_llm.ps1을 직접 실행)
"""

from __future__ import annotations

import logging
import os
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path
from urllib.parse import urlparse

import httpx

from app.core.config import Settings, get_settings
from app.prompts.loader import MODELS_FILE, MODELS_LOCAL_FILE, load_packs, preload_order, render_ini

logger = logging.getLogger(__name__)

# backend/app/core/llm_server.py → 저장소 맨 위
ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts" / "start_llm.sh"
STATE_DIR = ROOT / ".llm"
PID_FILE = STATE_DIR / "llama-server.pid"
LOG_FILE = STATE_DIR / "llama-server.log"
READY_FILE = STATE_DIR / "models-ready"
PRESETS = ROOT / "scripts" / "llm-models.ini"
# VRAM에 맞게 낮춰 가는 단계: 전부 → 조금씩 → CPU만. llama-server엔 자동 맞춤이 없어서 직접 낮춘다
TUNE_STEPS = (999, 32, 16, 8, 4, 0)
# 모델 올리기를 기다리는 동안 몇 초마다 진행 상황을 로그에 남길지 (서버가 바이트 단위 진행률을 안 줘서 경과 시간으로 알림)
HEARTBEAT_SECONDS = 15
HEALTH_TIMEOUT = 2.0
# 미리 올리기: llama 서버가 켜지기를 기다리는 시간, 모델 하나를 받고 올리기를 기다리는 시간(몇 GB를 받을 수 있음)
WAIT_SERVER_SECONDS = 120
WAIT_MODEL_SECONDS = 60 * 60
POLL_SECONDS = 3.0
# 켜져 있는 동안 지켜보기(watch): 확인 간격, 꺼진 것으로 볼 연속 실패 수,
# 프로세스는 있는데 답이 없을 때 멈춘 것으로 볼 연속 실패 수(약 2분 — 바빠서 늦는 것과 가리려고 넉넉히)
WATCH_SECONDS = 10.0
DOWN_CHECKS = 2
HUNG_CHECKS = 10
# 다시 켜도 안 살아나면 이만큼씩 늘려 가며 쉰다 (계속 띄우기를 되풀이하지 않게)
RETRY_SECONDS = 30.0
RETRY_MAX_SECONDS = 600.0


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
    if os.name == "nt":
        return _alive_windows(pid)
    try:
        os.kill(pid, 0)  # 신호를 보내지 않고 있는지만 본다
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def _alive_windows(pid: int) -> bool:
    """Windows는 os.kill(pid, 0)을 못 믿어서 프로세스 핸들을 열어 본다."""
    import ctypes

    kernel32 = ctypes.windll.kernel32
    handle = kernel32.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
    if handle:
        kernel32.CloseHandle(handle)
        return True
    return kernel32.GetLastError() == 5  # 접근 거부는 살아 있다는 뜻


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


def _ps_table() -> list[dict]:
    """ps로 프로세스 목록 (pid·ppid·rss·vsz·etime·명령). 없거나 실패하면 빈 목록."""
    if os.name == "nt":  # Windows는 ps가 없어 손자 감시를 건너뜀
        return []
    try:
        out = subprocess.run(["ps", "-ax", "-o", "pid=,ppid=,rss=,vsz=,etime=,command="],
                             capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.SubprocessError):
        return []
    if out.returncode != 0:
        return []
    rows = []
    for line in out.stdout.splitlines():
        parts = line.split(None, 5)
        if len(parts) < 6:
            continue
        try:
            pid, ppid, rss, vsz = int(parts[0]), int(parts[1]), int(parts[2]), int(parts[3])
        except ValueError:
            continue
        rows.append({"pid": pid, "ppid": ppid, "rss": rss, "vsz": vsz,
                     "etime": parts[4], "command": parts[5]})
    return rows


def model_processes(router_pid: int | None = None) -> dict[str, dict]:
    """라우터 자식(모델별 서버) 현황 {모델 id: pid·RSS·VSZ}. --alias로 구분한다.

    손자프로세스 감시용: 우리가 직접 띄운 라우터의 자식만 본다. 못 찾으면 빈 dict.
    """
    pid = router_pid if router_pid is not None else running_pid()
    if not pid:
        return {}
    found = {}
    for row in _ps_table():
        if row["ppid"] != pid:
            continue
        match = re.search(r"--alias\s+(\S+)", row["command"])
        if not match:
            continue
        found[match.group(1)] = {"pid": row["pid"], "rss_mb": row["rss"] // 1024,
                                 "vsz_mb": row["vsz"] // 1024, "etime": row["etime"]}
    return found


def children() -> str:
    """올라 있는 모델별 서버 현황 (손자프로세스). 없으면 그 취지만."""
    procs = model_processes()
    if not procs:
        return "실행 중인 모델 없음"
    return "\n".join(f"{name}: pid {p['pid']}, RSS {p['rss_mb']}MB" for name, p in procs.items())


def _log_name() -> object:
    """로그 경로 짧은 표시 (STATE_DIR이 저장소 밖이면 전체 경로)."""
    try:
        return LOG_FILE.relative_to(ROOT)
    except ValueError:
        return LOG_FILE


def _stopped_file() -> Path:
    """`stop`으로 일부러 껐다는 표시. 있으면 watch가 다시 켜지 않는다 (start가 지운다)."""
    return STATE_DIR / "stopped"


def start(settings: Settings) -> str:
    """꺼져 있으면 띄우고 무엇을 했는지 한 줄로 돌려준다. 이미 떠 있으면 그대로 둔다."""
    _stopped_file().unlink(missing_ok=True)
    if is_healthy(settings.llm_base_url):
        return "이미 떠 있음"
    pid = running_pid()
    if pid:
        # 띄운 지 얼마 안 돼 아직 health에 답하지 않는 중 (--reload로 백엔드가 곧바로 다시 켜진 경우)
        return f"켜지는 중 (pid {pid})"
    if os.name == "nt":
        return _start_windows(settings)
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
    return f"띄움 (pid {proc.pid}, 로그 {_log_name()})"


def _start_windows(settings: Settings) -> str:
    """Windows: llama-server를 PATH에서 찾아 직접 띄운다. start_llm.ps1과 같은 인자."""
    exe = shutil.which("llama-server")
    if not exe:
        return "llama-server가 없음 — winget install llama.cpp (설치 후 터미널을 다시 여세요)"
    STATE_DIR.mkdir(exist_ok=True)
    args = [exe, "--models-preset", str(PRESETS),
            "--models-max", os.environ.get("LLM_MODELS_MAX", "1"),
            "--host", "127.0.0.1", "--port", str(_port(settings.llm_base_url))]
    with LOG_FILE.open("ab") as log:
        proc = subprocess.Popen(
            args,
            cwd=ROOT,
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=subprocess.STDOUT,
            # 콘솔 없이 떼어 놓는다 — 백엔드가 꺼져도 같이 꺼지지 않게 (POSIX의 start_new_session과 같은 역할)
            creationflags=0x00000008 | 0x00020000,  # DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        )
    PID_FILE.write_text(str(proc.pid))
    return f"띄움 (pid {proc.pid}, 로그 {_log_name()})"


def stop() -> str:
    result = _kill()
    STATE_DIR.mkdir(exist_ok=True)
    _stopped_file().touch()  # 일부러 끈 것이라 켜져 있는 백엔드가 다시 켜지 않게
    return result


def _kill() -> str:
    pid = running_pid()
    if not pid:
        return "우리가 띄운 llama 서버가 없음 (직접 켠 서버는 그 터미널에서 끄세요)"
    if os.name == "nt":
        # TerminateProcess는 정리 기회를 안 줘서 자식(모델별 서버)이 남는다 — 트리째 끈다
        subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    else:
        os.kill(pid, signal.SIGTERM)
    PID_FILE.unlink(missing_ok=True)
    return f"끔 (pid {pid})"


def status(settings: Settings) -> str:
    pid = running_pid()
    health = "응답함" if is_healthy(settings.llm_base_url) else "응답 없음"
    return f"{_root_url(settings.llm_base_url)} {health}" + (f", 우리가 띄운 서버 pid {pid}" if pid else "")


def _mtime(path: Path) -> int:
    try:
        return int(path.stat().st_mtime)
    except OSError:
        return 0


def _ready_key(settings: Settings, models: list[str]) -> str:
    """미리 올리기를 다시 할지 정하는 표시: 주소·모델 이름·모델 묶음 파일 수정 시각."""
    return f"{_root_url(settings.llm_base_url)} {' '.join(models)} {_mtime(MODELS_FILE)} {_mtime(MODELS_LOCAL_FILE)}"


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


def _model_failed(root: str, model: str) -> bool:
    """라우터가 자식 실패를 알렸는지 (unloaded + status.failed). 낡은 표시일 수 있어 loading을 본 뒤에만 믿는다."""
    try:
        data = httpx.get(f"{root}/models", timeout=10).json().get("data", [])
    except (httpx.HTTPError, ValueError):
        return False
    for item in data:
        if item.get("id") == model:
            return bool((item.get("status") or {}).get("failed"))
    return False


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


def _other_loading_models(root: str, model: str) -> list[str]:
    """같은 라우터에서 지금 loading 중인 다른 모델들. 묻지 못하면 빈 목록(차단 없음으로 본다)."""
    try:
        data = httpx.get(f"{root}/models", timeout=10).json().get("data", [])
    except (httpx.HTTPError, ValueError):
        return []
    return [str(item.get("id")) for item in data
            if item.get("id") != model and (item.get("status") or {}).get("value") == "loading"]


def _is_limit_error(resp: object) -> bool:
    """POST /models/load 거부 중 'model limit reached'류인지. 상태코드+본문으로 본다."""
    status = getattr(resp, "status_code", None)
    if status is None or status < 400:
        return False
    try:
        body = getattr(resp, "text", "") or ""
        if not isinstance(body, str):
            body = str(body)
    except Exception:
        body = ""
    low = body.lower()
    return ("model limit" in low) or ("limit reached" in low) or ("try again later" in low)


def _ensure_model(root: str, model: str) -> bool:
    """모델을 올린다(파일이 없으면 llama 서버가 받는다). 이미 올라가 있거나 받는 중이면 기다리기만 한다."""
    state = _model_state(root, model)
    if state == "loaded":
        return True
    if state is None:
        logger.warning("llama 서버 모델 목록에 '%s'가 없음 — models.jsonc의 models 이름을 확인하세요", model)
        return False
    started = time.monotonic()
    deadline = started + WAIT_MODEL_SECONDS
    seen_loading = state == "loading"
    logged_waiting: set[str] = set()
    last_beat = 0.0
    # 다른 모델 로딩 때문에 기다린 시간. 60초 조기 실패 판정에서 뺀다(POLL_SECONDS 간격으로 더한다).
    blocked_seconds = 0.0
    need_post = state != "loading"
    if need_post:
        logger.info("모델 '%s' 준비 시작 (처음이면 Hugging Face에서 받느라 몇 분 걸릴 수 있음)", model)
    while need_post:
        # POST 전에 다른 모델이 loading 중이면 끝날 때까지 기다렸다가 요청한다 (전체 상한 공유)
        cur = _model_state(root, model)
        if cur == "loaded":
            logger.info("모델 '%s' 준비됨 (%.0f초)", model, time.monotonic() - started)
            return True
        if cur == "loading":
            seen_loading = True
            need_post = False
            break
        others = _other_loading_models(root, model)
        if others:
            for other in others:
                if other not in logged_waiting:
                    logged_waiting.add(other)
                    logger.info("모델 '%s'가 로딩 중이라 '%s' 올리기를 기다림", other, model)
            if time.monotonic() >= deadline:
                logger.warning("모델 '%s' 준비가 %d분 안에 끝나지 않음", model, WAIT_MODEL_SECONDS // 60)
                return False
            if time.monotonic() - started - last_beat >= HEARTBEAT_SECONDS:
                last_beat = time.monotonic() - started
                logger.info("모델 '%s' 준비 중 (%.0f초)", model, last_beat)
            time.sleep(POLL_SECONDS)
            blocked_seconds += POLL_SECONDS
            continue
        try:
            resp = httpx.post(f"{root}/models/load", json={"model": model}, timeout=30)
        except httpx.HTTPError as exc:
            limit_resp = getattr(exc, "response", None)
            if limit_resp is not None and _is_limit_error(limit_resp):
                resp = limit_resp
            else:
                logger.warning("모델 '%s' 올리기 요청 실패: %s", model, exc)
                return False
        if _is_limit_error(resp):
            # 겹침으로 거부됨 — 다른 모델 로딩이 끝나면 다시 요청한다 (전체 상한 공유)
            logger.info("모델 '%s' 올리기가 거부됨(다른 모델 로딩 중) — 로딩이 끝나면 다시 요청함", model)
            if not _other_loading_models(root, model):
                # 로딩 중인 모델이 없는데도 거부되면 바로 돌지 않고 한 간격 쉰다
                if time.monotonic() >= deadline:
                    logger.warning("모델 '%s' 준비가 %d분 안에 끝나지 않음", model, WAIT_MODEL_SECONDS // 60)
                    return False
                time.sleep(POLL_SECONDS)
            continue
        need_post = False
    peak_rss_mb = 0
    while time.monotonic() < deadline:
        state = _model_state(root, model)
        child = model_processes().get(model)
        if child:
            peak_rss_mb = max(peak_rss_mb, child["rss_mb"])
        if state == "loaded":
            if peak_rss_mb:
                logger.info("모델 '%s' 준비됨 (%.0f초, RSS %dMB)", model, time.monotonic() - started, peak_rss_mb)
            else:
                logger.info("모델 '%s' 준비됨 (%.0f초)", model, time.monotonic() - started)
            return True
        if state == "loading":
            seen_loading = True
        else:
            others = _other_loading_models(root, model)
            if others:
                for other in others:
                    if other not in logged_waiting:
                        logged_waiting.add(other)
                        logger.info("모델 '%s'가 로딩 중이라 '%s' 올리기를 기다림", other, model)
            elif seen_loading and _model_failed(root, model):
                # 라우터가 자식 실패를 바로 알림 (unloaded + failed) — 60초를 기다리지 않는다
                if peak_rss_mb:
                    logger.warning("모델 '%s' 올리기 실패 (라우터가 실패를 알림, 최대 RSS %dMB) — llama 서버 로그를 확인하세요",
                                   model, peak_rss_mb)
                else:
                    logger.warning("모델 '%s' 올리기 실패 (라우터가 실패를 알림, VRAM 부족 가능) — llama 서버 로그를 확인하세요", model)
                return False
            elif seen_loading or time.monotonic() - started - blocked_seconds > 60:
                # 아무것도 로딩 중이 아닌데 대상이 60초 넘게 loading에 안 들어가면 그만둔다
                if peak_rss_mb:
                    logger.warning("모델 '%s'를 올리지 못함 (상태 %s, 최대 RSS %dMB) — llama 서버 로그를 확인하세요",
                                   model, state, peak_rss_mb)
                else:
                    logger.warning("모델 '%s'를 올리지 못함 (상태 %s) — llama 서버 로그를 확인하세요", model, state)
                return False
            if others:
                if time.monotonic() - started - last_beat >= HEARTBEAT_SECONDS:
                    last_beat = time.monotonic() - started
                    logger.info("모델 '%s' 준비 중 (%.0f초)", model, last_beat)
                time.sleep(POLL_SECONDS)
                blocked_seconds += POLL_SECONDS
                continue
        if time.monotonic() - started - last_beat >= HEARTBEAT_SECONDS:
            last_beat = time.monotonic() - started
            if peak_rss_mb:
                logger.info("모델 '%s' 준비 중 (%.0f초, RSS %dMB)", model, last_beat, peak_rss_mb)
            else:
                logger.info("모델 '%s' 준비 중 (%.0f초)", model, last_beat)
        time.sleep(POLL_SECONDS)
    logger.warning("모델 '%s' 준비가 %d분 안에 끝나지 않음", model, WAIT_MODEL_SECONDS // 60)
    return False


def _wanted_models(settings: Settings, order: list[str] | None = None) -> list[str]:
    """이번 실행에서 올릴 모델 목록 (preload 순서대로, mock 부분은 뺀다)."""
    order = order if order is not None else preload_order()
    embed, rest = order[0], order[1:]
    return ([embed] if not settings.is_mock("embedding") else []) + (
        list(dict.fromkeys(rest)) if not settings.is_mock("llm") else []
    )


def _ready_ok(settings: Settings, models: list[str]) -> bool:
    """models-ready 표시가 맞고 마지막 모델이 라우터에 올라가 있을 때만 True.

    한 번에 하나만 올리므로(--models-max 1) 끝난 뒤 남는 건 마지막(기본 채팅) 모델뿐이다.
    재부팅 등으로 라우터가 비었으면 False를 돌려 다시 올린다.
    """
    try:
        if READY_FILE.read_text().strip() != _ready_key(settings, models):
            return False
    except OSError:
        return False
    if not is_healthy(settings.llm_base_url):
        return False
    try:
        data = httpx.get(f"{_root_url(settings.llm_base_url)}/models", timeout=10).json().get("data", [])
    except (httpx.HTTPError, ValueError):
        return False
    loaded = set()
    for item in data:
        if (item.get("status") or {}).get("value") != "loaded":
            continue
        loaded.add(str(item.get("id")))
        loaded.update(str(a) for a in (item.get("aliases") or []))
    return models[-1] in loaded


def preload(settings: Settings, models: list[str] | None = None) -> str:
    """쓸 모델들을 미리 올린다(파일이 없으면 받음). 목록을 비우면 models.jsonc 순서대로.

    순서: 임베딩 → 같이 쓰는 모델(받아 두기만) → 기본 채팅 모델. 한 번에 하나만 올리므로(--models-max 1)
    마지막에 올린 기본 채팅 모델이 메모리에 남아 첫 질문을 바로 받는다.
    """
    models = _wanted_models(settings, models)
    return _preload_inner(settings, models)[0]


def _preload_inner(settings: Settings, models: list[str]) -> tuple[str, list[str]]:
    """미리 올리고 (결과 문장, 실패한 모델)을 돌려준다. ensure()의 재시도가 실패 목록을 쓴다."""
    if not models:
        return "mock이라 건너뜀", []
    if _ready_ok(settings, models):
        return "이미 준비됨", []
    if not _wait_server(settings.llm_base_url):
        return "llama 서버가 응답하지 않아 건너뜀", []
    root = _root_url(settings.llm_base_url)
    failed = [m for m in models if not _ensure_model(root, m)]
    if failed:
        return f"준비 못 함: {', '.join(failed)}", failed
    STATE_DIR.mkdir(exist_ok=True)
    READY_FILE.write_text(_ready_key(settings, models))
    return f"준비됨: {', '.join(models)}", []


def _ensure_in_background(settings: Settings) -> None:
    def work() -> None:
        try:
            logger.info("기본 모델 미리 올리기: %s", ensure(settings))
        except Exception:  # 뒤에서 도는 작업이라 실패해도 백엔드에는 영향이 없게
            logger.exception("기본 모델 미리 올리기 실패")

    threading.Thread(target=work, name="llm-preload", daemon=True).start()


def _packs_with_layers(packs: dict, name: str, layers: int) -> dict:
    """ini를 만들 묶음 복사본: 해당 모델만 레이어 수 직접 지정(gpu 약식은 뺀다). 받는 곳은 그대로 둔다."""
    import copy

    out = copy.deepcopy(packs)
    options = out[name].setdefault("server", {}).setdefault("options", {})
    options.pop("gpu", None)
    options["n-gpu-layers"] = layers
    return out


def _write_presets(packs: dict) -> None:
    PRESETS.write_text(render_ini(packs), encoding="utf-8")


def _read_local() -> dict:
    import json

    try:
        data = json.loads(MODELS_LOCAL_FILE.read_text(encoding="utf-8"))
    except OSError:
        return {}
    return data if isinstance(data, dict) else {}


def _write_local(name: str, layers: int) -> None:
    """조절된 값을 기계별 파일에 남긴다 (git에 올리지 않음, models.jsonc는 손대지 않음).

    같이 그때 기계 전체 메모리도 적는다 — 기계가 바뀌면 다음 시작 때 조절값을 무시하고 다시 잰다.
    """
    import json

    data = _read_local()
    models = data.setdefault("models", {})
    options = models.setdefault(name, {}).setdefault("server", {}).setdefault("options", {})
    options.pop("gpu", None)
    options["n-gpu-layers"] = layers
    ram = _system_ram_total()
    if ram:
        data["system"] = {"ram_total": ram}
    MODELS_LOCAL_FILE.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def _system_ram_total() -> int | None:
    """물리 메모리 전체 바이트 수 (macOS·Linux). 모르면 None."""
    try:
        if sys.platform == "darwin":
            out = subprocess.run(["sysctl", "-n", "hw.memsize"],
                                 capture_output=True, text=True, timeout=10)
            if out.returncode == 0:
                return int(out.stdout.strip())
        elif sys.platform.startswith("linux"):
            with open("/proc/meminfo", encoding="utf-8") as f:
                for line in f:
                    if line.startswith("MemTotal:"):
                        return int(line.split()[1]) * 1024
    except (OSError, ValueError, subprocess.SubprocessError):
        pass
    return None


def _drop_tuned(names: list[str]) -> None:
    """조절값을 버린다 (다음 조절 때 다시 잰다). 올리기 실패한 모델의 낡은 값을 버릴 때 쓴다."""
    import json

    data = _read_local()
    models = data.get("models") or {}
    dropped = [n for n in names if n in models]
    for n in dropped:
        del models[n]
    if dropped:
        MODELS_LOCAL_FILE.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        logger.info("조절값 버림 (다음에 다시 조절): %s", ", ".join(dropped))


def _restart(settings: Settings) -> bool:
    """ini를 바꿨으니 서버를 껐다 켠다. 못 띄우면 False."""
    stop()
    start(settings)
    return _wait_server(settings.llm_base_url)


def tune(settings: Settings, models: list[str] | None = None) -> str:
    """모델마다 VRAM에 맞는 GPU 레이어 수를 정한다. 전부(999)부터 조금씩 낮춰 올리고, 되면 기계별 파일에 남긴다.

    이미 조절된 모델·GPU를 안 켠 모델은 건너뛴다. 전부(999)로 된 값도 남겨 다음부터 건너뛴다.
    로컬 파일(file-path) 모델은 파일이 없으면 바로 실패로 적는다 (레이어를 낮춰도 소용없기 때문).
    올리다가 넘치면 서버는 살아 있고 올리기만 실패하므로 안전하다.
    """
    import os

    names = models if models is not None else preload_order()
    local = _read_local()
    local_models = (local.get("models") or {})
    recorded = (local.get("system") or {}).get("ram_total")
    current = _system_ram_total()
    if recorded and current and recorded != current:
        logger.info("기계 메모리가 달라짐 (기록 %dGB → 지금 %dGB) — 조절값을 무시하고 다시 잰다",
                    recorded // (1024 ** 3), current // (1024 ** 3))
        local_models = {}
    results = []
    for name in names:
        if name in local_models:
            results.append(f"{name}: 이미 조절됨")
            continue
        options = (load_packs().get(name, {}).get("server") or {}).get("options", {})
        if "file-path" in options and not os.path.exists(os.path.expanduser(str(options["file-path"]))):
            results.append(f"{name}: 파일 없음")
            continue
        if options.get("gpu") is True:
            candidates: list[int] = list(TUNE_STEPS)
            committed = False
        elif isinstance(options.get("n-gpu-layers"), int):
            explicit = options["n-gpu-layers"]
            candidates = [explicit, *[s for s in TUNE_STEPS if s < explicit]]
            committed = True
        else:
            results.append(f"{name}: CPU만")
            continue
        tuned = None
        for layers in candidates:
            logger.info("모델 '%s' 조절: GPU 레이어 %d 시도", name, layers)
            _write_presets(_packs_with_layers(load_packs(), name, layers))
            if not _restart(settings):
                results.append(f"{name}: 서버를 못 띄움")
                tuned = False
                break
            if _ensure_model(_root_url(settings.llm_base_url), name):
                tuned = layers
                break
            logger.info("모델 '%s' 레이어 %d 실패 → 낮춰서 다시 시도", name, layers)
        if tuned is None:
            results.append(f"{name}: 올리기 실패")
        elif tuned is False:
            pass  # 서버를 못 띄움은 이미 적었다
        elif committed and tuned == candidates[0]:
            results.append(f"{name}: 지정값 그대로")
        elif tuned == 999:
            _write_local(name, 999)
            results.append(f"{name}: 전부 GPU로")
        else:
            _write_local(name, tuned)
            results.append(f"{name}: {tuned}개 레이어로 조절됨")
    return "\n".join(results)


def ensure(settings: Settings) -> str:
    """백엔드 실행 전 준비: ini 만들기 + 모델 확인·받기. 조절이 필요한 모델은 VRAM에 맞게 낮춰 둔다.

    이미 준비됐으면(READY 표시가 맞으면) 조절·올리기를 통째로 건너뛴다.
    """
    _write_presets(load_packs())
    start(settings)
    models = _wanted_models(settings)
    if not models:
        return "mock이라 건너뜀"
    if _ready_ok(settings, models):
        return "이미 준비됨"
    tuned = tune(settings, models)
    ready, failed = _preload_inner(settings, models)
    if failed:
        # 낡은 조절값으로 실패하면 버리고 한 번만 다시 잰다 (같은 실행에서 바로 회복)
        _drop_tuned(failed)
        logger.info("올리기 실패한 모델을 다시 조절한다: %s", ", ".join(failed))
        tuned += "\n" + tune(settings, models)
        ready, failed = _preload_inner(settings, models)
    return f"{tuned}\n{ready}"


def _sync_presets() -> None:
    """models.jsonc가 바뀌었으면 ini를 다시 만든다. 내용은 같으면 손대지 않는다.

    jsonc만 고치고 ensure를 잊은 채 백엔드를 켜도 서버가 옛날 설정으로 뜨는 일을 막는다.
    무겁지 않아서(주석 몇 줄 읽기) 매 시작 때 해도 된다. 실패해도 백엔드는 켠다.
    """
    try:
        text = render_ini(load_packs(MODELS_FILE))
        if not PRESETS.exists() or PRESETS.read_text(encoding="utf-8") != text:
            PRESETS.write_text(text, encoding="utf-8")
            logger.info("llama 프리셋 다시 만듦 (models.jsonc 변경)")
    except Exception:
        logger.warning("llama 프리셋 동기화 실패 — scripts/ensure_models.py를 직접 실행하세요", exc_info=True)


def autostart(settings: Settings, wait_for_models: bool = False) -> None:
    """백엔드 시작 때 부른다. AI를 mock으로 쓰면 아무것도 하지 않는다.

    wait_for_models가 true면 모델 조절(VRAM 맞춤)까지 다 끝낼 때까지 기다렸다가 돌아온다
    (uvicorn이 뜨기 전에 준비를 끝낼 때). false면 뒤에서 조절·받는다.
    """
    if settings.is_mock("llm") and settings.is_mock("embedding"):
        return
    _sync_presets()
    if not is_healthy(settings.llm_base_url):
        if shutil.which("llama-server") is None:
            sys.exit(
                "종료: llama-server가 없음 — "
                "macOS: brew install llama.cpp / Windows: winget install llama.cpp "
                "(직접 깔았으면 PATH 확인)"
            )
        try:
            logger.info("llama 서버 자동 실행: %s", start(settings))
        except OSError as exc:
            # 띄우지 못해도 백엔드는 켜진다 (채팅이 'AI 서버에 연결할 수 없습니다'로 알려 줌)
            logger.warning("llama 서버 자동 실행 실패: %s", exc)
            return
    if wait_for_models:
        logger.info("모델 준비: %s", ensure(settings))
    else:
        # 기본 모델은 뒤에서 받고 올린다 (몇 GB를 받는 동안 백엔드 시작을 붙잡지 않게)
        _ensure_in_background(settings)


def _is_llama(pid: int) -> bool:
    """그 번호가 정말 llama 서버인지. 컴퓨터를 다시 켜면 예전 번호를 다른 프로그램이 쓸 수 있어 끄기 전에 확인한다."""
    command = (["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"] if os.name == "nt"
               else ["ps", "-p", str(pid), "-o", "command="])
    try:
        out = subprocess.run(command, capture_output=True, text=True, errors="replace", timeout=10).stdout or ""
    except (OSError, subprocess.SubprocessError):
        return False
    return "llama" in out or SCRIPT.name in out


def _revive(settings: Settings) -> bool:
    """꺼진 llama 서버를 다시 띄우고 기본 채팅 모델을 올린다. 서버가 답하면 True."""
    pid = running_pid()
    if pid and _is_llama(pid):
        logger.warning("llama 서버가 응답하지 않아 끄고 다시 켬: %s", _kill())
    elif pid:
        PID_FILE.unlink(missing_ok=True)  # 다른 프로그램의 번호 — 건드리지 않고 표시만 지운다
    logger.warning("llama 서버가 꺼져 있어 다시 켬: %s", start(settings))
    if not _wait_server(settings.llm_base_url):
        return False
    models = _wanted_models(settings)
    if models:
        # 마지막(기본 채팅) 모델만 올린다 — 나머지는 이미 받아 두었고 쓸 때 라우터가 올린다
        _ensure_model(_root_url(settings.llm_base_url), models[-1])
    return True


def _watch_loop(settings: Settings, stopping: threading.Event) -> None:
    failures, retry = 0, RETRY_SECONDS
    while not stopping.wait(WATCH_SECONDS):
        try:
            if is_healthy(settings.llm_base_url):
                failures, retry = 0, RETRY_SECONDS
                continue
            if _stopped_file().exists():
                failures = 0
                continue
            failures += 1
            pid = running_pid()
            if failures < (HUNG_CHECKS if pid and _is_llama(pid) else DOWN_CHECKS):
                continue
            failures = 0
            if _revive(settings):
                logger.info("llama 서버가 다시 켜짐")
                continue
            logger.warning("llama 서버를 다시 켜지 못함 — %.0f초 뒤 다시 시도 (로그 %s)", retry, _log_name())
        except Exception:  # 지켜보기가 실패해도 백엔드에는 영향이 없게
            logger.exception("llama 서버 다시 켜기 실패 — %.0f초 뒤 다시 시도", retry)
        if stopping.wait(retry):
            return
        retry = min(retry * 2, RETRY_MAX_SECONDS)


def watch(settings: Settings) -> threading.Event:
    """백엔드가 켜져 있는 동안 llama 서버를 지켜보다가 꺼지면 다시 켠다. 돌려준 Event를 set하면 멈춘다."""
    stopping = threading.Event()
    if not (settings.is_mock("llm") and settings.is_mock("embedding")):
        threading.Thread(target=_watch_loop, args=(settings, stopping), name="llm-watch", daemon=True).start()
    return stopping


if __name__ == "__main__":
    command = sys.argv[1] if len(sys.argv) > 1 else "status"
    current = get_settings()
    actions = {
        "start": lambda: start(current),
        "stop": stop,
        "status": lambda: status(current),
        "preload": lambda: preload(current),
        "ensure": lambda: ensure(current),
        "children": children,
    }
    if command not in actions:
        sys.exit("사용: python -m app.core.llm_server status|start|stop|preload|ensure|children")
    print(actions[command]())

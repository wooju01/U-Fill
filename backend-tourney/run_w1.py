"""w1 재측정 (단독 실행, v06 프롬프트 고정, 30상황, medgemma2)."""
import json
import os
import random
import string
import subprocess
import sys
import time
import urllib.request

ROOT = "/tmp/u-fill-backend-exp"
BACKEND = os.path.join(ROOT, "backend")
PORT = 8001
BASE = f"http://127.0.0.1:{PORT}"


def sh(cmd):
    return subprocess.run(cmd, capture_output=True, text=True)


def server_pids():
    out = sh(["pgrep", "-f", f"uvicorn app.main:app --port {PORT}"])
    return [p for p in out.stdout.split() if p.strip()]


def healthy():
    try:
        with urllib.request.urlopen(f"{BASE}/health", timeout=5) as r:
            return r.status == 200
    except Exception:
        return False


def api(method, path, payload=None, token=""):
    data = json.dumps(payload).encode() if payload is not None else None
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(BASE + path, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=30) as r:
        return r.status, json.loads(r.read() or b"{}")


# 1. 잔재 서버 정리
for _ in range(3):
    for pid in server_pids():
        subprocess.run(["kill", pid])
    time.sleep(3)
    if not server_pids() and not healthy():
        break
print("cleanup done, strays:", server_pids(), flush=True)

# 2. 서버 기동
log = open(os.path.join(ROOT, "w1-8001.log"), "ab")
subprocess.Popen(["uv", "run", "uvicorn", "app.main:app", "--port", str(PORT)],
                 cwd=BACKEND, stdout=log, stderr=subprocess.STDOUT)
for _ in range(60):
    if healthy():
        break
    time.sleep(2)
assert healthy(), "서버 기동 실패"
print("server up", flush=True)

# 3. 평가 계정
lid = "promptw1"
lpw = "Tmp" + "".join(random.choice(string.ascii_letters + string.digits) for _ in range(12)) + "1!"
try:
    api("POST", "/api/v1/auth/signup", {"login_id": lid, "password": lpw})
except Exception as e:
    print("signup:", str(e)[:100], flush=True)

# 4. 채점
spec = json.load(open(os.path.join(ROOT, "tourney30.json"), encoding="utf-8"))
env = dict(os.environ, CHAT_EVAL_LOGIN_ID=lid, CHAT_EVAL_PASSWORD=lpw)
cmd = [sys.executable, "scripts/chat_eval.py", "--base-url", BASE,
       "--out", os.path.join(ROOT, "eval-results-tourney", "w1"),
       "--model", "medgemma2", "--only", *spec["cases"]]
proc = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True, timeout=2400)
print(proc.stdout.strip().splitlines()[-4:], flush=True)
print("STDERR tail:", proc.stderr.strip().splitlines()[-3:] if proc.stderr.strip() else [], flush=True)

# 5. 계정 삭제 (서버는 유지)
_, body = api("POST", "/api/v1/auth/login", {"login_id": lid, "password": lpw})
api("DELETE", "/api/v1/auth/me", token=body["access_token"])
print("평가 계정 삭제 완료", flush=True)

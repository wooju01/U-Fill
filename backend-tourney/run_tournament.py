"""프롬프트 10종 토너먼트 (격리 복사본 전용).

변형마다: models.jsonc의 medgemma2 overrides를 갈아끼움 -> 8001 서버 재시작
-> chat_eval 7건 (--model medgemma2) -> 통과 케이스 수 + 실패 bullet 수로 점수.
원본 backend/·원본 8000번 서버는 손대지 않음.
"""

import json
import os
import random
import re
import shutil
import string
import subprocess
import sys
import time
import urllib.request

ROOT = "/tmp/u-fill-backend-exp"
BACKEND = os.path.join(ROOT, "backend")
MODELS = os.path.join(ROOT, "models.jsonc")
BACKUP = os.path.join(ROOT, "models.jsonc.orig")
OUT = os.path.join(ROOT, "eval-results-tourney")
PORT = 8001
BASE_URL = f"http://127.0.0.1:{PORT}"
LOGIN_ID = "promptrace01"

sys.path.insert(0, BACKEND)
from app.prompts.common import COMMON  # noqa: E402


def load_jsonc(path):
    from app.prompts.loader import loads_jsonc
    with open(path, encoding="utf-8") as f:
        return loads_jsonc(f.read())


def apply_variant(base_overrides, edits):
    """replace 체인을 COMMON에 직접 적용해 완성 문자열로 만든다."""
    cur = dict(COMMON)
    for k, v in base_overrides.items():
        cur[k] = v
    out = {}
    touched = {}
    for e in edits:
        slot, old, new = e["slot"], e["old"], e["new"]
        cur_slot = touched.get(slot, cur[slot])
        if old not in cur_slot:
            raise ValueError(f"바꿀 문장이 없음 [{slot}]: {old[:50]}")
        touched[slot] = cur_slot.replace(old, new)
    for slot, text in touched.items():
        out[slot] = text
    return out


def server_pids():
    out = subprocess.run(["pgrep", "-f", f"uvicorn app.main:app --port {PORT}"],
                         capture_output=True, text=True)
    return [p for p in out.stdout.split() if p.strip()]


def stop_server():
    for _ in range(3):
        for pid in server_pids():
            subprocess.run(["kill", pid])
        for _ in range(15):
            if not server_pids() and not _port_open():
                return True
            time.sleep(1)
    # SIGTERM으로 안 죽으면(기동 중 ensure에 묶임) SIGKILL
    for pid in server_pids():
        subprocess.run(["kill", "-9", pid])
    time.sleep(3)
    return not server_pids() and not _port_open()


def _port_open():
    try:
        with urllib.request.urlopen(f"{BASE_URL}/health", timeout=2) as r:
            return r.status == 200
    except Exception:
        return False


def start_server():
    log = open(os.path.join(ROOT, "tourney-8001.log"), "ab")
    subprocess.Popen(["uv", "run", "uvicorn", "app.main:app", "--port", str(PORT)],
                     cwd=BACKEND, stdout=log, stderr=subprocess.STDOUT)
    for _ in range(60):
        try:
            with urllib.request.urlopen(f"{BASE_URL}/health", timeout=5) as r:
                if r.status == 200:
                    return True
        except Exception:
            pass
        time.sleep(2)
    return False


def api(method, path, payload=None, token=""):
    data = json.dumps(payload).encode() if payload is not None else None
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(BASE_URL + path, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=30) as r:
        return r.status, json.loads(r.read() or b"{}")


def main():
    spec_path = os.environ.get("TOURNEY_SPEC", os.path.join(ROOT, "tourney_variants.json"))
    spec = json.load(open(spec_path, encoding="utf-8"))
    os.makedirs(OUT, exist_ok=True)
    if not os.path.exists(BACKUP):
        shutil.copy(MODELS, BACKUP)
    base = load_jsonc(BACKUP)["models"]["medgemma2"].get("overrides", {})

    results = []
    created_accounts = []
    only = set(a[7:] for a in sys.argv[1:] if a.startswith("--only="))
    todo = [v for v in spec["variants"]] if not only else [v for v in spec["variants"] if v["id"] in only]
    for v in todo:
        vid = v["id"]
        print(f"=== {vid}: {v['note']} ===", flush=True)
        try:
            variant_overrides = apply_variant(base, v["edits"])
        except ValueError as e:
            print(f"[{vid}] 변형 적용 실패: {e}", flush=True)
            results.append({"id": vid, "error": str(e)})
            continue
        doc = load_jsonc(BACKUP)
        doc["models"]["medgemma2"]["overrides"] = dict(base)
        doc["models"]["medgemma2"]["overrides"].update(variant_overrides)
        with open(MODELS, "w", encoding="utf-8") as f:
            json.dump(doc, f, ensure_ascii=False, indent=2)

        # 서버 재시작하면 메모리 세션이 날아가므로 변형마다 계정을 새로 만든다
        lid = f"{LOGIN_ID}-{vid.lower()}"
        lpw = "Tmp" + "".join(random.choice(string.ascii_letters + string.digits) for _ in range(12)) + "1!"
        stop_server()
        if not start_server():
            time.sleep(10)
            if not start_server():
                print(f"[{vid}] 서버 기동 실패", flush=True)
                results.append({"id": vid, "error": "서버 기동 실패"})
                continue
        try:
            api("POST", "/api/v1/auth/signup", {"login_id": lid, "password": lpw})
            created_accounts.append((lid, lpw))
        except Exception as e:
            print(f"[{vid}] 계정 생성 실패: {str(e)[:100]}", flush=True)
            results.append({"id": vid, "error": "계정 생성 실패"})
            continue
        env = dict(os.environ, CHAT_EVAL_LOGIN_ID=lid, CHAT_EVAL_PASSWORD=lpw)
        cmd = [sys.executable, "scripts/chat_eval.py", "--base-url", BASE_URL,
               "--out", os.path.join(OUT, vid), "--model", spec["model"],
               "--only", *spec["cases"]]
        proc = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True, timeout=2400)
        tail = "\n".join(proc.stdout.strip().splitlines()[-6:])
        print(tail, flush=True)
        passed, failed, bullets = parse_report(os.path.join(OUT, vid))
        results.append({"id": vid, "note": v["note"], "passed": passed,
                        "failed": failed, "bullets": bullets})

    merged = {r["id"]: r for r in results}
    try:
        with open(os.path.join(OUT, "standings.json"), encoding="utf-8") as f:
            for r in json.load(f):
                merged.setdefault(r["id"], r)
    except (OSError, ValueError):
        pass
    with open(os.path.join(OUT, "standings.json"), "w", encoding="utf-8") as f:
        json.dump(list(merged.values()), f, ensure_ascii=False, indent=2)
    ranked = sorted([r for r in merged.values() if "passed" in r], key=lambda r: (-r["passed"], r["bullets"]))
    print("==== 최종 순위 ====", flush=True)
    for r in ranked:
        print(f"{r['id']}: {r['passed']}통과 {r['failed']}실패 bullet {r['bullets']} — {r['note']}", flush=True)

    # 정리: 원상복구 + 서버 재시작 + 평가 계정 삭제
    shutil.copy(BACKUP, MODELS)
    stop_server()
    if not start_server():
        print("정리용 서버 기동 실패 — models.jsonc는 원상복구됨", flush=True)
    for lid, lpw in created_accounts:
        try:
            _, body = api("POST", "/api/v1/auth/login", {"login_id": lid, "password": lpw})
            api("DELETE", "/api/v1/auth/me", token=body["access_token"])
            print(f"평가 계정 삭제 완료: {lid}", flush=True)
        except Exception as e:
            print(f"평가 계정 삭제 실패(수동 삭제 요망: {lid}):", str(e)[:150], flush=True)


def parse_report(outdir):
    mds = sorted(f for f in os.listdir(outdir) if f.endswith(".md"))
    if not mds:
        return 0, -1, 999
    text = open(os.path.join(outdir, mds[-1]), encoding="utf-8").read()
    passed = len(re.findall(r"^## \S+ — 통과", text, re.M))
    failed = len(re.findall(r"^## \S+ — 실패", text, re.M))
    bullets = len(re.findall(r"^  - ", text, re.M))
    return passed, failed, bullets


if __name__ == "__main__":
    main()

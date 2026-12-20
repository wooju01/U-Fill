"""하네스 5종 토너먼트 (격리 복사본 전용). 프롬프트는 v06으로 고정, medgemma2.

h1: 현 상태 (벗기기 없음·최소 폴백·개요 키워드 없음)
h2: h1 + 짝 잃은 별표 정리 (H_T1_STARS=1)
h3: h1 + 특별 도구 폴백 복원 (H_T2_FALLBACK=1)
h4: h1 + 개요 키워드 매칭 복원 (H_T3_OVERVIEW=1)
h5: h1 + 전부 (T1+T2+T3)
"""

import json
import os
import random
import string
import subprocess
import sys
import time

sys.path.insert(0, "/tmp/u-fill-backend-exp")
sys.path.insert(0, "/tmp/u-fill-backend-exp/backend")
os.chdir("/tmp/u-fill-backend-exp")

from run_tournament import (  # noqa: E402
    BACKUP,
    MODELS,
    OUT,
    api,
    apply_variant,
    load_jsonc,
    parse_report,
    server_pids,
    stop_server,
)

import urllib.request  # noqa: E402

SPEC = json.load(open("tourney_variants.json", encoding="utf-8"))
CASES = SPEC["cases"]
V06 = [v for v in SPEC["variants"] if v["id"] == "v06"][0]

HARNESS = [
    {"id": "h1", "note": "현 상태", "env": {}},
    {"id": "h2", "note": "별표 정리", "env": {"H_T1_STARS": "1"}},
    {"id": "h3", "note": "특별 도구 폴백 복원", "env": {"H_T2_FALLBACK": "1"}},
    {"id": "h4", "note": "개요 키워드 복원", "env": {"H_T3_OVERVIEW": "1"}},
    {"id": "h5", "note": "전부", "env": {"H_T1_STARS": "1", "H_T2_FALLBACK": "1", "H_T3_OVERVIEW": "1"}},
]

PORT = 8001
BASE_URL = f"http://127.0.0.1:{PORT}"


def start_server(extra_env):
    log = open(os.path.join("/tmp/u-fill-backend-exp", "harness-8001.log"), "ab")
    env = dict(os.environ)
    env.update(extra_env)
    subprocess.Popen(["uv", "run", "uvicorn", "app.main:app", "--port", str(PORT)],
                     cwd="/tmp/u-fill-backend-exp/backend", stdout=log, stderr=subprocess.STDOUT,
                     env=env)
    for _ in range(60):
        try:
            with urllib.request.urlopen(f"{BASE_URL}/health", timeout=5) as r:
                if r.status == 200:
                    return True
        except Exception:
            pass
        time.sleep(2)
    return False


def main():
    only = set(a[7:] for a in sys.argv[1:] if a.startswith("--only="))
    todo = HARNESS if not only else [h for h in HARNESS if h["id"] in only]
    if not os.path.exists(BACKUP):
        import shutil
        shutil.copy(MODELS, BACKUP)
    base = load_jsonc(BACKUP)["models"]["medgemma2"].get("overrides", {})
    prompt_overrides = apply_variant(base, V06["edits"])

    results = []
    created = []
    for h in todo:
        print(f"=== {h['id']}: {h['note']} ===", flush=True)
        doc = load_jsonc(BACKUP)
        doc["models"]["medgemma2"]["overrides"] = dict(base)
        doc["models"]["medgemma2"]["overrides"].update(prompt_overrides)
        with open(MODELS, "w", encoding="utf-8") as f:
            json.dump(doc, f, ensure_ascii=False, indent=2)
        stop_server()
        if not start_server(h["env"]):
            time.sleep(10)
            if not start_server(h["env"]):
                print(f"[{h['id']}] 서버 기동 실패", flush=True)
                results.append({"id": h["id"], "error": "서버 기동 실패"})
                continue
        lid = f"harnharness-{h['id']}"
        lpw = "Tmp" + "".join(random.choice(string.ascii_letters + string.digits) for _ in range(12)) + "1!"
        try:
            api("POST", "/api/v1/auth/signup", {"login_id": lid, "password": lpw})
            created.append((lid, lpw))
        except Exception as e:
            print(f"[{h['id']}] 계정 생성 실패: {str(e)[:100]}", flush=True)
            results.append({"id": h["id"], "error": "계정 생성 실패"})
            continue
        env = dict(os.environ, CHAT_EVAL_LOGIN_ID=lid, CHAT_EVAL_PASSWORD=lpw)
        cmd = [sys.executable, "scripts/chat_eval.py", "--base-url", BASE_URL,
               "--out", os.path.join(OUT, h["id"]), "--model", "medgemma2",
               "--only", *CASES]
        proc = subprocess.run(cmd, cwd="/tmp/u-fill-backend-exp", env=env,
                              capture_output=True, text=True, timeout=2400)
        print("\n".join(proc.stdout.strip().splitlines()[-6:]), flush=True)
        passed, failed, bullets = parse_report(os.path.join(OUT, h["id"]))
        results.append({"id": h["id"], "note": h["note"], "passed": passed,
                        "failed": failed, "bullets": bullets})

    import shutil
    merged = {r["id"]: r for r in results}
    try:
        with open(os.path.join(OUT, "harness.json"), encoding="utf-8") as f:
            for r in json.load(f):
                merged.setdefault(r["id"], r)
    except (OSError, ValueError):
        pass
    with open(os.path.join(OUT, "harness.json"), "w", encoding="utf-8") as f:
        json.dump(list(merged.values()), f, ensure_ascii=False, indent=2)
    print("==== 하네스 최종 순위 ====", flush=True)
    for r in sorted([r for r in merged.values() if "passed" in r], key=lambda r: (-r["passed"], r["bullets"])):
        print(f"{r['id']}: {r['passed']}통과 {r['failed']}실패 bullet {r['bullets']} — {r['note']}", flush=True)

    shutil.copy(BACKUP, MODELS)
    stop_server()
    start_server({})
    for lid, lpw in created:
        try:
            _, body = api("POST", "/api/v1/auth/login", {"login_id": lid, "password": lpw})
            api("DELETE", "/api/v1/auth/me", token=body["access_token"])
            print(f"평가 계정 삭제 완료: {lid}", flush=True)
        except Exception as e:
            print(f"평가 계정 삭제 실패(수동 삭제 요망: {lid}):", str(e)[:150], flush=True)


if __name__ == "__main__":
    main()

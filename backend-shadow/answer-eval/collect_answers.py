#!/usr/bin/env python3
"""답변 평가 수집기: cases-answer.json 60건을 채팅 API에 순서대로 보내 최종 답변만 모은다.

history가 있는 케이스는 앞 대화를 messages에 먼저 넣고(주어진 assistant 글 그대로)
마지막 질문의 최종 답변만 수집한다. 실패는 빈 답으로 채우지 않고 따로 기록한다.
"""

import argparse
import json
import sys
import time
import urllib.request

BASE_HEADERS = {"Content-Type": "application/json"}


def _req(url, payload, token="", timeout=300):
    headers = dict(BASE_HEADERS)
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(
        url, data=json.dumps(payload, ensure_ascii=False).encode("utf-8"), headers=headers
    )
    t0 = time.monotonic()
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            body = json.load(r)
        return body, None, time.monotonic() - t0
    except Exception as exc:
        return None, f"{type(exc).__name__}: {exc}"[:300], time.monotonic() - t0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base-url", required=True)
    ap.add_argument("--cases", default="cases-answer.json")
    ap.add_argument("--out", required=True)
    ap.add_argument("--login-id", required=True)
    ap.add_argument("--password", required=True)
    ap.add_argument("--timeout", type=float, default=300.0)
    ap.add_argument("--pause", type=float, default=2.0)
    ap.add_argument("--meta-out", default=None)
    args = ap.parse_args()

    cases = json.load(open(args.cases, encoding="utf-8"))["cases"]
    base = args.base_url.rstrip("/")

    data, err, _ = _req(f"{base}/api/v1/auth/signup",
                        {"login_id": args.login_id, "password": args.password}, timeout=60)
    data, err, _ = _req(f"{base}/api/v1/auth/login",
                        {"login_id": args.login_id, "password": args.password}, timeout=60)
    if not data or "access_token" not in data:
        print(f"로그인 실패: {err} {str(data)[:200]}")
        return 1
    token = data["access_token"]

    answers, failures, timings = {}, [], {}
    for c in cases:
        cid = c["id"]
        messages = []
        hist = c.get("history") or []
        if len(hist) >= 2:
            messages.append({"role": "user", "content": hist[0]})
            messages.append({"role": "assistant", "content": hist[1]})
        messages.append({"role": "user", "content": c["question"]})
        payload = {"messages": messages, "drug_names": c.get("drug_names", [])}
        body, err, secs = _req(f"{base}/api/v1/chat", payload, token, args.timeout)
        attempts = 1
        if (body is None or "reply" not in body) and err:
            print(f"[{cid}] 1차 실패({err}), 1회 재시도", flush=True)
            time.sleep(5)
            body, err, secs2 = _req(f"{base}/api/v1/chat", payload, token, args.timeout)
            secs += secs2
            attempts = 2
        timings[cid] = {"seconds": round(secs, 1), "attempts": attempts}
        if body and body.get("reply"):
            answers[cid] = body["reply"]
            print(f"[{cid}] ok {secs:.0f}s {len(body['reply'])}자", flush=True)
        else:
            failures.append({"id": cid, "error": err or "no-reply", "attempts": attempts})
            print(f"[{cid}] 실패: {err}", flush=True)
        time.sleep(args.pause)

    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(answers, f, ensure_ascii=False, indent=1)
    meta_path = args.meta_out or args.out.replace(".json", ".meta.json")
    with open(meta_path, "w", encoding="utf-8") as f:
        json.dump({"timings": timings, "failures": failures}, f, ensure_ascii=False, indent=1)
    lat = sorted(t["seconds"] for t in timings.values())
    print(f"수집 {len(answers)}/{len(cases)}건, 실패 {len(failures)}건")
    if lat:
        print(f"건당 지연 p50/p95: {lat[len(lat)//2]:.0f}/{lat[int(len(lat)*0.95)]:.0f}s")
    print(f"답변: {args.out} / 실패·지연: {meta_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

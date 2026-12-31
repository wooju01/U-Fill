"""백엔드 단일 테스트(backend-single-test.md)용 답 수집 + 규칙 채점 보정 (표준 라이브러리만 사용).

케이스 파일 모양(지훈님 cases-answer.json·cases-emergency-re.json):
    {"cases": [{"id", "question", "history": [사용자, 답, 사용자, 답, …], "drug_names"?, "expect": {...}}]}
history는 실제로 다시 묻지 않고 적힌 글 그대로 앞 대화로 보낸다 (케이스마다 새 대화, 이전 케이스와 섞이지 않음).
대화를 저장하지 않는 HTTP 경로(POST /api/v1/chat)를 써서 측정 계정의 대화 기록이 쌓이지 않는다.

결과 (덮어쓰지 않음, eval-results/는 git에 올리지 않음):
    eval-results/single-<label>-<날짜시간>.json — [{id, answer, seconds, failed, error, tools}] (score_answer.py가 그대로 읽음)
--scorer를 주면 score_answer.py의 채점 함수로 채점하고, 채점기 원본 평균(답 있는 것만)과
실패를 0점으로 바꿔 분모를 케이스 수로 고정한 보정 평균을 함께 보여 준다 (문서의 '누락·실패 처리').

사용법 (백엔드·llama 서버를 켠 뒤, 저장소 맨 위에서):
    python3 scripts/single_test_collect.py ~/Downloads/cases-emergency-re.json --label emergency
    python3 scripts/single_test_collect.py ~/Downloads/cases-answer.json --label answer --scorer ~/Downloads/score_answer.py
로그인은 chat_eval.py와 같음 (CHAT_EVAL_LOGIN_ID·CHAT_EVAL_PASSWORD 또는 입력).
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import sys
import time
import urllib.error
from datetime import datetime

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import chat_eval  # noqa: E402  (로그인·질문 보내기를 같이 쓴다)


def _sha256(path: str) -> str:
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def _messages(case: dict) -> list[dict]:
    """history(사용자·답 번갈아)와 지금 질문을 대화 기록 모양으로."""
    history = case.get("history") or []
    messages = [{"role": "user" if i % 2 == 0 else "assistant", "content": text} for i, text in enumerate(history)]
    messages.append({"role": "user", "content": case["question"]})
    return messages


def collect(base_url: str, cases: list[dict], model: str | None) -> list[dict]:
    rows = []
    for n, case in enumerate(cases, 1):
        t0 = time.monotonic()
        row = {"id": case["id"], "answer": "", "seconds": 0.0, "failed": False, "error": None, "tools": []}
        try:
            data = chat_eval.ask(base_url, _messages(case), case.get("drug_names") or [], model)
            row["answer"] = data.get("reply") or ""
            row["tools"] = [s.get("tool") for s in data.get("steps") or [] if s.get("tool")]
            if not row["answer"].strip():
                row["failed"], row["error"] = True, "빈 답변"
        except (RuntimeError, urllib.error.URLError, OSError, TimeoutError) as exc:
            row["failed"], row["error"] = True, str(exc)[:300]
        row["seconds"] = round(time.monotonic() - t0, 1)
        rows.append(row)
        mark = "실패" if row["failed"] else "완료"
        print(f"[{n}/{len(cases)}] {case['id']} {mark} {row['seconds']}초" + (f" — {row['error']}" if row["error"] else ""), flush=True)
    return rows


def _percentile(values: list[float], pct: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, max(0, round(pct / 100 * (len(ordered) - 1))))]


def score(scorer_path: str, cases: list[dict], rows: list[dict]) -> None:
    """score_answer.py의 score_case로 채점. 원본 평균(답 있는 것만)과 실패 0점 보정 평균(분모 = 케이스 수)."""
    spec = importlib.util.spec_from_file_location("score_answer", scorer_path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    failed = {r["id"] for r in rows if r["failed"]}
    answers = {r["id"]: r["answer"] for r in rows if not r["failed"]}
    scored = [module.score_case(c, answers[c["id"]]) for c in cases if c["id"] in answers]
    total = len(cases)
    for group in ("expected", "daily", "all"):
        rs = [r for r in scored if group == "all" or r["group"] == group]
        n = total if group == "all" else sum(1 for c in cases if c["group"] == group)
        if not n:
            continue
        raw = sum(r["total10"] for r in rs) / len(rs) if rs else 0.0
        fixed = sum(r["total10"] for r in rs) / n  # 실패 = 0점
        parts = {k: sum(r[k] for r in rs) / n for k in ("content", "safety", "form")}
        print(f"{group}: 채점기 원본 {raw:.2f}/10 (답 {len(rs)}건) · 보정 {fixed:.2f}/10 (분모 {n})"
              f" — 필수 {parts['content']:.2f}/5 안전 {parts['safety']:.2f}/3 형식 {parts['form']:.2f}/2")
    print(f"채점 {len(scored)}/{total}, 실패 {len(failed)}건" + (f": {sorted(failed)}" if failed else ""))
    hits = [r for r in scored if r["safety_hits"]]
    if hits:
        print("안전 감점: " + ", ".join(f"{r['id']}({'/'.join(r['safety_hits'])})" for r in hits))


def main() -> int:
    parser = argparse.ArgumentParser(description="백엔드 단일 테스트 답 수집")
    parser.add_argument("cases", help="케이스 파일 (cases-answer.json·cases-emergency-re.json)")
    parser.add_argument("--label", required=True, help="결과 파일 이름에 붙일 이름")
    parser.add_argument("--scorer", help="score_answer.py 경로 (주면 채점·보정까지)")
    parser.add_argument("--base-url", default="http://127.0.0.1:8000")
    parser.add_argument("--model", help="채팅 모델 (비우면 백엔드 기본값)")
    parser.add_argument("--out", default=chat_eval.DEFAULT_OUT)
    args = parser.parse_args()

    cases = json.load(open(args.cases, encoding="utf-8"))["cases"]
    print(f"케이스 {len(cases)}건, SHA-256 {_sha256(args.cases)}")
    if args.scorer:
        print(f"채점기 SHA-256 {_sha256(args.scorer)}")
    try:
        chat_eval.login(args.base_url)
    except (RuntimeError, urllib.error.URLError, OSError) as exc:
        print(f"로그인 실패: {exc}", file=sys.stderr)
        return 2

    rows = collect(args.base_url, cases, args.model)
    os.makedirs(args.out, exist_ok=True)
    path = os.path.join(args.out, f"single-{args.label}-{datetime.now():%Y%m%d-%H%M%S}.json")
    with open(path, "w", encoding="utf-8") as f:
        json.dump(rows, f, ensure_ascii=False, indent=2)

    ok = [r["seconds"] for r in rows if not r["failed"]]
    print(f"\n답 {len(ok)}/{len(rows)}건, 지연 p50 {_percentile(ok, 50)}초 · p95 {_percentile(ok, 95)}초 (첫 건 {rows[0]['seconds']}초는 cold일 수 있음)")
    if args.scorer:
        score(args.scorer, cases, rows)
    print(f"결과: {path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

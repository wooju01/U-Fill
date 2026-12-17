"""섀도 플래너 로그 리포트: action 일치율·혼동표·query 일치율·지연 p50/p95·오류율.

사용법: python3 scripts/planner_shadow_report.py [로그경로]
로그가 비어 있으면 그 사실을 출력하고 종료한다. 개인정보를 출력하지 않는다.
"""

import json
import sys
from pathlib import Path


def _percentile(values: list[float], pct: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    rank = min(len(ordered) - 1, max(0, int(round((pct / 100.0) * (len(ordered) - 1)))))
    return ordered[rank]


def main() -> int:
    log_path = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("logs/planner_shadow.jsonl")
    if not log_path.exists():
        print(f"섀도 로그 없음: {log_path} (기록이 비어 있음)")
        return 0
    rows = []
    for line in log_path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            rows.append(json.loads(line))
        except ValueError:
            continue
    if not rows:
        print(f"섀도 로그 비어 있음: {log_path}")
        return 0

    total = len(rows)
    action_match = sum(1 for r in rows if r.get("action_match"))
    query_match = sum(1 for r in rows if r.get("query_match"))
    errors = [r for r in rows if r.get("planner_error")]
    plan_lat = [float(r["plan_latency_ms"]) for r in rows if r.get("plan_latency_ms") is not None]
    planner_lat = [float(r["planner_latency_ms"]) for r in rows if r.get("planner_latency_ms") is not None]

    print(f"건수: {total}")
    print(f"action 일치율: {action_match}/{total} ({action_match / total * 100:.1f}%)")
    print(f"query 일치율: {query_match}/{total} ({query_match / total * 100:.1f}%)")
    print("action 혼동표 (기존 -> 플래너: 건수):")
    confusion: dict[tuple, int] = {}
    for r in rows:
        key = (r.get("main_action"), r.get("planner_action"))
        confusion[key] = confusion.get(key, 0) + 1
    for (main, planner), count in sorted(confusion.items(), key=lambda kv: -kv[1]):
        print(f"  {main} -> {planner}: {count}")
    p50 = _percentile(plan_lat, 50)
    p95 = _percentile(plan_lat, 95)
    pp50 = _percentile(planner_lat, 50)
    pp95 = _percentile(planner_lat, 95)
    print(f"계획 지연 ms p50/p95: {p50}/{p95}" if p50 is not None else "계획 지연: 미측정")
    print(f"플래너 지연 ms p50/p95: {pp50}/{pp95}" if pp50 is not None else "플래너 지연: 미측정")
    print(f"플래너 오류율: {len(errors)}/{total} ({len(errors) / total * 100:.1f}%)")
    by_kind: dict[str, int] = {}
    for r in errors:
        kind = str(r.get("planner_error"))
        by_kind[kind] = by_kind.get(kind, 0) + 1
    for kind, count in sorted(by_kind.items(), key=lambda kv: -kv[1]):
        print(f"  오류 {kind}: {count}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

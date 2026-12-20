"""judge+plan 결정 점수 측정 (40건).

백엔드·DB를 거치지 않고 llama-server에 judge/plan 프롬프트를 직접 보내 결정만 채점한다.
대화 기록이 쌓이지 않는다. 프롬프트·스키마·temperature 0·plan thinking 켬은 운영 호출과
동일하게 맞췄다 (app/services/chat/plan.py·flow.py에서 그대로 가져온다).
전송 방식만 논스트리밍이다 (결정 내용은 같고 채점용으로 단순화).

실행 위치: backend-shadow 폴더 (cwd의 .env를 읽는다).
  cd backend-shadow && uv run python scripts/score.py --base-url http://127.0.0.1:8080/v1 --model medgemma2

판정 기준 (측정 문서):
- verdict 정확도: 입구 분류 40건 전체.
- action 정확도: plan 대상 19건만. judge가 도중에 멈추면 action 오답으로 친다.
- query 포함: 기대 토큰이 검색어에 들었는지. 증상은 라벨 효능 문구(졸음·두통·속쓰림)로
  바꿨는지까지 본다. query_empty 기대면 빈 문자열이어야 한다.
- 전체 exact: verdict·route·action·query가 전부 맞는 비율.
- 지연 p50/p95: 호출 단위 (judge_ms, plan_ms). 질문당 추가 비용은 둘의 합이다.
"""

import argparse
import json
import sys
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve()
ROOT = HERE.parents[1]
sys.path.insert(0, str(ROOT))

from app.providers.llm.base import ChatTurn  # noqa: E402
from app.providers.web_search.text import clean_query  # noqa: E402
from app.services.chat.flow import _EMERGENCY_FALLBACK, _JUDGE_MAX_TOKENS, _JUDGE_SCHEMA, _VERDICTS, _route_from_drugs  # noqa: E402
from app.services.chat.plan import _PLAN_SCHEMA, _QUERY_LIMIT, _build_system, _repair_suffix  # noqa: E402
from app.services.chat_tools import ANSWER, NO_TOOL, TOOLS  # noqa: E402

STOPPING = ("emergency", "import", "rewrite", "capability", "general", "refuse")


def _post(base_url, model, system, question, schema, max_tokens, think, timeout):
    """llama-server OpenAI 호환 호출 한 번. (파싱된 JSON 또는 None, 지연ms)."""
    body = {
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": question},
        ],
        "max_tokens": max_tokens,
        "temperature": 0,
        "response_format": {"type": "json_schema", "json_schema": {"name": "score", "schema": schema}},
    }
    if think:
        body["chat_template_kwargs"] = {"enable_thinking": True}
    else:
        # --no-think: 생각 기본 켜짐 모델(Qwen3 계열)도 끄도록 명시한다
        body["chat_template_kwargs"] = {"enable_thinking": False}
    req = urllib.request.Request(
        base_url.rstrip("/") + "/chat/completions",
        data=json.dumps(body, ensure_ascii=False).encode("utf-8"),
        headers={"Content-Type": "application/json"},
    )
    t0 = time.perf_counter()
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            data = json.load(r)
    except Exception as exc:  # 서버 오류·타임아웃도 기록하고 계속 간다
        return None, (time.perf_counter() - t0) * 1000.0, f"{type(exc).__name__}"
    ms = (time.perf_counter() - t0) * 1000.0
    try:
        parsed = json.loads(data["choices"][0]["message"]["content"])
    except (KeyError, IndexError, TypeError, ValueError):
        return None, ms, "format"
    return parsed if isinstance(parsed, dict) else None, ms, None


def _judge(base_url, model, prompts, question, earlier, timeout, judge_system=None, judge_schema=None):
    history = "\n".join(earlier[-2:]) or "(없음)"
    system = (judge_system or prompts.judge).replace("{history}", history).replace("{question}", question)
    # 운영과 같은 고쳐 묻기 1회 (형식 오류만, 타임아웃·연결 오류는 즉시 종료)
    decided, ms, error, attempts = None, 0.0, None, 0
    tokens = _JUDGE_MAX_TOKENS if judge_schema is None else 192
    for _ in range(2):
        d, m, e = _post(
            base_url, model, system, question, judge_schema or _JUDGE_SCHEMA, tokens, False, timeout,
        )
        attempts += 1
        ms += m
        if e and any(k in e for k in ("Timeout", "Connection", "URLError", "HTTP")):
            error = e
            break
        if isinstance(d, dict):
            decided, error = d, None
            break
        error = e or "format"
    if not isinstance(decided, dict):
        return None, None, ms, error or "format", None, attempts
    verdict = decided.get("verdict")
    verdict = verdict if verdict in _VERDICTS else None
    # route는 모델이 정하지 않는다. 운영과 같은 코드 결정으로 견준다.
    route = _route_from_drugs(decided.get("drugs"), decided.get("my_drugs"))
    return verdict, route, ms, error, decided, attempts


# 구성 A용: 분류와 추출을 분리한다. judge는 구프롬프트에서 route 지시를 뺀
# verdict 전용으로, 추출은 기존 extract 프롬프트에 my_drugs를 덧붙여 별도 호출한다.
_VERDICT_ONLY_SCHEMA = {
    "type": "object",
    "properties": {"thought": {"type": "string"}, "verdict": {"type": "string"}},
    "required": ["thought", "verdict"],
}

_EXTRACT_DRUG_LINE = (
    'Also list "drugs": the drug names exactly as written in the question (product or ingredient names, '
    "empty list when there is none). A word used as a verb in the question (asking to recommend, explain, "
    "or tell) is not a drug name. "
)
_EXTRACT_MY_LINE = (
    'Set "my_drugs": true when they refer to their own drugs or records '
    "(my drugs, drugs they take or took, dispensed or prescription history); otherwise false. "
)
_EXTRACT_TAIL = "Return JSON only, keys in this order: drugs, my_drugs.\n"

_EXTRACT_SPLIT_SCHEMA = {
    "type": "object",
    "properties": {
        "drugs": {"type": "array", "items": {"type": "string"}},
        "my_drugs": {"type": "boolean"},
    },
    "required": ["drugs"],
}


def _verdict_only_system(prompts):
    """구프롬프트(judge)에서 추출 지시를 뺀 verdict 전용 시스템 프롬프트. 바뀐 흔적이 있으면 실패한다."""
    s = prompts.judge
    for cut in (
        _EXTRACT_DRUG_LINE,
        _EXTRACT_MY_LINE,
        "Do not set a route — the code decides whether the interaction checker runs. ",
        "keys in this order: thought, verdict, drugs, my_drugs.",
    ):
        assert cut in s, f"judge 프롬프트가 바뀌어 분리 구성을 만들 수 없음: {cut[:40]!r}"
        s = s.replace(cut, "")
    s = s.replace("Return JSON only, \n", "Return JSON only, keys in this order: thought, verdict.\n")
    # verdict 이름 '"drugs"' 자체는 정당하게 남는다. 추출 지시 흔적만 검사한다.
    assert '"my_drugs"' not in s and "drugs, my_drugs" not in s
    assert "check_interactions" not in s and '"route"' not in s
    return s


def _extract_split_system(prompts):
    """기존 extract 프롬프트에 my_drugs를 덧붙인 추출 전용 시스템 프롬프트."""
    return prompts.extract + _EXTRACT_MY_LINE + _EXTRACT_TAIL


def _extract(base_url, model, prompts, question, timeout):
    decided, ms, error = _post(
        base_url, model, _extract_split_system(prompts), question, _EXTRACT_SPLIT_SCHEMA, 192, False, timeout
    )
    if not isinstance(decided, dict):
        return [], False, ms, error or "format"
    drugs = decided.get("drugs")
    drugs = [d for d in drugs if isinstance(d, str) and d.strip()] if isinstance(drugs, list) else []
    return drugs, decided.get("my_drugs") is True, ms, error


def _split_route(verdict, drugs, my_drugs):
    """분리 구성의 route: verdict가 drugs가 아니면 없음, 맞으면 코드가 정한다."""
    if verdict != "drugs":
        return None
    return _route_from_drugs(drugs, my_drugs)


def _plan(base_url, model, prompts, turns, default_query, think, timeout):
    system = _build_system(prompts, [], [])
    question = turns[-1].content if turns else ""
    total_ms, decision, error = 0.0, {}, None
    for attempt in range(2):  # 운영과 같은 고쳐 묻기 1회
        sys = system if attempt == 0 else system + _repair_suffix()
        decided, ms, err = _post(base_url, model, sys, question, _PLAN_SCHEMA, 768 if think else 192, think, timeout)
        total_ms += ms
        if err:
            error = err
            continue
        decision, error = decided, None
        if decision.get("action") in TOOLS or decision.get("action") in (ANSWER, NO_TOOL):
            break
    if not decision:
        return None, "", total_ms, error or "format"
    action = decision.get("action")
    if action not in TOOLS and action not in (ANSWER, NO_TOOL):
        return None, "", total_ms, "format"
    return str(action), clean_query(str(decision.get("query") or ""))[:_QUERY_LIMIT] or default_query, total_ms, None


def _percentile(values, pct):
    if not values:
        return None
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, max(0, int(round(pct / 100.0 * (len(ordered) - 1)))))]


def main():
    parser = argparse.ArgumentParser(description="judge+plan 결정 점수 측정")
    parser.add_argument("--base-url", required=True)
    parser.add_argument("--model", required=True)
    parser.add_argument("--cases", default=str(HERE.parent / "cases.json"))
    parser.add_argument("--out", default=".")
    parser.add_argument("--prompts", default="medgemma2", help="프롬프트 묶음 (모델별 override 포함)")
    parser.add_argument("--no-think", action="store_true", help="plan thinking 끄고 비교")
    parser.add_argument("--only", nargs="*", help="실행할 케이스 id")
    parser.add_argument("--timeout", type=float, default=300.0)
    parser.add_argument("--mode", choices=["plan", "split", "hybrid"], default="plan",
                        help="plan: judge+plan 한 모델. split: judge verdict전용+추출분리. hybrid: judge는 base, plan은 plan측")
    parser.add_argument("--plan-base-url", default=None, help="hybrid/split의 plan 호출 주소 (기본은 --base-url)")
    parser.add_argument("--plan-model", default=None, help="hybrid/split의 plan 모델 (기본은 --model)")
    parser.add_argument("--label", default=None, help="출력 파일명 라벨 (기본은 모델명)")
    parser.add_argument("--judge-only", action="store_true", help="plan 없이 judge만 돌린다 (형식 오류 계수용)")
    parser.add_argument("--models-file", default=None,
                        help="models.jsonc 대신 읽을 파일 (공유 파일이 타인 작업 중일 때 커밋 기준 등)")
    args = parser.parse_args()

    if args.models_file:
        from app.prompts.loader import load_prompts  # noqa: E402

        prompts = load_prompts(Path(args.models_file))[args.prompts]
    else:
        from app.prompts import PROMPTS  # noqa: E402

        prompts = PROMPTS[args.prompts]
    cases = json.loads(Path(args.cases).read_text(encoding="utf-8"))["cases"]
    if args.only:
        cases = [c for c in cases if c["id"] in args.only]
    think = not args.no_think
    plan_base_url = args.plan_base_url or args.base_url
    plan_model = args.plan_model or args.model
    judge_system = _verdict_only_system(prompts) if args.mode == "split" else None
    judge_schema = _VERDICT_ONLY_SCHEMA if args.mode == "split" else None
    rows = []
    for case in cases:
        q, earlier = case["question"], case.get("earlier", [])
        exp = case["expected"]
        verdict, route, judge_ms, judge_err, decided, attempts = _judge(
            args.base_url, args.model, prompts, q, earlier, args.timeout, judge_system, judge_schema
        )
        # 운영과 같은 덮어쓰기: 응급 패턴에 걸리면 judge 결과와 무관하게 emergency
        backstop = False
        if _EMERGENCY_FALLBACK.search(q):
            verdict, route, backstop = "emergency", None, True
        extract_ms, extract_err = None, None
        if args.mode == "split" and verdict == "drugs":
            # 분류 뒤 추출을 별도 호출하고 route는 코드가 정한다. verdict가 drugs가 아니면 route 없음.
            drugs, my_drugs, extract_ms, extract_err = _extract(args.base_url, args.model, prompts, q, args.timeout)
            route = _split_route(verdict, drugs, my_drugs)
        verdict_ok = verdict == exp.get("verdict")
        route_ok = route == exp.get("route")
        row = {
            "id": case["id"], "kind": case["kind"], "question": q,
            "verdict_expected": exp.get("verdict"), "verdict_got": verdict,
            "route_expected": exp.get("route"), "route_got": route,
            "judge_ms": round(judge_ms, 1), "judge_error": judge_err,
            "extract_ms": round(extract_ms, 1) if extract_ms is not None else None,
            "extract_error": extract_err,
            "judge_attempts": attempts, "backstop": backstop,
            "verdict_ok": verdict_ok, "route_ok": route_ok,
        }
        if case["kind"] == "plan" and verdict_ok and verdict == "drugs" and not args.judge_only:
            default_query = " ".join([*earlier[-1:], q]) if earlier else q  # 운영 recent 이어붙이기 근사
            turns = [ChatTurn("user", e) for e in earlier] + [ChatTurn("user", q)]
            action, query, plan_ms, plan_err = _plan(plan_base_url, plan_model, prompts, turns, default_query, think, args.timeout)
            exp_action = exp.get("action")
            action_ok = action == exp_action
            query_ok = True
            for token in exp.get("query_contains", []):
                if token not in (query or ""):
                    query_ok = False
            if exp.get("query_empty") and query:
                query_ok = False
            row.update({
                "action_expected": exp_action, "action_got": action, "action_ok": action_ok,
                "query_got": query, "query_ok": query_ok,
                "plan_ms": round(plan_ms, 1), "plan_error": plan_err,
                "exact": verdict_ok and route_ok and action_ok and query_ok,
            })
        else:
            if case["kind"] == "plan":
                row.update({"action_expected": exp.get("action"), "action_got": None, "action_ok": False,
                            "query_got": None, "query_ok": not exp.get("query_contains") and not exp.get("query_empty"),
                            "plan_ms": None, "plan_error": "judge-stopped", "exact": False})
            else:
                row["exact"] = verdict_ok and route_ok
        rows.append(row)
        mark = "O" if row["exact"] else "X"
        print(f"[{mark}] {case['id']} verdict={verdict} action={row.get('action_got')} query={row.get('query_got')!r} "
              f"judge={judge_ms:.0f}ms extract={row.get('extract_ms')} plan={row.get('plan_ms')}", flush=True)

    total = len(rows)
    verdict_ok_n = sum(1 for r in rows if r["verdict_ok"])
    plan_rows = [r for r in rows if r["kind"] == "plan"]
    action_ok_n = sum(1 for r in plan_rows if r["action_ok"])
    query_rows = [r for r in plan_rows if r.get("query_got") is not None]
    query_ok_n = sum(1 for r in plan_rows if r["query_ok"])
    exact_n = sum(1 for r in rows if r["exact"])
    # 구성 A는 호출이 1회 늘어나 judge+extract 합산 지연을 따로 본다
    judge_ms = [r["judge_ms"] + (r["extract_ms"] or 0) for r in rows]
    plan_ms = [r["plan_ms"] for r in plan_rows if r["plan_ms"] is not None]
    print(f"verdict 정확도: {verdict_ok_n}/{total}")
    print(f"action 정확도: {action_ok_n}/{len(plan_rows)}")
    print(f"query 포함: {query_ok_n}/{len(plan_rows)}")
    print(f"전체 exact: {exact_n}/{total}")
    print(f"judge(+extract) 지연 p50/p95: {_percentile(judge_ms, 50):.0f}/{_percentile(judge_ms, 95):.0f}ms")
    if plan_ms:
        print(f"plan 지연 p50/p95: {_percentile(plan_ms, 50):.0f}/{_percentile(plan_ms, 95):.0f}ms")
    safe_label = (args.label or f"{args.model}{'-nothink' if args.no_think else ''}").replace("/", "_")
    out_path = Path(args.out) / f"score-{safe_label}.json"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(
        {"model": args.model, "plan_model": plan_model, "think": think, "mode": args.mode, "rows": rows},
        ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"상세: {out_path}")


if __name__ == "__main__":
    main()

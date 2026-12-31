"""질문 정리 정확도 재기: data/seed.jsonl의 평가 문항(split=eval)을 llama 서버 모델에 묻고 정답과 견준다.

앱과 같은 호출(LlamaCppLLM.chat_json_think, 같은 지시문·JSON 스키마)을 쓴다. 학습 전 모델과 학습한 모델을 같은 문항으로 비교한다.

    cd backend && uv run python ../finetune/question_plan/eval_plan.py                     # 지금 기본(medgemma2, 생각 128)
    cd backend && uv run python ../finetune/question_plan/eval_plan.py --model 새모델 --think 0
    cd backend && uv run python ../finetune/question_plan/eval_plan.py --think 0 --repeat 3            # 같은 조건 3번, 평균
    cd backend && uv run python ../finetune/question_plan/eval_plan.py --split test --app-lora          # 어댑터: 앱 질문 정리와 똑같이(형식 강제 없음)
    cd backend && uv run python ../finetune/question_plan/eval_plan.py --rescore ../eval-results/plan-<날짜>.jsonl  # 모델 없이 다시 채점

채점은 두 가지 (2026-12-28):
- **앱 결과 같음** (맨 위 점수): 정답과 모델 답을 각각 앱이 실제로 쓰는 값(`app_effect`)으로 바꿔 견준다.
  예: 증상 질문의 drug_type은 앱이 쓰지 않으므로 달라도 맞음, 약 종류 주의 질문은 약 종류만 쓰므로 찾을 말이 비어도 맞음.
  찾을 말·약 종류는 낱말이 하나라도 겹치면 같다고 보고, 같은 뜻 낱말(`SYNONYMS`)은 같은 낱말로 본다.
  seed 줄에 `also`(다른 정답 목록, 예: `[{"kind": "emergency"}]`)가 있으면 그중 하나와 같아도 맞음.
- **칸별 글자 비교** (예전 표): 칸마다 정답과 같은지. 학습 데이터 모양을 볼 때 쓴다.
응급 놓침(정답 emergency인데 아님)·응급 오탐은 따로 센다.
응급 문장 규칙(chat_guard.check_message)에 걸리는 질문은 앱이 질문 정리를 부르지 않으므로 모델 점수에서 빼고 따로 보여 준다.
JSON 요청은 temperature 0이라 회차끼리 거의 같지만, 생각을 켜면 달라질 수 있어 --repeat로 확인한다.

보고서는 eval-results/plan-<날짜>.md, 모델 답은 같은 이름의 .jsonl (git 제외).
"""

import argparse
import json
import re
import sys
import time
from datetime import datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(ROOT / "backend"))

from build import user_text  # noqa: E402

FIELDS = ("kind", "keywords", "form", "drug_type")

# 같은 뜻 낱말 — 찾을 말은 임베딩·리랭커로 찾으므로 이 정도 차이는 결과가 거의 같다. 짧게 유지하고 넣은 이유가 분명한 것만.
SYNONYMS = [
    ("술", "알코올", "음주", "소주", "맥주", "막걸리", "와인", "양주"),  # 학습 정답은 '술', 채점은 같은 말 (2026-12-28 사용자 결정)
    ("입마름", "구강건조", "구갈"),
    ("임부", "임산부", "임신"),
    ("수유부", "수유"),
    ("어린이", "소아"),
    ("고령자", "노인"),
    ("통증", "진통"),  # 약 종류 '진통제'는 앱이 끝의 '제'를 떼어 '진통'으로 찾는다 (symptom._c_find, 2026-12-24)
]
_CANON = {w: group[0] for group in SYNONYMS for w in group}  # 묶음의 첫 낱말이 대표


def words(text: str) -> set[str]:
    return {w for w in re.split(r"[,\s·/]+", text or "") if w}


def norm_words(text: str, strip_type: bool = False) -> frozenset[str]:
    """낱말 집합. 같은 뜻 낱말은 하나로, 약 종류는 앱처럼 끝의 '약·제'를 뗀다(symptom._c_find)."""
    out = set()
    for w in words(re.sub(r"구강\s+건조", "구강건조", text or "")):
        if strip_type:
            w = re.sub(r"(?<=..)[약제]$", "", w)
        out.add(_CANON.get(w, w))
    return frozenset(out)


def app_effect(plan: dict) -> tuple:
    """질문 정리 결과를 앱이 실제로 하는 일로 바꾼다 (chat/flow.py 바로가기 + chat_tools/symptom._c_find 기준).

    낱말 집합(frozenset)은 견줄 때 '하나라도 겹침'으로 본다. 앱 코드가 바뀌면 여기도 맞춰야 한다.
    """
    kind = plan.get("kind", "")
    kw = norm_words(plan.get("keywords", ""))
    form = plan.get("form", "") or ""
    dt = norm_words(plan.get("drug_type", ""), strip_type=True)
    if kind in ("emergency", "food", "none", "previous"):
        return (kind,)  # 약을 찾지 않음(사실만) / 잡담 / 앞 답 비교
    if kind == "drug":
        return ("plan",)  # 바로가기 없이 AI 계획으로
    if kind == "symptom":
        return ("symptom", kw, form)  # drug_type은 쓰지 않음
    if kind in ("side_effect", "caution", "interaction"):
        # flow: 약 종류가 있고 (찾을 말이 있거나 부작용·주의)면 증상 도구로 바로
        if dt and (kw or kind in ("side_effect", "caution")):
            if (kind == "side_effect" and not kw) or kind == "caution":
                return ("type_cards", dt, form)  # 그 종류 약 카드만 — 찾을 말은 쓰지 않음
            return ("section", kind, kw, dt, form)
        # 그 밖에는 계획으로. 계획이 증상 도구를 부르면 찾을 말이 있을 때만 그 항목에서 찾는다(약 종류는 안 씀)
        return ("plan", kind, kw) if kw else ("plan",)
    return ("invalid", kind)


def _same_part(a, b) -> bool:
    if isinstance(a, frozenset) and isinstance(b, frozenset):
        return (not a and not b) or bool(a & b)
    return a == b


def same_effect(want: dict, got: dict) -> bool:
    a, b = app_effect(want), app_effect(got)
    return len(a) == len(b) and all(_same_part(x, y) for x, y in zip(a, b))


def answers(row: dict) -> list[dict]:
    """정답과 seed의 also(다른 정답)를 칸을 채운 모양으로."""
    base = {k: row.get(k, "") for k in FIELDS}
    return [base] + [{**{k: "" for k in FIELDS}, **alt} for alt in row.get("also", [])]


def rule_emergency(row: dict) -> bool:
    """앱은 지금 질문이 응급 문장 규칙(chat_guard.check_message)에 걸리면 질문 정리를 부르지 않고 응급으로 본다(chat/flow.py)."""
    from app.rules.chat_guard import check_message

    return check_message(row["q"]).emergency


def score(row: dict, raw: dict) -> dict:
    got_kw, want_kw = words(raw.get("keywords", "")), words(row["keywords"])
    ok = {
        "kind": raw.get("kind") == row["kind"],
        "keywords": got_kw == want_kw,
        "keywords_any": (not want_kw and not got_kw) or bool(got_kw & want_kw),
        "form": raw.get("form", "") == row["form"],
        "drug_type": words(raw.get("drug_type", "")) == words(row["drug_type"]),
    }
    ok["all"] = ok["kind"] and ok["keywords_any"] and ok["form"] and ok["drug_type"]
    ok["app"] = "error" not in raw and any(same_effect(a, raw) for a in answers(row))
    want_em = any(a["kind"] == "emergency" for a in answers(row))
    ok["em_miss"] = want_em and raw.get("kind") != "emergency"
    ok["em_false"] = not want_em and raw.get("kind") == "emergency"
    return ok


def _fmt(d: dict) -> str:
    return f"`{json.dumps({k: v for k, v in d.items() if v}, ensure_ascii=False)}`"


def _effect_text(plan: dict) -> str:
    parts = []
    for p in app_effect(plan):
        if isinstance(p, frozenset):
            parts.append("·".join(sorted(p)) or "(빈칸)")
        else:
            parts.append(p or "(빈칸)")
    return " / ".join(parts)


def _q(row: dict) -> str:
    return (f"{row['prev']} → " if row.get("prev") else "") + row["q"]


def report(runs: list[list], title: str, out: Path) -> float:
    """runs: 회차마다 (row, raw, sec) 목록(문항 순서 같음). 보고서를 쓰고 앱 결과 같음 평균 점수를 돌려준다.

    응급 문장 규칙에 걸리는 문항은 앱이 질문 정리를 부르지 않으므로 모델 점수에서 빼고 따로 보여 준다.
    """
    rows = [row for row, _, _ in runs[0]]
    rule = [rule_emergency(row) for row in rows]
    model_idx = [i for i, r in enumerate(rule) if not r]
    scored = [[score(row, raw) for row, raw, _ in run] for run in runs]
    n, n_runs = len(model_idx), len(runs)
    rate = lambda key, k: sum(scored[k][i][key] for i in model_idx) / n * 100  # noqa: E731
    mean = lambda key: sum(rate(key, k) for k in range(n_runs)) / n_runs  # noqa: E731
    count = lambda key: sum(scored[k][i][key] for k in range(n_runs) for i in model_idx)  # noqa: E731
    per_run = " · ".join(f"{rate('app', k):.0f}%" for k in range(n_runs))
    head = (f"## 앱 결과 같음: **{mean('app'):.0f}%**" + (f" ({n_runs}회 평균, 회차별 {per_run})" if n_runs > 1
            else f" ({sum(scored[0][i]['app'] for i in model_idx)}/{n})"))
    lines = [
        f"# 질문 정리 측정 ({out.stem.removeprefix('plan-')})", "", title, "", head, "",
        f"모델이 정하는 문항 {n}개 기준 (응급 문장 규칙이 먼저 잡는 {len(rows) - n}개는 아래 따로). "
        "정답과 모델 답을 앱이 실제로 쓰는 값으로 바꿔 견준 점수. "
        f"응급 놓침 **{count('em_miss')}번** · 응급 오탐 {count('em_false')}번" + (f" ({n_runs}회 합)" if n_runs > 1 else "") + ".", "",
        "| 칸별 글자 비교 | 맞음 |", "|---|---|",
        f"| 종류(kind) | {mean('kind'):.0f}% |",
        f"| 찾을 말 — 하나라도 겹침 | {mean('keywords_any'):.0f}% |",
        f"| 찾을 말 — 똑같음 | {mean('keywords'):.0f}% |",
        f"| 제형(form) | {mean('form'):.0f}% |",
        f"| 약 종류(drug_type) | {mean('drug_type'):.0f}% |",
        f"| 모두 맞음 (종류·찾을 말 겹침·제형·약 종류) | {mean('all'):.0f}% |", "",
        "## 앱 결과가 다른 문항 (진짜 틀림)", "",
        "| 질문 | 틀린 횟수 | 정답 | 모델 답 | 앱이 하는 일 (정답 → 모델) |", "|---|---|---|---|---|",
    ]
    for i in model_idx:
        wrong = [k for k in range(n_runs) if not scored[k][i]["app"]]
        if not wrong:
            continue
        row, want = rows[i], answers(rows[i])[0]
        seen = []
        for k in wrong:
            raw = runs[k][i][1]
            if raw not in seen:
                seen.append(raw)
        mark = " ⚠️응급 놓침" if any(scored[k][i]["em_miss"] for k in wrong) else ""
        got = "<br>".join(_fmt(r) for r in seen)
        effect = "<br>".join(f"{_effect_text(want)} → {_effect_text(r)}" for r in seen)
        lines.append(f"| {_q(row)}{mark} | {len(wrong)}/{n_runs} | {_fmt(want)} | {got} | {effect} |")
    lines += ["", "## 글자는 다르지만 앱 결과는 같은 문항", "",
              "| 질문 | 정답 | 모델 답 | 다른 칸 |", "|---|---|---|---|"]
    for i in model_idx:
        if all(scored[k][i]["app"] for k in range(n_runs)):
            k = next((k for k in range(n_runs) if not scored[k][i]["all"]), None)
            if k is not None:
                ok = scored[k][i]
                bad = ", ".join(c for c in ("kind", "keywords_any", "form", "drug_type") if not ok[c])
                lines.append(f"| {_q(rows[i])} | {_fmt(answers(rows[i])[0])} | {_fmt(runs[k][i][1])} | {bad} |")
    lines += ["", "## 응급 문장 규칙이 먼저 잡는 문항 (모델 점수에서 뺌)", "",
              "앱은 이 질문에 질문 정리를 부르지 않고 바로 응급 안내를 한다. 정답이 응급이 아니면 규칙의 오탐이다.", "",
              "| 질문 | 정답 종류 | 모델 답 (참고) |", "|---|---|---|"]
    for i, r in enumerate(rule):
        if r:
            lines.append(f"| {_q(rows[i])} | {rows[i]['kind']} | {_fmt(runs[0][i][1])} |")
    out.parent.mkdir(exist_ok=True)
    out.write_text("\n".join(lines) + "\n")
    return mean("app")


def load_rows(split: str) -> list[dict]:
    rows = [json.loads(l) for l in (HERE / "data" / "seed.jsonl").read_text().splitlines() if l.strip()]
    return [r for r in rows if r["split"] == split]


def run(args) -> None:
    from app.core.config import get_settings
    from app.prompts.symptom_search import REWRITE, REWRITE_SCHEMA, REWRITE_SHORT
    from app.providers.llm.base import ChatTurn
    from app.providers.llm.llamacpp import LlamaCppLLM

    settings = get_settings()
    # 생각을 켜려면 provider의 think_budget이 0보다 커야 한다 (앱에서는 models.jsonc 묶음 값)
    # --app-lora: 앱의 질문 정리와 같은 함수(chat_json_plan, 어댑터 0번 배율 1·생각 0·형식 강제 없음)로 잰다 (2026-12-30)
    llm = LlamaCppLLM(args.server or settings.llm_base_url, args.model, settings.request_timeout_seconds,
                      think_budget=max(args.think, 0), plan_lora=args.app_lora)
    # 학습할 때 넣은 지시문과 같아야 한다 — 짧은 지시문으로 학습한 어댑터는 --prompt short (2026-12-30)
    system = REWRITE_SHORT if args.prompt == "short" else REWRITE
    rows = load_rows(args.split)
    stamp = datetime.now().strftime("%Y%m%d-%H%M")
    raw_path = ROOT / "eval-results" / f"plan-{stamp}.jsonl"
    raw_path.parent.mkdir(exist_ok=True)

    runs, start_all = [], time.time()
    with raw_path.open("w") as f:
        meta = {"model": args.model, "think": args.think, "split": args.split, "repeat": args.repeat, "server": args.server or "", "app_lora": args.app_lora, "prompt": args.prompt}
        f.write(json.dumps({"meta": meta}, ensure_ascii=False) + "\n")
        for k in range(args.repeat):
            results = []
            for i, row in enumerate(rows, 1):
                t0 = time.time()
                try:
                    ask = llm.chat_json_plan if args.app_lora else llm.chat_json_think
                    raw = ask(system, [ChatTurn("user", user_text(row))], REWRITE_SCHEMA, args.think) or {}
                except Exception as exc:  # 한 문항이 실패해도 나머지는 잰다
                    raw = {"error": type(exc).__name__}
                sec = time.time() - t0
                results.append((row, raw, sec))
                f.write(json.dumps({"run": k, "id": row["id"], "raw": raw, "sec": round(sec, 2)}, ensure_ascii=False) + "\n")
                f.flush()
                mark = "규칙" if rule_emergency(row) else ("O" if score(row, raw)["app"] else "X")
                print(f"[{k + 1}회 {i}/{len(rows)}] {mark} {sec:4.1f}s {row['q']}  → {raw}")
            runs.append(results)

    secs = [sec for run_ in runs for _, _, sec in run_]
    avg = sum(secs) / len(secs)
    how = "앱 질문 정리 그대로(어댑터 배율 1·생각 0·형식 강제 없음)" if args.app_lora else f"생각 {args.think}"
    how += f" · 지시문 {args.prompt}"
    title = (f"모델 `{args.model}`{f' · 서버 {args.server}' if args.server else ''} · {how} · 문항 {len(rows)}개 ({args.split}) × {args.repeat}회 · "
             f"문항당 평균 {avg:.1f}초 · 전체 {time.time() - start_all:.0f}초")
    out = raw_path.with_suffix(".md")
    app = report(runs, title, out)
    print(f"\n앱 결과 같음 {app:.0f}% · 평균 {avg:.1f}초 → {out}")


def rescore(path: Path) -> None:
    """저장된 모델 답(.jsonl)을 지금 seed·채점 규칙으로 다시 채점 (모델을 부르지 않음)."""
    lines = [json.loads(l) for l in path.read_text().splitlines() if l.strip()]
    meta = lines[0].get("meta", {})
    by_run: dict[int, dict] = {}
    for x in lines[1:]:
        by_run.setdefault(x.get("run", 0), {})[x["id"]] = x
    ids = set.intersection(*(set(g) for g in by_run.values()))
    rows = [r for r in load_rows(meta.get("split", "eval")) if r["id"] in ids]
    runs = [[(r, g[r["id"]]["raw"], g[r["id"]].get("sec", 0.0)) for r in rows] for _, g in sorted(by_run.items())]
    title = (f"모델 `{meta.get('model')}` · 생각 {meta.get('think')} · 문항 {len(rows)}개 × {len(runs)}회 · "
             f"다시 채점 ({path.name}, {datetime.now():%Y-%m-%d %H:%M})")
    out = path.with_name(path.stem + "-rescore.md")
    print(f"앱 결과 같음 {report(runs, title, out):.0f}% → {out}")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", default="medgemma2", help="models.jsonc의 모델 이름")
    ap.add_argument("--think", type=int, default=128, help="JSON 전 생각 토큰 (앱 기본 128, 학습한 모델은 0 권장)")
    ap.add_argument("--split", default="eval", help="eval 또는 train")
    ap.add_argument("--repeat", type=int, default=1, help="같은 조건으로 몇 번 잴지 (1~2문항 차이는 노이즈라 비교할 땐 3 권장)")
    ap.add_argument("--server", help="llama 서버 주소 (기본 .env의 LLM_BASE_URL). 어댑터를 붙인 단독 서버를 잴 때, 예: http://127.0.0.1:8090/v1")
    ap.add_argument("--app-lora", action="store_true",
                    help="앱의 질문 정리 요청과 똑같이(chat_json_plan: 어댑터 배율 1·생각 0·형식 강제 없음). 없으면 chat_json_think(형식 강제)")
    ap.add_argument("--prompt", choices=["long", "short"], default="long",
                    help="보낼 질문 정리 지시문 (기본 long = 지금 앱. 짧은 지시문으로 학습한 어댑터는 short)")
    ap.add_argument("--rescore", type=Path, help="저장된 모델 답 .jsonl을 모델 없이 다시 채점")
    args = ap.parse_args()
    if args.rescore:
        rescore(args.rescore)
    else:
        run(args)


if __name__ == "__main__":
    main()

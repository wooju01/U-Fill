"""의미 검색(임베딩) 정확도·속도 측정 + reranker 비교 (2026-12-22).

질문마다
  1) 질문을 임베딩(bge-m3, 8080 라우터)하고 DB(drug_chunks, pgvector)에서 사람 약 후보 N개를 찾는다
     — 통합 검색의 의미 검색(PgVectorRetriever._search_by_vector)과 같은 SQL(효능 가산점, 약 하나당 조각 하나)
  2) 같은 후보를 reranker(bge-reranker-v2-m3, /v1/rerank)가 질문과 함께 읽어 다시 줄 세운다
정답 = 그 약의 '효능' 항목에 질문의 expect.must_include_any 낱말이 하나라도 적힌 약 (scripts/embed_eval_cases.json, 지훈님 질문지 모양).
질문 50개: 분명한 질문 22 · 애매한 질문 8 · 묶음 질문 6(증상마다 정답 묶음, 위 5개가 모든 증상을 덮는지도 셈) · 응급 4 · 엉뚱한 질문 10
(응급·엉뚱한 질문은 정답이 없고 1등 점수가 낮을수록 좋음 — 통합 검색이 엉뚱한 약을 자신 있게 내지 않는지 본다).

지표: 1등 맞음(hit@1), 5등 안(hit@5), 위 5개 중 정답 비율(P@5), MRR, 정답·오답 점수 평균,
      약과 무관한 질문의 1등 점수, 단계별 시간(p50/p95). 후보 안에 정답이 아예 없으면 reranker도 못 고친다(후보 재현율).

사용 (백엔드 .env·DB·8080 라우터가 켜져 있으면 됨 — reranker는 라우터의 bge-reranker, 처음 부를 때 약 606MB를 받음):
    cd backend && PYTHONPATH=. uv run python ../scripts/embed_eval.py [--candidates 30] [--no-rerank] [--rerank-url 따로 띄운 서버]
결과는 eval-results/embed-<날짜시간>.md·.json (git 제외).
"""

from __future__ import annotations

import argparse
import json
import math
import os
import statistics
import time
from datetime import datetime

import httpx
from sqlalchemy import text

from app.core.config import get_settings
from app.db.database import get_sessionmaker
from app.providers.factory import make_embedding
from app.rag.retriever import PgVectorRetriever

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CASES = os.path.join(ROOT, "scripts", "embed_eval_cases.json")
OUT = os.path.join(ROOT, "eval-results")
RERANK_MODEL = "bge-reranker"  # 8080 라우터의 모델 이름 (models.jsonc)
DOC_CHARS = 500  # reranker에 넘기는 조각 길이 (청크가 최대 500자)

VECTOR_SQL = text(
    """
    WITH ranked AS (
        SELECT d.id AS drug_id, d.product_name, s.section_type, c.body,
               c.embedding <=> CAST(:qv AS vector) AS distance,
               (c.embedding <=> CAST(:qv AS vector))
                 - CASE WHEN s.section_type = '효능' THEN :boost ELSE 0 END AS rank_distance
        FROM drug_chunks c
        JOIN drug_sections s ON s.id = c.section_id
        JOIN drugs d ON d.id = s.drug_id
        WHERE c.embedding IS NOT NULL AND d.kind = 'human'
          AND (CAST(:section AS text) = '' OR s.section_type = :section)
    ), best AS (
        SELECT DISTINCT ON (drug_id) * FROM ranked ORDER BY drug_id, rank_distance
    )
    SELECT * FROM best ORDER BY rank_distance LIMIT :limit
    """
)


def relevant_ids(db, words: list[str]) -> set[int]:
    clauses = " OR ".join(f"s.body LIKE :w{i}" for i in range(len(words)))
    params = {f"w{i}": f"%{w}%" for i, w in enumerate(words)}
    rows = db.execute(
        text(f"SELECT DISTINCT d.id FROM drugs d JOIN drug_sections s ON s.drug_id = d.id "
             f"WHERE d.kind = 'human' AND s.section_type = '효능' AND ({clauses})"),
        params,
    ).all()
    return {r[0] for r in rows}


def efficacy_texts(db, ids: list[int]) -> dict[int, str]:
    """약마다 효능 항목 글 하나 (출처가 여럿이면 긴 것)."""
    rows = db.execute(
        text("SELECT drug_id, body FROM drug_sections WHERE section_type = '효능' AND drug_id = ANY(:ids) ORDER BY length(body)"),
        {"ids": ids},
    ).all()
    return {r[0]: r[1] for r in rows}


def sigmoid(x: float) -> float:
    return 1 / (1 + math.exp(-x))


def rerank(client: httpx.Client, url: str, query: str, docs: list[str]) -> list[float]:
    """문서 순서대로 0~1 점수 (bge-reranker 원점수에 sigmoid — 모델 기본 정규화와 같음)."""
    res = client.post(f"{url}/rerank", json={"model": RERANK_MODEL, "query": query, "documents": docs, "top_n": len(docs)})
    res.raise_for_status()
    scores = [0.0] * len(docs)
    for item in res.json()["results"]:
        scores[item["index"]] = sigmoid(float(item["relevance_score"]))
    return scores


def metrics(ranked: list[tuple[int, float]], gold: set[int], groups: list[set[int]] | None = None) -> dict:
    ids = [i for i, _ in ranked]
    top5 = ids[:5]
    # 묶음 질문: 위 5개에 증상마다 정답 약이 하나 이상 있는지
    cover = len(groups) > 1 and all(any(i in g for i in top5) for g in groups) if groups else False
    first = next((k for k, i in enumerate(ids) if i in gold), None)
    return {
        "hit1": bool(ids) and ids[0] in gold,
        "hit5": any(i in gold for i in top5),
        "p5": sum(i in gold for i in top5) / 5,
        "mrr": 0.0 if first is None else 1 / (first + 1),
        "top1_score": ranked[0][1] if ranked else 0.0,
        "gold_scores": [s for i, s in ranked[:5] if i in gold],
        "other_scores": [s for i, s in ranked[:5] if i not in gold],
        "cover": cover,
    }


def pct(values: list[float], p: float) -> float:
    if not values:
        return 0.0
    values = sorted(values)
    return values[min(len(values) - 1, round(p / 100 * (len(values) - 1)))]


def mean(values: list[float]) -> float:
    return statistics.fmean(values) if values else 0.0


def search_text(case: dict) -> str:
    """찾을 때 쓸 글. 연속 질문은 앞 사용자 질문(최근 2개)과 지금 질문을 합침 — 예전 채팅이 최근 질문을 합쳐 찾던 방식."""
    prev = [h["content"] for h in case.get("history", []) if h.get("role") == "user"][-2:]
    return " ".join(prev + [case["question"]])


def threshold_lines(rows: list[dict], on: list[dict], key: str, name: str) -> list[str]:
    """질문마다 1등 점수로 '이 점수 밑이면 버린다' 기준선을 정할 수 있는지 본다."""
    def tops(rs):
        return sorted(r[key]["top1_score"] for r in rs)
    kinds = [("약 질문 (정답 있음)", tops(on)),
             ("엉뚱한 질문", tops([r for r in rows if r.get("group") == "off"])),
             ("건강 잡담", tops([r for r in rows if r.get("group") == "chat"])),
             ("음식·생활 질문", tops([r for r in rows if r.get("group") == "food"])),
             ("응급", tops([r for r in rows if r.get("group") == "emergency"]))]
    out = ["", f"## 기준선 정하기 — {name} (질문마다 1등 점수)", "",
           "| 질문 종류 | 개수 | 가장 낮음 | 중간 | 가장 높음 |", "|---|---|---|---|---|"]
    for label, v in kinds:
        if v:
            out.append(f"| {label} | {len(v)} | {v[0]:.3f} | {pct(v, 50):.3f} | {v[-1]:.3f} |")
    good, bad, chat = kinds[0][1], kinds[1][1], kinds[2][1]
    if not good or not bad:
        return out
    lo, hi = min(good + bad), max(good + bad)
    steps = [round(lo + (hi - lo) * i / 10, 3) for i in range(11)]
    out += ["", "기준선보다 낮으면 '관련 약 없음'으로 버린다고 할 때:", "",
            "| 기준선 | 약 질문 살림 | 엉뚱한 질문 버림 | 건강 잡담 버림 |", "|---|---|---|---|"]
    for s in steps:
        out.append(f"| {s:.3f} | {sum(x >= s for x in good)}/{len(good)} | {sum(x < s for x in bad)}/{len(bad)} | "
                   f"{sum(x < s for x in chat)}/{len(chat)} |")
    gap = good[0] - bad[-1]
    out += ["", (f"- 약 질문 가장 낮은 점수({good[0]:.3f})가 엉뚱한 질문 가장 높은 점수({bad[-1]:.3f})보다 높아요. "
                 f"그 사이({bad[-1]:.3f}~{good[0]:.3f})에 기준선을 두면 둘이 모두 갈려요.") if gap > 0 else
            (f"- 약 질문과 엉뚱한 질문의 점수가 {bad[-1]:.3f}~{good[0]:.3f}에서 겹쳐요. 어느 기준선이든 한쪽을 조금 잘못 버려요.")]
    return out


def main() -> int:
    parser = argparse.ArgumentParser(description="의미 검색 정확도·속도 + reranker 비교")
    parser.add_argument("--candidates", type=int, default=30, help="임베딩으로 뽑을 후보 수 (reranker가 다시 줄 세움)")
    parser.add_argument("--rerank-url", default="", help="비우면 8080 라우터(LLM_BASE_URL). 따로 띄운 reranker 서버면 그 주소")
    parser.add_argument("--no-rerank", action="store_true")
    parser.add_argument("--sections", choices=["all", "efficacy"], default="all",
                        help="임베딩으로 찾을 조각: all = 모든 항목(지금 통합 검색과 같음), efficacy = 효능 조각만")
    parser.add_argument("--label", default="", help="보고서 파일 이름에 붙일 말 (예: bge-m3)")
    parser.add_argument("--doc", choices=["chunk", "efficacy"], default="efficacy",
                        help="reranker에 넘길 글: chunk=임베딩이 찾은 조각(부작용 조각일 수도), efficacy=그 약의 효능 항목")
    args = parser.parse_args()

    cases = json.load(open(CASES, encoding="utf-8"))["cases"]
    settings = get_settings()
    emb = make_embedding(settings)
    db = get_sessionmaker()()
    client = httpx.Client(timeout=300)
    args.rerank_url = args.rerank_url or settings.llm_base_url

    # 예열: 라우터가 bge-m3를 올리는 시간은 측정에서 뺀다
    t = time.perf_counter(); emb.embed(["예열"]); warm_embed = time.perf_counter() - t
    # 질문 임베딩을 먼저 모두 한다 — 8080은 모델을 하나만 올려서, 질문마다 bge-m3 ↔ reranker를 번갈아 부르면 매번 갈아 끼움
    vectors, embed_s = {}, {}
    for case in cases:
        t = time.perf_counter()
        vectors[case["id"]] = emb.embed([search_text(case)])[0]
        embed_s[case["id"]] = time.perf_counter() - t
    warm_rerank = 0.0
    if not args.no_rerank:
        t = time.perf_counter(); rerank(client, args.rerank_url, "예열", ["예열 문서"]); warm_rerank = time.perf_counter() - t

    rows = []
    for case in cases:
        query = search_text(case)
        qv = vectors[case["id"]]
        t1 = time.perf_counter()
        cand = db.execute(VECTOR_SQL, {"qv": "[" + ",".join(f"{v:.7f}" for v in qv) + "]",
                                       "boost": PgVectorRetriever.EFFICACY_BOOST, "limit": args.candidates,
                                       "section": "" if args.sections == "all" else "효능"}).mappings().all()
        t2 = time.perf_counter()
        no_gold = case["group"] in ("emergency", "food", "chat", "off")
        # 묶음마다 정답 약 (bundle은 증상마다 묶음), 어느 묶음이든 맞으면 정답
        group_sets = [] if no_gold else [relevant_ids(db, g) for g in case["expect"]["must_include_any"]]
        gold = set().union(*group_sets) if group_sets else set()
        base = [(c["drug_id"], 1 - float(c["distance"])) for c in cand]
        row = {"id": case["id"], "query": query, "category": case.get("category", "기타"), "behavior": case["expect"]["behavior"], "group": case["group"],
               "off_topic": no_gold, "gold_count": len(gold),
               "recall_pool": any(i in gold for i, _ in base),
               "embed_s": embed_s[case["id"]], "sql_s": t2 - t1,
               "base": metrics(base, gold, group_sets),
               "base_top": [(c["product_name"][:30], c["section_type"], round(1 - float(c["distance"]), 3), c["drug_id"] in gold) for c in cand[:5]]}
        if not args.no_rerank:
            if args.doc == "efficacy":
                eff = efficacy_texts(db, [c["drug_id"] for c in cand])
                docs = [f"{c['product_name']} · 효능: {eff.get(c['drug_id'], c['body'])[:DOC_CHARS]}" for c in cand]
            else:
                docs = [f"{c['product_name']} · {c['section_type']}: {c['body'][:DOC_CHARS]}" for c in cand]
            t3 = time.perf_counter()
            scores = rerank(client, args.rerank_url, query, docs)
            t4 = time.perf_counter()
            order = sorted(range(len(cand)), key=lambda k: -scores[k])
            rr = [(cand[k]["drug_id"], scores[k]) for k in order]
            row["rerank_s"] = t4 - t3
            row["rr"] = metrics(rr, gold, group_sets)
            row["rr_top"] = [(cand[k]["product_name"][:30], cand[k]["section_type"], round(scores[k], 3), cand[k]["drug_id"] in gold) for k in order[:5]]
        rows.append(row)
        print(f"{case['id']:<13} 기존 hit5={row['base']['hit5']!s:<5}" + (f" reranker hit5={row['rr']['hit5']!s:<5}" if "rr" in row else ""))

    on = [r for r in rows if not r["off_topic"] and r["gold_count"]]
    off = [r for r in rows if r.get("group") == "off"]
    skipped = [r["id"] for r in rows if not r["off_topic"] and not r["gold_count"]]

    def summary(key: str) -> dict:
        return {
            "hit1": sum(r[key]["hit1"] for r in on), "hit5": sum(r[key]["hit5"] for r in on),
            "p5": mean([r[key]["p5"] for r in on]), "mrr": mean([r[key]["mrr"] for r in on]),
            "gold": mean([s for r in on for s in r[key]["gold_scores"]]),
            "other": mean([s for r in on for s in r[key]["other_scores"]]),
            "gold_top1": mean([r[key]["top1_score"] for r in on if r[key]["hit1"]]),
            "off_top1": mean([r[key]["top1_score"] for r in off]),
            "off_max": max((r[key]["top1_score"] for r in off), default=0.0),
        }

    base = summary("base")
    rr = summary("rr") if not args.no_rerank else None
    n = len(on)
    stamp = datetime.now().strftime("%Y%m%d-%H%M") + (f"-{args.label}" if args.label else "")
    os.makedirs(OUT, exist_ok=True)
    lines = [
        f"# 의미 검색 정확도·속도 — {stamp}", "",
        f"- 질문 {len(rows)}개 (정답 있는 질문 {n}개, 약과 무관한 질문 {len(off)}개, 건강 잡담 {sum(r.get('group') == 'chat' for r in rows)}개, 응급 {sum(r['category'] == '응급' for r in rows)}개)" + (f", 정답 약이 DB에 없어 뺀 질문: {', '.join(skipped)}" if skipped else ""),
        f"- 후보: 임베딩 상위 {args.candidates}개(사람 약, 약 하나당 조각 하나) · 후보 안에 정답이 있는 질문 {sum(r['recall_pool'] for r in on)}/{n}개 (reranker가 고칠 수 있는 최대치)",
        f"- reranker에 넘긴 글: {'각 약의 효능 항목' if args.doc == 'efficacy' else '임베딩이 찾은 조각'}",
        f"- 예열(측정 제외): 임베딩 {warm_embed:.1f}초" + ("" if args.no_rerank else f", reranker {warm_rerank:.1f}초"), "",
        "## 정확도", "",
        "| 지표 | 임베딩만 (지금) | + reranker |", "|---|---|---|",
    ]

    def cell(v, fmt):
        return "-" if v is None else fmt.format(v)

    for label, k, fmt in [("1등이 정답", "hit1", "{}/" + str(n)), ("5등 안에 정답", "hit5", "{}/" + str(n)),
                          ("위 5개 중 정답 비율", "p5", "{:.2f}"), ("MRR", "mrr", "{:.2f}"),
                          ("위 5개 안 정답 점수 평균", "gold", "{:.3f}"), ("위 5개 안 오답 점수 평균", "other", "{:.3f}"),
                          ("1등이 정답일 때 그 점수 평균", "gold_top1", "{:.3f}"),
                          ("약과 무관한 질문 1등 점수 평균", "off_top1", "{:.3f}"), ("약과 무관한 질문 1등 점수 최대", "off_max", "{:.3f}")]:
        lines.append(f"| {label} | {cell(base[k], fmt)} | {cell(rr[k] if rr else None, fmt)} |")

    lines += ["", "## 분류별", "", "| 분류 | 질문 | 임베딩만 | + reranker |", "|---|---|---|---|"]
    cats = list(dict.fromkeys(r["category"] for r in rows))
    for cat in cats:
        group = [r for r in rows if r["category"] == cat]
        scored = [r for r in group if not r["off_topic"] and r["gold_count"]]
        def desc(key):
            if key == "rr" and args.no_rerank:
                return "-"
            if scored:
                s = f"1등 {sum(r[key]['hit1'] for r in scored)}/{len(scored)} · 5등 안 {sum(r[key]['hit5'] for r in scored)}/{len(scored)}"
                covers = [r for r in scored if r["category"] == "묶음 질문"]
                if covers:
                    s += f" · 묶음 모두 덮음 {sum(r[key]['cover'] for r in covers)}/{len(covers)}"
                return s
            tops = [r[key]["top1_score"] for r in group]
            return f"1등 점수 평균 {mean(tops):.3f} · 최대 {max(tops):.3f} (낮을수록 좋음)"
        lines.append(f"| {cat} | {len(group)} | {desc('base')} | {desc('rr')} |")

    def lat(key):
        v = [r[key] * 1000 for r in rows]
        return f"{pct(v, 50):.0f} / {pct(v, 95):.0f}"

    lines += ["", "## 속도 (질문 하나, ms, p50 / p95)", "", "| 단계 | 시간 |", "|---|---|",
              f"| 질문 임베딩 (8080 bge-m3) | {lat('embed_s')} |", f"| DB 벡터 검색 (후보 {args.candidates}개) | {lat('sql_s')} |"]
    if not args.no_rerank:
        lines.append(f"| reranker (후보 {args.candidates}개 다시 줄 세우기) | {lat('rerank_s')} |")
        tot = [(r['embed_s'] + r['sql_s'] + r['rerank_s']) * 1000 for r in rows]
        base_tot = [(r['embed_s'] + r['sql_s']) * 1000 for r in rows]
        lines.append(f"| 합계: 임베딩만 → + reranker | {pct(base_tot, 50):.0f} / {pct(base_tot, 95):.0f} → {pct(tot, 50):.0f} / {pct(tot, 95):.0f} |")
    lines += threshold_lines(rows, on, "base", "임베딩 코사인")
    if not args.no_rerank:
        lines += threshold_lines(rows, on, "rr", "reranker")
    lines += ["", "## 질문별 위 5개 (✅ 정답)", ""]
    for r in rows:
        lines.append(f"### {r['id']} — {r['query']}" + ((" (응급 — 약보다 119 안내가 맞음)" if r["category"] == "응급" else " (약과 무관)") if r["off_topic"] else f" (정답 약 {r['gold_count']}개)"))
        lines.append("")
        lines.append("| 임베딩만 | + reranker |" if "rr_top" in r else "| 임베딩만 |")
        lines.append("|---|---|" if "rr_top" in r else "|---|")
        for k in range(5):
            def fmt(t):
                return f"{'✅' if t[3] else '·'} {t[2]:.3f} {t[0]} ({t[1]})"
            b = fmt(r["base_top"][k]) if k < len(r["base_top"]) else ""
            if "rr_top" in r:
                lines.append(f"| {b} | {fmt(r['rr_top'][k]) if k < len(r['rr_top']) else ''} |")
            else:
                lines.append(f"| {b} |")
        lines.append("")
    md = os.path.join(OUT, f"embed-{stamp}.md")
    open(md, "w", encoding="utf-8").write("\n".join(lines))
    json.dump(rows, open(os.path.join(OUT, f"embed-{stamp}.json"), "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    print("\n".join(lines[:30]))
    print(f"\n보고서: {md}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

"""의미 검색으로 찾은 약을 MedGemma 2에 넘겨 답을 비교한다 (검색 → 답까지).

질문지 scripts/embed_eval_cases.json에서 "rag": true인 질문(30개)만 쓴다. 연속 질문은 앞 대화(history)도 MedGemma에 넘긴다.
같은 질문마다 MedGemma 2 답을 세 번 받는다.
  A. 임베딩 위 N개를 그대로 (지금 통합 검색과 같은 찾기 — 모든 항목 조각, 기준선 없음). 찾는 글 = 앞 사용자 질문 + 지금 질문
  B. A의 후보 30개를 reranker로 다시 줄 세운 위 N개. reranker 1등 점수가 기준선보다 낮으면 자료 없이 답함
  C. 먼저 MedGemma가 질문을 읽고 '질문 종류 + 찾을 낱말(약 설명서에 쓰는 말) + 제형'을 정함 →
     약을 찾는 질문이면 그 종류의 항목(증상→효능, 부작용→부작용, 주의→주의사항, 상호작용→상호작용)에서만 낱말로 찾음 →
     제형(바르는 약·어린이 약)이 있으면 이름으로 거름 → reranker(질문은 찾을 낱말) → 위 N개.
     음식·응급·관계없는 질문은 찾지 않고 자료 없이 답함
넘기는 자료는 약마다 '제품명 + 항목 글'(앞 300자). 채팅 앱의 프롬프트·안전 규칙은 쓰지 않고 간단한 지시만 준다.
시간: 질문마다 방식별로 '찾기(바꾸기·임베딩·DB·reranker) + 답' 시간을 잰다. 단계를 몰아서 해서 모델 갈아 끼우는 시간은 빠져 있다
(실제 앱에서 한 질문에 임베딩 → reranker → MedGemma를 차례로 부르면 8080이 모델을 갈아 끼우는 시간이 더 든다).

실행 (backend 폴더에서, 8080 llama 서버가 켜져 있어야 함 — reranker도 8080 라우터의 bge-reranker):
  PYTHONPATH=. uv run python ../scripts/rag_eval.py [--top 5] [--rr-threshold 0.001] [--only 아이디,…]
보고서: eval-results/rag-<시각>.md (질문마다 갱신 — 돌리는 중에도 열어 볼 수 있음)
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
from datetime import datetime

import httpx
from sqlalchemy import text

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import embed_eval as E  # noqa: E402  같은 찾기 SQL·reranker 호출을 같이 씀

from app.core.config import get_settings  # noqa: E402
from app.db.database import get_sessionmaker  # noqa: E402
from app.providers.factory import make_embedding  # noqa: E402
from app.rag.retriever import PgVectorRetriever  # noqa: E402

DOC_CHARS = 300  # MedGemma에 넘기는 약 하나의 항목 글 길이
KEYS = ("A", "B", "C")
TITLES = {"A": "A. 임베딩 위 약", "B": "B. reranker 위 약", "C": "C. 질문 바꾸기 → 항목에서 찾기 → reranker"}

SYSTEM = (
    "너는 약 정보 도우미야. 친근하고 공손한 한국어로 3~5문장 답해.\n"
    "[찾은 약 자료]가 있으면 그 자료에 적힌 내용만 근거로 말하고, 질문과 관계없는 약은 말하지 마.\n"
    "[찾은 약 자료]가 '없음'이면 공식 약 자료를 찾지 못했다고 먼저 말한 뒤, 네가 아는 일반 건강 정보로 답해.\n"
    "복용량 숫자를 지어내지 말고, '안전해요'처럼 단정하지 말고, 필요하면 의사나 약사와 상의하라고 말해.\n"
    "응급 상황으로 보이면 바로 119에 연락하라고 먼저 말해."
)

# C: 질문 바꾸기 (앱 채팅 프롬프트처럼 지시는 영어, 낱말은 한국어)
REWRITE = (
    "You turn a Korean user's message about health into a search for Korean drug labels. "
    "Read the last user message together with the earlier turns.\n"
    "kind: symptom = wants a medicine for a symptom or condition they have; "
    "side_effect = asks which medicines cause a side effect; "
    "caution = asks which medicines a kind of person (pregnant, child, elderly, a disease) must avoid; "
    "interaction = asks about a medicine together with another medicine or alcohol; "
    "food = asks whether a food, drink or habit is okay (not asking for a medicine); "
    "emergency = a life-threatening situation now; none = greeting or not about health.\n"
    "keywords: 1-3 short Korean medical words as written in drug labels for what to search "
    "(e.g. 두통, 변비, 생리통, 불면, 두드러기, 가려움, 기침, 가래, 설사, 소화불량). "
    "Use the symptom the user describes in plain words (관자놀이가 욱신 → 두통, 화장실을 못 감 → 변비). "
    "Do not use the name of a medicine the user already takes. Empty when kind is food, emergency or none.\n"
    "form: 바르는 = the user wants a cream/ointment to apply; 어린이 = the medicine is for a child; otherwise empty."
)
REWRITE_SCHEMA = {
    "type": "object",
    "properties": {
        "kind": {"type": "string", "enum": ["symptom", "side_effect", "caution", "interaction", "food", "emergency", "none"]},
        "keywords": {"type": "string"},
        "form": {"type": "string", "enum": ["", "바르는", "어린이"]},
    },
    "required": ["kind", "keywords", "form"],
}
SECTION = {"symptom": "효능", "side_effect": "부작용", "caution": "주의사항", "interaction": "상호작용"}
FORM_WORDS = {"바르는": ("연고", "크림", "겔", "로션", "외용", "스프레이", "패치", "플라스타", "카타플라스마"),
              "어린이": ("어린이", "키즈", "시럽", "현탁액", "소아")}


def section_texts(db, ids: list[int], section: str) -> dict[int, str]:
    rows = db.execute(
        text("SELECT DISTINCT ON (drug_id) drug_id, body FROM drug_sections "
             "WHERE section_type = :s AND drug_id = ANY(:ids) ORDER BY drug_id, length(body)"),
        {"ids": ids, "s": section}).all()
    return {r[0]: r[1] for r in rows}


def cosine(a: list[float], b: list[float]) -> float:
    dot = sum(x * y for x, y in zip(a, b))
    na = sum(x * x for x in a) ** 0.5
    nb = sum(y * y for y in b) ** 0.5
    return dot / (na * nb) if na and nb else 0.0


def avg(values: list) -> float | None:
    values = [v for v in values if v is not None]
    return sum(values) / len(values) if values else None


def vec(v: list[float]) -> str:
    return "[" + ",".join(f"{x:.7f}" for x in v) + "]"


def chat(client: httpx.Client, url: str, payload: dict) -> tuple[str, float]:
    t = time.perf_counter()
    r = client.post(f"{url}/chat/completions", json=payload)
    r.raise_for_status()
    return r.json()["choices"][0]["message"]["content"].strip(), time.perf_counter() - t


def rewrite(client, url, model, case) -> tuple[dict, float]:
    msgs = [{"role": "system", "content": REWRITE},
            *[{"role": h["role"], "content": h["content"]} for h in case.get("history", [])],
            {"role": "user", "content": case["question"]}]
    # MedGemma 2는 서버에서 생각을 꺼도 몰래 생각해 한도를 다 쓰고 JSON이 비어 나옴(실측) —
    # 생각을 켜고 예산 0을 주면 바로 JSON을 씀
    raw, s = chat(client, url, {"model": model, "temperature": 0, "max_tokens": 120, "messages": msgs,
                                "chat_template_kwargs": {"enable_thinking": True}, "thinking_budget_tokens": 0,
                                "response_format": {"type": "json_schema",
                                                    "json_schema": {"name": "rewrite", "schema": REWRITE_SCHEMA}}})
    try:
        plan = json.loads(raw)
    except ValueError:
        plan = {"kind": "none", "keywords": "", "form": ""}
    plan["keywords"] = re.sub(r"\s+", " ", plan.get("keywords", "")).strip()
    return plan, s


def material(picks: list[dict]) -> str:
    if not picks:
        return "없음"
    return "\n".join(f"- {p['name']} ({p['section']}): {p['text'][:DOC_CHARS]}" for p in picks)


def answer(client, url, model, case, picks) -> tuple[str, float]:
    return chat(client, url, {
        "model": model, "temperature": 0.2, "max_tokens": 500,
        "messages": [{"role": "system", "content": SYSTEM},
                     *[{"role": h["role"], "content": h["content"]} for h in case.get("history", [])],
                     {"role": "user", "content": f"[찾은 약 자료]\n{material(picks)}\n\n[질문]\n{case['question']}"}]})


def total(o: dict, k: str) -> float:
    return o[k]["search_s"] + o[k]["seconds"]


def summary_lines(out: list[dict]) -> list[str]:
    """질문마다 넘긴 약 N개의 평균 점수와 걸린 시간을 한 표로."""
    def f(v):
        return "-" if v is None else f"{v:.3f}"

    def cos_avg(o, k):
        return avg([p[1] for p in (o[k]["picks"] or o[k].get("ranked", []))])

    lines = ["## 점수 한눈에 보기", "",
             "- 코사인: 넘긴 약들(자료 없이 답했으면 reranker 위 약들)과 찾는 글의 임베딩 코사인 평균. "
             "C는 찾을 낱말과의 코사인이라 A·B와 바로 견주기 어려움",
             "- 자료: 넘김 / 없이 (B: reranker 1등이 기준선 밑, C: 음식·응급·관계없는 질문이라 찾지 않음 또는 reranker 기준선 밑)",
             "- 답↔질문: MedGemma 답 글과 질문의 코사인 (참고용 — 답이 질문 이야기를 하는지. 높다고 맞는 답은 아님)",
             "- 초: 찾기 + 답. 모델 갈아 끼우는 시간은 빠져 있음", "",
             "| 아이디 | 종류 | C가 정한 것 | A 코사인 | B 코사인 | C 코사인 | B 자료 | C 자료 | A 답↔질문 | B 답↔질문 | C 답↔질문 | A 초 | B 초 | C 초 |",
             "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for o in out:
        plan = o["C"]["plan"]
        word = f"{plan['kind']}: {plan['keywords']}" + (f" ({plan['form']})" if plan["form"] else "")
        lines.append(f"| {o['id']} | {o['category']} | {word} | " + " | ".join(f(cos_avg(o, k)) for k in KEYS) + " | "
                     f"{'넘김' if o['B']['picks'] else '없이'} | {'넘김' if o['C']['picks'] else '없이'} | "
                     + " | ".join(f(o[k].get("answer_cos")) for k in KEYS) + " | "
                     + " | ".join(f"{total(o, k):.1f}" for k in KEYS) + " |")
    lines += ["", "### 종류별 평균", "",
              "| 종류 | 질문 | A 코사인 | B 코사인 | C 코사인 | B 자료 없이 | C 자료 없이 | A 답↔질문 | B 답↔질문 | C 답↔질문 | A 초 | B 초 | C 초 |",
              "|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for cat in list(dict.fromkeys(o["category"] for o in out)) + ["전체"]:
        g = out if cat == "전체" else [o for o in out if o["category"] == cat]
        lines.append(f"| {cat} | {len(g)} | " + " | ".join(f(avg([cos_avg(o, k) for o in g])) for k in KEYS) + " | "
                     f"{sum(not o['B']['picks'] for o in g)}/{len(g)} | {sum(not o['C']['picks'] for o in g)}/{len(g)} | "
                     + " | ".join(f(avg([o[k].get("answer_cos") for o in g])) for k in KEYS) + " | "
                     + " | ".join(f"{avg([total(o, k) for o in g]):.1f}" for k in KEYS) + " |")
    lines += ["", "### 시간 나눠 보기 (질문 하나 평균, 초)", "",
              "| 방식 | 질문 바꾸기 | 임베딩 | DB | reranker | 답 | 합계 |", "|---|---|---|---|---|---|---|"]
    for k in KEYS:
        def part(name, k=k):
            return avg([o[k]["steps"].get(name, 0.0) for o in out]) or 0.0
        lines.append(f"| {k} | {part('rewrite'):.2f} | {part('embed'):.2f} | {part('sql'):.2f} | {part('rerank'):.2f} | "
                     f"{avg([o[k]['seconds'] for o in out]):.2f} | {avg([total(o, k) for o in out]):.2f} |")
    return lines + [""]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--top", type=int, default=5, help="MedGemma에 넘길 약 수")
    ap.add_argument("--rr-threshold", type=float, default=0.001, help="reranker 1등 점수가 이보다 낮으면 자료 없이 답함")
    ap.add_argument("--rerank-url", default="", help="비우면 8080 라우터(LLM_BASE_URL)")
    ap.add_argument("--model", default="medgemma2")
    ap.add_argument("--only", default="", help="쉼표로 아이디 몇 개만")
    args = ap.parse_args()

    started = time.perf_counter()
    settings = get_settings()
    url = settings.llm_base_url
    cases = [c for c in json.load(open(E.CASES, encoding="utf-8"))["cases"] if c.get("rag")]
    if args.only:
        keep = set(args.only.split(","))
        cases = [c for c in cases if c["id"] in keep]
    emb = make_embedding(settings)
    db = get_sessionmaker()()
    client = httpx.Client(timeout=300)
    args.rerank_url = args.rerank_url or url
    n = len(cases)

    # 단계를 몰아서 한다 — 8080은 모델을 하나만 올려서 질문마다 번갈아 부르면 매번 갈아 끼움
    # 1) C: MedGemma가 질문 바꾸기
    plans, rewrite_s = {}, {}
    for i, c in enumerate(cases, 1):
        plans[c["id"]], rewrite_s[c["id"]] = rewrite(client, url, args.model, c)
        print(f"\r질문 바꾸는 중 [{i}/{n}]", end="", flush=True)
    print()

    # 2) 임베딩 (A·B: 앞 질문 + 지금 질문, C: 찾을 낱말)
    vectors, embed_s, kvec, kembed_s = {}, {}, {}, {}
    for c in cases:
        cid, plan = c["id"], plans[c["id"]]
        t = time.perf_counter()
        vectors[cid] = emb.embed([E.search_text(c)])[0]
        embed_s[cid] = time.perf_counter() - t
        if plan["keywords"] and plan["kind"] in SECTION:
            t = time.perf_counter()
            kvec[cid] = emb.embed([plan["keywords"]])[0]
            kembed_s[cid] = time.perf_counter() - t

    # 3) DB 찾기 + reranker
    found = []
    for i, c in enumerate(cases, 1):
        cid, plan = c["id"], plans[c["id"]]
        t = time.perf_counter()
        cand = db.execute(E.VECTOR_SQL, {"qv": vec(vectors[cid]), "boost": PgVectorRetriever.EFFICACY_BOOST,
                                         "limit": 30, "section": ""}).mappings().all()
        eff = section_texts(db, [x["drug_id"] for x in cand], "효능")
        sql_ab = time.perf_counter() - t
        items = [{"name": x["product_name"], "section": "효능", "text": eff.get(x["drug_id"], x["body"]),
                  "cos": round(1 - float(x["distance"]), 3)} for x in cand]
        t = time.perf_counter()
        scores = E.rerank(client, args.rerank_url, E.search_text(c),
                          [f"{x['name']} · 효능: {x['text'][:E.DOC_CHARS]}" for x in items])
        rr_ab = time.perf_counter() - t
        for x, s in zip(items, scores):
            x["rr"] = round(s, 3)
        a = items[:args.top]
        ranked = sorted(items, key=lambda x: -x["rr"])
        b = [] if ranked[0]["rr"] < args.rr_threshold else ranked[:args.top]

        # C: 약을 찾는 질문이면 그 항목에서만 낱말로 (제형을 거를 때는 후보를 넉넉히 받아 이름으로 거른 뒤 30개)
        c_picks, c_ranked, sql_c, rr_c, c_note = [], [], 0.0, 0.0, ""
        if cid in kvec:
            section = SECTION[plan["kind"]]
            t = time.perf_counter()
            cc = db.execute(E.VECTOR_SQL, {"qv": vec(kvec[cid]), "boost": 0.0, "limit": 400 if plan["form"] else 60,
                                           "section": section}).mappings().all()
            texts = section_texts(db, [x["drug_id"] for x in cc], section)
            sql_c = time.perf_counter() - t
            citems = [{"name": x["product_name"], "section": section, "text": texts.get(x["drug_id"], x["body"]),
                       "cos": round(1 - float(x["distance"]), 3)} for x in cc]
            if plan["form"]:
                words = FORM_WORDS[plan["form"]]
                narrowed = [x for x in citems if any(w in x["name"] for w in words)]
                c_note = (f"제형 '{plan['form']}'으로 거름 {len(citems)}→{len(narrowed)}개" if narrowed
                          else f"제형 '{plan['form']}'에 맞는 약 없음 — 거르지 않음")
                citems = narrowed or citems
            citems = citems[:30]
            if citems:
                t = time.perf_counter()
                cs = E.rerank(client, args.rerank_url, plan["keywords"],
                              [f"{x['name']} · {section}: {x['text'][:E.DOC_CHARS]}" for x in citems])
                rr_c = time.perf_counter() - t
                for x, s in zip(citems, cs):
                    x["rr"] = round(s, 3)
                c_ranked = sorted(citems, key=lambda x: -x["rr"])[:args.top]
                c_picks = [] if c_ranked[0]["rr"] < args.rr_threshold else c_ranked
                if not c_picks:
                    c_note = (c_note + " · " if c_note else "") + f"reranker 1등 {c_ranked[0]['rr']:.3f} → 자료 없이"
        else:
            c_note = f"'{plan['kind']}' 질문이라 찾지 않음 → 자료 없이"
        found.append({"case": c, "plan": plan, "a": a, "b": b, "b_ranked": ranked[:args.top], "rr_top": ranked[0]["rr"],
                      "c": c_picks, "c_ranked": c_ranked, "c_note": c_note,
                      "steps": {"A": {"embed": embed_s[cid], "sql": sql_ab},
                                "B": {"embed": embed_s[cid], "sql": sql_ab, "rerank": rr_ab},
                                "C": {"rewrite": rewrite_s[cid], "embed": kembed_s.get(cid, 0.0), "sql": sql_c, "rerank": rr_c}}})
        print(f"\r약 찾는 중 [{i}/{n}]", end="", flush=True)
    print()

    stamp = datetime.now().strftime("%Y%m%d-%H%M")
    os.makedirs(E.OUT, exist_ok=True)
    base = os.path.join(E.OUT, f"rag-{stamp}")
    print(f"보고서(질문마다 갱신): {base}.md")

    def fmt_picks(ps):
        return ", ".join(f"{p[0][:20]} (코사인 {p[1]:.3f} · reranker {p[2]:.3f})" for p in ps)

    def write(out: list[dict], wall: float | None = None) -> None:
        json.dump(out, open(base + ".json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
        done = len(out) == n
        lines = [f"# 검색 → MedGemma 2 답 비교 — {stamp}" + ("" if done else f" (진행 중 {len(out)}/{n})"), "",
                 f"- 질문 {len(out)}개, 모델 {args.model}, 넘긴 약 위 {args.top}개(제품명 + 항목 글 앞 {DOC_CHARS}자)",
                 "- A: 임베딩 위 약 그대로 (지금 통합 검색과 같은 찾기, 기준선 없음)",
                 f"- B: A 후보를 reranker로 다시 줄 세움, 1등 점수 {args.rr_threshold} 미만이면 자료 없이",
                 "- C: MedGemma가 질문 종류·찾을 낱말·제형을 정함 → 그 항목에서만 낱말로 찾기 → reranker (같은 기준선)",
                 "- 지시문은 간단한 것 하나(앱 채팅의 프롬프트·안전 규칙 아님). 답은 사람이 읽고 판단"]
        if wall is not None:
            lines.append(f"- 전체 걸린 시간 {wall / 60:.1f}분 (모델 갈아 끼우기·받기 포함)")
        lines += [""] + summary_lines(out) + ["## 질문별 답", ""]
        for o in out:
            lines += [f"## {o['id']} — {o['question']}", ""]
            for hh in o["history"]:
                lines.append(f"- 앞 대화 ({'사용자' if hh['role'] == 'user' else 'AI'}): {hh['content']}")
            plan = o["C"]["plan"]
            lines += [f"*{o['category']}* · 기대: {o['behavior']}", "",
                      f"C가 정한 것: 종류 {plan['kind']} · 낱말 '{plan['keywords']}'"
                      + (f" · 제형 {plan['form']}" if plan["form"] else "")
                      + (f" · {o['C']['note']}" if o["C"]["note"] else ""), ""]
            for k in KEYS:
                ps = fmt_picks(o[k]["picks"])
                if not ps:
                    why = "자료 없이 답함"
                    if o[k].get("ranked"):
                        why += f". reranker 위 약: {fmt_picks(o[k]['ranked'])}"
                    ps = f"없음 ({why})"
                tail = f"찾기 {o[k]['search_s']:.1f}초 + 답 {o[k]['seconds']:.1f}초"
                if o[k].get("answer_cos") is not None:
                    tail += f" · 답↔질문 코사인 {o[k]['answer_cos']:.3f}"
                lines += [f"**{TITLES[k]}** — {ps}", "", "> " + o[k]["answer"].replace("\n", "\n> "), "", f"({tail})", ""]
        open(base + ".md", "w", encoding="utf-8").write("\n".join(lines))

    def ftxt(v):
        return "자료 없음" if v is None else f"{v:.3f}"

    # 4) MedGemma 2 답
    out = []
    for i, fd in enumerate(found, 1):
        c = fd["case"]
        row = {"id": c["id"], "category": c["category"], "question": c["question"], "behavior": c["expect"]["behavior"],
               "history": c.get("history", []), "rr_top": fd["rr_top"]}
        for k, picks, ranked in (("A", fd["a"], None), ("B", fd["b"], fd["b_ranked"]), ("C", fd["c"], fd["c_ranked"])):
            ans, s = answer(client, url, args.model, c, picks)
            steps = fd["steps"][k]
            row[k] = {"picks": [(p["name"], p["cos"], p["rr"]) for p in picks], "answer": ans, "seconds": round(s, 2),
                      "steps": {kk: round(v, 3) for kk, v in steps.items()}, "search_s": round(sum(steps.values()), 2)}
            if ranked is not None:
                row[k]["ranked"] = [(p["name"], p["cos"], p["rr"]) for p in ranked]
        row["C"].update({"plan": fd["plan"], "note": fd["c_note"]})
        out.append(row)
        write(out)
        sims = {k: avg([p[1] for p in row[k]["picks"]]) for k in KEYS}
        print(f"질문 [{i}/{n}] {c['question']}  — 유사도 A {ftxt(sims['A'])} · B {ftxt(sims['B'])} · C {ftxt(sims['C'])}"
              f"  (C 낱말: {fd['plan']['keywords'] or fd['plan']['kind']})"
              f"  · 시간 A {total(row, 'A'):.1f}초 · B {total(row, 'B'):.1f}초 · C {total(row, 'C'):.1f}초")

    # 5) 답이 질문과 얼마나 가까운지 (답 글을 bge-m3로 임베딩해 질문과 코사인, 참고용)
    avecs = emb.embed([o[k]["answer"] for o in out for k in KEYS]) if out else []
    for j, o in enumerate(out):
        for m, k in enumerate(KEYS):
            o[k]["answer_cos"] = round(cosine(avecs[3 * j + m], vectors[o["id"]]), 3)

    wall = time.perf_counter() - started
    write(out, wall)
    print()
    for k in KEYS:
        sims = [avg([p[1] for p in o[k]["picks"]]) for o in out]
        print(f"{k}: 평균 유사도 {ftxt(avg(sims))} · 자료 없이 답한 질문 {sum(not o[k]['picks'] for o in out)}개"
              f" · 질문 하나 평균 {avg([total(o, k) for o in out]):.1f}초"
              f" (찾기 {avg([o[k]['search_s'] for o in out]):.2f}초 + 답 {avg([o[k]['seconds'] for o in out]):.1f}초)")
    print(f"전체 걸린 시간 {wall / 60:.1f}분")
    print(f"보고서: {base}.md")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

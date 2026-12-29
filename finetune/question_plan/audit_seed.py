"""정답 데이터 검사: data/seed.jsonl을 라벨 규칙(README·REWRITE)과 앱이 쓰는 방식(eval_plan.app_effect)으로 훑는다.

seed.jsonl은 고치지 않는다. 걸린 줄만 보고서로 뽑아 사람이 정한다.

    python3 finetune/question_plan/audit_seed.py        # 저장소 맨 위에서 (모델·DB 필요 없음)

보고서는 eval-results/seed-audit-<날짜>.md (git 제외). 세 묶음:
- 앱 결과가 바뀌는 것: 그대로 학습하면 앱이 틀린 길로 가는 답을 배운다. 먼저 고칠 것.
- 규칙과 모양만 다른 것: 앱 결과는 같지만 학습 답 모양이 흔들린다(모델이 헷갈림).
- 질문 글로 봐서 확인할 것: 낱말로 짐작한 것이라 틀린 경고가 섞여 있다.
"""

import json
import re
from collections import Counter, defaultdict
from datetime import datetime
from pathlib import Path

from eval_plan import ROOT, HERE, FIELDS, app_effect, norm_words, words

KINDS = ("symptom", "side_effect", "caution", "interaction", "food", "emergency", "previous", "drug", "none")
NO_SEARCH = ("food", "emergency", "previous", "drug", "none")
TYPE_WORDS = ("감기약", "콧물약", "기침약", "두통약", "진통제", "해열제", "소화제", "위장약", "수면제", "수면유도제",
              "비염약", "변비약", "설사약", "알레르기약", "멀미약", "소염제", "항생제", "제산제")
PERSON_WORDS = ("임신", "임산부", "임부", "수유", "아이", "어린이", "아기", "애기", "소아", "노인", "어르신", "고령")
ALCOHOL_WORDS = ("술", "맥주", "소주", "와인", "막걸리", "음주", "양주")
POINT_BACK = ("그중", "그 중", "그 약", "그거", "그것")
APPLY_WORDS = ("바르", "바를", "발라", "연고", "크림")
CHILD_WORDS = ("아이", "어린이", "아기", "애기", "우리 애", "소아")


def _norm_q(row: dict) -> str:
    text = f"{row.get('prev', '')} {row['q']}"
    return re.sub(r"[\s?!.,~…]+", "", text)


def _has(text: str, needles) -> bool:
    return any(n in text for n in needles)


def check(row: dict) -> list[tuple[str, str]]:
    """(묶음, 이유) 목록. 묶음: app(앱 결과가 바뀜) · shape(모양만 다름) · ask(확인할 것)."""
    out = []
    kind, kw, form, dt = (row.get(k, "") for k in FIELDS)
    q = row["q"]
    kws = norm_words(kw)

    # 스키마 밖
    if kind not in KINDS:
        out.append(("app", f"종류 '{kind}'는 스키마에 없음"))
    if form not in ("", "바르는", "어린이"):
        out.append(("app", f"제형 '{form}'는 스키마에 없음"))

    # 앱 결과가 바뀌는 것
    if kind == "caution" and not kw and not dt:
        out.append(("app", "주의 질문인데 찾을 말·약 종류가 모두 빈칸 → 앱이 아무것도 찾지 못함"))
    if kind == "interaction" and dt and not kw:
        out.append(("app", "약 종류 병용 질문인데 찾을 말이 빈칸 → 바로가기를 못 타고 계획으로 감"))
    if kind == "previous" and not row.get("prev"):
        out.append(("app", "앞 답 비교(previous)인데 앞 질문이 없음 → 앱에서는 비교할 약이 없음"))
    if kind == "symptom" and not kw:
        out.append(("app", "증상 질문인데 찾을 말이 빈칸 → 우리 약 데이터를 찾지 않고 예전 방식으로 감"))

    # 규칙과 모양만 다른 것 (앱은 안 씀)
    if kind in NO_SEARCH and (kw or dt or form):
        out.append(("shape", f"{kind}는 칸을 모두 비우는 규칙인데 값이 있음"))
    if kind == "symptom" and dt:
        out.append(("shape", "증상 질문에 약 종류 — 앱은 쓰지 않음, 규칙상 빈칸"))
    if dt and any(re.search(r"..[약제]$", w) for w in words(dt)):
        out.append(("shape", f"약 종류 '{dt}'는 약 이름이 아니라 쓰이는 말로 (감기약 → 감기)"))
    if len(words(kw)) > 3:
        out.append(("shape", f"찾을 말이 {len(words(kw))}개 (규칙은 1~3개)"))
    if form == "어린이" and kind != "symptom":
        out.append(("shape", "제형 '어린이'는 증상 질문에만 — 주의 질문의 어린이는 찾을 말에"))
    if kind == "caution" and dt and kw:
        pass  # 앱은 약 종류만 쓰지만 규칙(사람은 찾을 말에)대로라 그대로 둔다

    # 질문 글로 봐서 확인할 것
    # 제품 + 약 종류 병용('와파린 먹는데 진통제')은 약 종류 낱말을 찾을 말에 두는 규칙(2026-12-28 사용자 결정)이라 빼고 본다
    if kind in ("side_effect", "caution", "interaction") and not dt and _has(q, TYPE_WORDS) \
            and not any(w in q and w in kw for w in TYPE_WORDS):
        out.append(("ask", "질문에 약 종류 낱말이 있는데 약 종류가 빈칸"))
    if kind == "caution" and not dt and _has(q, PERSON_WORDS) and not kws & norm_words(" ".join(PERSON_WORDS + ("고령자",))):
        out.append(("ask", "질문에 사람(임신·아이 등)이 있는데 찾을 말에 없음"))
    if kind == "interaction" and _has(q, ALCOHOL_WORDS) and "술" not in kws and "알코올" not in kws:
        out.append(("ask", "질문에 술이 있는데 찾을 말에 '술'이 없음"))
    if kind != "previous" and _has(q, POINT_BACK):
        out.append(("ask", "'그중·그 약'으로 앞을 가리키는데 previous가 아님 (지시문: 늘 previous)"))
    if kind == "symptom" and form != "바르는" and _has(q, APPLY_WORDS):
        out.append(("ask", "바르는 약을 찾는 말이 있는데 제형이 '바르는'이 아님"))
    if kind == "symptom" and form != "어린이" and _has(q, CHILD_WORDS):
        out.append(("ask", "아이 약을 찾는 말이 있는데 제형이 '어린이'가 아님"))
    return out


def main() -> None:
    rows = [json.loads(l) for l in (HERE / "data" / "seed.jsonl").read_text().splitlines() if l.strip()]
    found: dict[str, list] = defaultdict(list)
    for row in rows:
        for group, why in check(row):
            found[group].append((row, why))

    # 같은 질문이 여러 번 (특히 학습·평가에 함께 있으면 평가 점수가 부풀려짐)
    by_q = defaultdict(list)
    for row in rows:
        by_q[_norm_q(row)].append(row)
    for same in by_q.values():
        if len(same) > 1:
            splits = {r["split"] for r in same}
            labels = {json.dumps([r.get(k, "") for k in FIELDS], ensure_ascii=False) for r in same}
            why = ("학습·평가에 같은 질문 → 평가 누수" if len(splits) > 1 else "같은 질문이 두 번") + \
                  (" · 정답도 서로 다름" if len(labels) > 1 else "")
            for r in same:
                found["app" if len(splits) > 1 or len(labels) > 1 else "shape"].append((r, why))

    stamp = datetime.now().strftime("%Y%m%d-%H%M")
    names = {"app": "앱 결과가 바뀌는 것 (먼저 고칠 것)", "shape": "규칙과 모양만 다른 것 (앱 결과는 같음)",
             "ask": "질문 글로 봐서 확인할 것 (낱말 짐작이라 틀린 경고 있음)"}
    lines = [f"# 정답 데이터 검사 ({stamp})", "",
             f"`finetune/question_plan/data/seed.jsonl` {len(rows)}줄 "
             f"(학습 {sum(r['split'] == 'train' for r in rows)} · 평가 {sum(r['split'] == 'eval' for r in rows)}). "
             "파일은 고치지 않았음.", "",
             "| 묶음 | 걸린 줄 |", "|---|---|"]
    lines += [f"| {names[g]} | {len({id(r) for r, _ in found[g]})} |" for g in names]
    lines += ["", "## 종류 분포", "", "| 종류 | 학습 | 평가 |", "|---|---|---|"]
    counts = {s: Counter(r["kind"] for r in rows if r["split"] == s) for s in ("train", "eval")}
    lines += [f"| {k} | {counts['train'][k]} | {counts['eval'][k]} |" for k in KINDS]
    for g, title in names.items():
        lines += ["", f"## {title}", "", "| id | 질문 | 정답 | 앱이 하는 일 | 이유 |", "|---|---|---|---|---|"]
        for row, why in sorted(found[g], key=lambda x: x[0]["id"]):
            q = (f"{row['prev']} → " if row.get("prev") else "") + row["q"]
            label = json.dumps({k: row[k] for k in FIELDS if row.get(k)}, ensure_ascii=False)
            effect = " / ".join("·".join(sorted(p)) or "(빈칸)" if isinstance(p, frozenset) else (p or "(빈칸)")
                                for p in app_effect(row))
            lines.append(f"| {row['id']} | {q} | `{label}` | {effect} | {why} |")
    out = ROOT / "eval-results" / f"seed-audit-{stamp}.md"
    out.parent.mkdir(exist_ok=True)
    out.write_text("\n".join(lines) + "\n")
    print(" · ".join(f"{names[g].split(' (')[0]} {len({id(r) for r, _ in found[g]})}줄" for g in names), f"→ {out}")


if __name__ == "__main__":
    main()

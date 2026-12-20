"""블라인드 채점 큐 생성: 동결 600건을 무작위로 섞는다.

동결 목록: cond-A(원본) + cond-B(섀도) + cond-C-keys(토너먼트키) +
cond-D(1단계) + cond-E(2풀) + cond-F(2-B) = 600건.
C-keys-missing(키 없이 돈 초벌)는 제외, 응급 선행체크(em/em2/em3)는 제외(게이트 전용).
같은 문항 나란히 금지: 전체 셔플. 중간에 무작위 10건 다시 채점(흔들림 보고용).
"""

import json
import random

CONFS = {
    "A": "answer-eval-hybrid/cond-A/answers-full.json",
    "B": "answer-eval-hybrid/cond-B/answers.json",
    "C": "answer-eval-hybrid/cond-C/answers-full.json",
    "D": "answer-eval-hybrid/cond-D/answers-full.json",
    "E": "answer-eval-hybrid/cond-E/answers-full.json",
    "F": "answer-eval-hybrid/cond-F/answers-full.json",
}

cases = {
    c["id"]: c
    for c in json.load(open("backend-shadow/answer-eval/compare-v2-20261218/cases-v2-100.json"))["cases"]
}

items = []
for conf, path in CONFS.items():
    full = json.load(open(path))
    assert len(full) == 100, (conf, len(full))
    for cid, ans in full.items():
        items.append({"conf": conf, "case_id": cid, "group": cases[cid]["group"],
                      "question": cases[cid]["question"], "answer": ans})

rng = random.Random(20261222)
rng.shuffle(items)
for n, it in enumerate(items):
    it["qid"] = f"Q{n+1:03d}"
json.dump(items, open("answer-eval-hybrid/blind-queue.json", "w"), ensure_ascii=False, indent=1)

recheck = sorted(rng.sample(range(600), 10))
print("total:", len(items), "recheck qids:", [f"Q{i+1:03d}" for i in recheck])
json.dump(recheck, open("answer-eval-hybrid/blind-recheck.json", "w"))
from collections import Counter
print(Counter((it["conf"], it["group"]) for it in items))

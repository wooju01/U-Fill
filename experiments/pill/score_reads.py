"""읽은 결과를 모아 각인·색·모양 정답 수와 약 순위를 낸다 (DB 읽기 전용). 순위는 동점이면 평균 순위."""
import json, os
from pathlib import Path
from sqlalchemy import create_engine
from sqlalchemy.orm import Session
from app.repositories.pill_identities import SqlPillIdentitiesRepository
from app.rules.pill_match import imprint_key
from app.schemas.pill import PillLook
from app.services import pill_photo
pill_photo.TOP_N = 10**6; W = Path(os.environ["PILL_WORK"])
A = {"0671": ("낙센에프정", "NAXENF500", "장방형", "노랑"), "0672": ("오로친에스정", "OST", "원형", "검정"), "0674": ("자나팜정0.125", "125", "타원형", "노랑"), "0675": ("자나팜정0.125", "", "타원형", "노랑")}
BLANK = {"0672_0", "0672_1", "0672_2", "0672_6", "0675_0"}  # 사진에 각인이 안 보이는 조각
R = {}
def add(m, s, f):
    if (W / f).exists():
        for l in open(W / f):
            d = json.loads(l)
            if "out" in d: R[(m, s, {"app": "cur"}.get(d["kind"], d["kind"]), d["photo"])] = d
for m, o in (("qwen35", "auto-qwen35.jsonl"), ("olm", "auto-olm.jsonl")):
    add(m, "auto", o)
    for s in ("crops", "auto", "dark"): add(m, s, f"ex-{m}-{s}.jsonl"); add(m, s, f"ex-{m}-b2-{s}.jsonl")
def photos(m, s, k): return sorted(p for (a, b, c, p) in R if (a, b, c) == (m, s, k))
eng = create_engine(os.environ["DATABASE_URL"], connect_args={"options": "-c default_transaction_read_only=on"})
with Session(eng) as s_:
    repo = SqlPillIdentitiesRepository(s_)
    def rank(look, p):
        c, _ = pill_photo.find_candidates(repo, PillLook(**look), None); s = next((x.score for x in c if x.item_name.startswith(A[p[:4]][0])), None); top = c[0].score if c else 0
        return (None if s is None else sum(x.score > s for x in c) + (sum(x.score == s for x in c) + 1) / 2), s, top
    print("## 겉모습")
    for s in ("crops", "auto"):
        for k in ("cur", "p1", "p1en"):
            ps = photos("qwen35", s, k); o = {p: R[("qwen35", s, k, p)] for p in ps}
            print(s, k, "모양", sum(d["out"]["shape"] == A[p[:4]][2] for p, d in o.items()), "색", sum(d["out"]["color"] == A[p[:4]][3] for p, d in o.items()), "/", len(ps), "평균초", round(sum(d["sec"] for d in o.values()) / max(1, len(ps)), 1))
            print("   ", {p: "/".join((d["out"]["shape"], d["out"]["color"], d["out"]["line"], d["out"]["form"])) for p, d in o.items()})
    print("## 각인")
    def tally(s, k, ps):
        ok = part = wrong = 0; det = {}
        for p in ps:
            im = R[("olm", s, k, p)]["out"].get("imprint", ""); key = imprint_key(im); t = "" if p.split("__")[0] in BLANK else A[p[:4]][1]
            if key == t: ok += bool(t)
            elif not key: pass
            elif t and (key in t): part += 1
            else: wrong += 1
            det[p] = im
        return ok, part, wrong, det
    for s in ("crops", "auto"):
        for k in ("cur", "a", "b", "b2"):
            ps = photos("olm", s, k); ok, part, wrong, det = tally(s, k, ps)
            print(s, k, "정답", ok, "부분", part, "틀림", wrong, "평균초", round(sum(R[("olm", s, k, p)]["sec"] for p in ps) / max(1, len(ps)), 1), det)
    print("raw b:", {p: R[("olm", "crops", "b", p)]["raw"] for p in photos("olm", "crops", "b")})
    print("## 합치기 (겉모습 × 각인)")
    for s in ("crops", "auto"):
        for lk in ("cur", "p1", "p1en"):
            for ik in ("cur", "a", "b", "b2"):
                r1 = r5 = bad = 0; det = []
                for p in photos("olm", s, ik):
                    look = {**R[("qwen35", s, lk, p)]["out"], "imprint": R[("olm", s, ik, p)]["out"].get("imprint", "")[:40]}; look.pop("bad", None)
                    r, sc, top = rank(look, p); r1 += r is not None and r < 2; r5 += r is not None and r <= 5; bad += top >= 80 and (sc or 0) < top; det.append(f"{p}:{r}/{sc}/{top}")
                print(s, lk, ik, "1위", r1, "5위", r5, "80↑오답", bad, det)
    print("## 어두운 사진 (둘 다 cur)")
    for v in ("L1", "L1fix", "L2", "L2fix", "L3", "L3fix"):
        ps = [p for p in photos("olm", "dark", "cur") if p.endswith("__" + v)]; ok, part, wrong, det = tally("dark", "cur", ps); r1 = r5 = bad = 0
        for p in ps:
            r, sc, top = rank({**R[("qwen35", "dark", "cur", p)]["out"], "imprint": det[p]}, p); r1 += r is not None and r < 2; r5 += r is not None and r <= 5; bad += top >= 80 and (sc or 0) < top
        q = {p[:-len(v) - 2]: R[("qwen35", "dark", "cur", p)]["out"] for p in ps}
        print(v, "각인", ok, part, wrong, "모양", sum(d["shape"] == A[p[:4]][2] for p, d in q.items()), "색", sum(d["color"] == A[p[:4]][3] for p, d in q.items()), "1위", r1, "5위", r5, "80↑오답", bad, {p.split("__")[0]: x for p, x in det.items()}, {p: d["color"] for p, d in q.items()})

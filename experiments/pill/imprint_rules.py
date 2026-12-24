"""각인 규칙 비교 (모델 없이): 식약처 자료에서 고른 약의 각인을 일부러 틀리게 한 뒤 정답이 5위 안에 드는지 센다.

①: 애매하면 빈칸으로 버림(모양·색으로만) / 그대로: 읽은 글자로 유사도 찾기(지금 코드) / +섞기: 1위 각인이 덜 맞으면 모양·색 후보도 함께
사용자가 고치면(②) '정확' 줄과 같아진다. DB는 읽기만 한다.
"""
import os, random, sys, time
from sqlalchemy import create_engine, text
from sqlalchemy.orm import Session
from app.repositories.pill_identities import SqlPillIdentitiesRepository
from app.rules.pill_match import form_kind, imprint_key
from app.schemas.pill import PillLook
from app.services import pill_photo
pill_photo.TOP_N = 10**6; N = int(sys.argv[1]) if len(sys.argv) > 1 else 200
rng = random.Random(0); AB = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
def drop(k): i = rng.randrange(len(k)); return k[:i] + k[i + 1:]
def swap(k): i = rng.randrange(len(k)); return k[:i] + rng.choice([c for c in AB if c != k[i]]) + k[i + 1:]
def rank(c, seq):
    """동점은 평균 순위로 (이름순 운을 빼려고)."""
    s = next((x.score for x in c if x.item_seq == seq), None)
    if s is None: return None, c[0].score if c else 0
    return sum(x.score > s for x in c) + (sum(x.score == s for x in c) + 1) / 2, c[0].score
eng = create_engine(os.environ["DATABASE_URL"], connect_args={"options": "-c default_transaction_read_only=on"})
with Session(eng) as s:
    repo = SqlPillIdentitiesRepository(s)
    seqs = [r[0] for r in s.execute(text("select item_seq from pill_identities where length(print_front_key) between 2 and 10 and print_front_key ~ '^[A-Z0-9]+$' order by md5(item_seq) limit :n"), {"n": N})]
    from app.db.models import PillIdentityRow
    from sqlalchemy import select
    pills = s.scalars(select(PillIdentityRow).where(PillIdentityRow.item_seq.in_(seqs))).all()
    pills = [(p.item_seq, imprint_key(p.print_front), p.drug_shape, (p.color_front or "").split(",")[0], form_kind(p.form_name)) for p in pills]
    cases = {"정확": lambda k: k, "한 글자 빠짐": drop, "한 글자 틀림": swap, "전부 틀림": lambda k: "".join(rng.choice(AB) for _ in k), "빈칸(①)": lambda k: ""}
    class Wide:  # 후보를 더 많이(limit), 모양·색 후보도 함께(mix)
        def __init__(self, limit, mix): self.limit, self.mix = limit, mix
        def find_by_imprint(self, keys, limit=None):  # 앱도 이제 1,000개 + 모양·색 섞기를 한다 (이 비교는 limit을 무시)
            found = repo.find_by_imprint(keys, self.limit)
            if self.mix: seen = {p.item_seq for p in found}; found += [p for p in repo.find_by_look({self.shape}, {self.color}, 6000) if p.item_seq not in seen]
            return found
        def find_by_look(self, *a): return repo.find_by_look(*a)
    way = sys.argv[2] if len(sys.argv) > 2 else "지금"
    use = {"지금": Wide(100, False), "후보1000": Wide(1000, False), "섞기": Wide(1000, True)}[way]; print("==", way)
    if way != "지금": cases.pop("빈칸(①)")
    print("경우 | 1위 | 5위 안 | 후보 100개에 없음 | 틀린 약이 80점 이상 단독/공동 1위 | 1위 점수 평균 | 초")
    for name, f in cases.items():
        r1 = r5 = none = bad = 0; tops = []; t = time.time()
        for seq, k, shape, color, form in pills:
            use.shape, use.color = shape, color
            c, _ = pill_photo.find_candidates(use, PillLook(imprint=f(k), shape=shape, color=color, form=form, line="없음"), None)
            r, top = rank(c, seq); r1 += r is not None and r < 2; r5 += r is not None and r <= 5; none += r is None
            mine = next((x.score for x in c if x.item_seq == seq), -1); bad += top >= 80 and mine < top; tops.append(top)
        n = len(pills); print(f"{name} | {r1*100//n}% | {r5*100//n}% | {none*100//n}% | {bad*100//n}% | {sum(tops)/n:.0f} | {time.time()-t:.0f}", flush=True)

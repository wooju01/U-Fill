"""약 벡터를 파인튜닝한 임베딩 모델(bge-m3-ufill)로 바꾸고, 비교하고, 되돌린다.

모델 파일은 저장소에 없다. 팀에서 따로 받아 홈 폴더 아래 models/bge-m3-ufill-Q8_0.gguf에 둔다 (다른 곳이면 --gguf).

적용 (백엔드를 끄고 backend 폴더에서):
    1. uv run python -m scripts.embedding_switch switch ufill
       새 벡터를 모두 만든 뒤 바꾼다. 약이 많으면 몇 시간 걸리고, 멈춰도 다시 실행하면 이어서 한다.
    2. 저장소 맨 위 models.jsonc의 bge-m3에서 "hf-repo" 줄을 아래처럼 바꾼다. 이 PC에서만 쓰고 커밋하지 않는다
       (팀원의 DB 벡터와 모델이 어긋나면 의미 검색이 엉뚱해진다).
           "file-path": "~/models/bge-m3-ufill-Q8_0.gguf",
    3. uv run python -m app.core.llm_server stop 으로 AI 서버를 끄고 백엔드를 켠다.
    4. uv run python -m scripts.embedding_switch check 가 '정상이에요.'인지 본다.
되돌리기: 백엔드를 끄고 switch base → models.jsonc를 원래대로 → 3, 4번.

명령:
    speed          새 모델 파일 확인 + 이 PC에서 걸리는 시간 재기 (DB는 읽기만)
    build          새 벡터를 따로 만든 테이블에 저장 (검색은 그대로, 멈춰도 이어서 함)
    compare        같은 질문으로 두 모델의 검색 결과 비교 (DB는 읽기만, build 뒤에)
    switch ufill   검색에 쓰는 벡터를 새 벡터로 바꿈 (지금 벡터는 따로 보관, 모자란 벡터는 만듦)
    switch base    원래 벡터로 되돌림
    check          지금 켜진 AI 서버의 모델과 DB 벡터가 짝이 맞는지 확인
    status         어디까지 했는지 보기

새 벡터와 원래 벡터는 앱이 쓰지 않는 스키마 embed_swap에 둔다. 앱 테이블은 switch에서만 바뀐다.
모델은 이 스크립트가 다른 포트(8099)에 잠깐 켰다가 끈다. 앱의 8080 서버와 설정 파일은 건드리지 않는다.
"""

import argparse
import json
import math
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

import httpx
from sqlalchemy import text

from app.core.config import get_settings
from app.db.database import get_engine
from app.providers import factory
from app.rag.indexer import embedding_input
from app.rag.retriever import PgVectorRetriever

BASE_REPO = "gpustack/bge-m3-GGUF:Q8_0"  # 지금 앱이 쓰는 모델 (models.jsonc의 bge-m3)
DEFAULT_GGUF = Path.home() / "models" / "bge-m3-ufill-Q8_0.gguf"
CHECK_FILE = "ufill_check_vectors.json"  # 코랩에서 만든 비교용 벡터 (GGUF 파일과 같은 폴더)
PORT = 8099
BATCH = 8
SAME_MODEL = 0.98  # 같은 모델이면 벡터가 거의 같다 (코사인)

SOURCE_SQL = """
    FROM drug_chunks c
    JOIN drug_sections s ON s.id = c.section_id
    JOIN drugs d ON d.id = s.drug_id
    WHERE c.embedding IS NOT NULL
"""

# 직접 쓴 증상 질문과, 그 증상에 쓰는 약의 효능 글에 있어야 할 낱말
QUESTIONS = [
    ("속이 쓰릴 때 먹는 약", "속쓰림|위산과다"),
    ("밥 먹고 나서 소화가 안 되고 더부룩해요", "소화불량|팽만"),
    ("머리가 지끈지끈 아파요", "두통"),
    ("생리할 때 배가 너무 아파요", "생리통|월경통|월경곤란"),
    ("이가 욱신거려서 못 참겠어요", "치통"),
    ("목이 따끔거리고 열이 나요", "인후|목의 통증|발열"),
    ("코가 막혀서 잠을 못 자겠어요", "코막힘|비충혈"),
    ("콧물이 줄줄 흐르고 재채기가 나요", "콧물|재채기|비염"),
    ("가래가 끓고 기침이 계속 나요", "가래|기침|객담"),
    ("설사를 계속해요", "설사"),
    ("며칠째 변을 못 봤어요", "변비"),
    ("차만 타면 속이 울렁거려요", "멀미"),
    ("모기에 물려서 가려워요", "벌레|가려움|가려운"),
    ("온몸에 두드러기가 났어요", "두드러기"),
    ("발가락 사이가 가렵고 껍질이 벗겨져요", "무좀|백선"),
    ("허리를 삐끗해서 아파요", "요통|근육통|염좌|삠"),
    ("무릎이 시큰거리고 아파요", "관절"),
    ("눈이 뻑뻑하고 건조해요", "안구건조|건조|눈의 피로"),
    ("입안이 헐어서 따가워요", "구내염|입안"),
    ("잠이 안 와요", "불면|수면"),
    ("혈압이 높아서 먹는 약", "고혈압"),
    ("당뇨 때문에 먹는 약", "당뇨"),
    ("자꾸 피곤하고 기운이 없어요", "피로|허약|육체"),
    ("칼에 베인 상처에 바르는 약", "상처|창상|베인"),
]


def conn():
    return get_engine().begin()


# ---------- 모델 서버 ----------
def server_args(label: str, gguf: Path) -> list[str]:
    return ["-hf", BASE_REPO] if label == "base" else ["-m", str(gguf)]


@contextmanager
def model_server(label: str, gguf: Path):
    """모델 하나를 8099에 켜고, 문장 → 벡터 함수를 돌려준다. 끝나면 끈다."""
    exe = shutil.which("llama-server")
    if exe is None:
        sys.exit("llama-server를 찾지 못했어요. llama.cpp를 설치했는지 확인하고, 터미널을 새로 열어 다시 해 주세요.")
    if label == "ufill" and not gguf.is_file():
        sys.exit(f"새 모델 파일이 없어요: {gguf}")
    if port_open(PORT):
        sys.exit(f"포트 {PORT}을 다른 프로그램이 쓰고 있어요. 앞서 실행한 이 스크립트가 남아 있는지 확인해 주세요.")
    print(f"[{label}] 모델을 켜는 중이에요...", flush=True)
    with tempfile.TemporaryFile() as log, httpx.Client(timeout=600) as client:
        # 옵션은 앱(models.jsonc의 bge-m3)과 같다
        proc = subprocess.Popen(
            [exe, *server_args(label, gguf), "--embedding", "--pooling", "cls", "-c", "8192", "-b", "8192",
             "-ub", "8192", "-ngl", "0", "--host", "127.0.0.1", "--port", str(PORT)],
            stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
        )
        try:
            wait_ready(proc, client, log)
            yield lambda texts: embed(client, texts)
        finally:
            proc.terminate()
            proc.wait(timeout=30)


def wait_ready(proc, client, log) -> None:
    for _ in range(600):
        if proc.poll() is not None:
            log.seek(0)
            tail = log.read().decode("utf-8", "replace")[-2000:]
            sys.exit(f"모델을 켜지 못했어요. 서버 출력:\n{tail}")
        try:
            if client.get(f"http://127.0.0.1:{PORT}/health").status_code == 200:
                return
        except httpx.HTTPError:
            pass
        time.sleep(0.5)
    sys.exit("모델이 5분 안에 켜지지 않았어요.")


def embed(client, texts: list[str]) -> list[list[float]]:
    res = client.post(f"http://127.0.0.1:{PORT}/v1/embeddings", json={"input": texts})
    res.raise_for_status()
    vectors = [d["embedding"] for d in sorted(res.json()["data"], key=lambda d: d["index"])]
    dim = get_settings().embedding_dim
    if len(vectors) != len(texts) or any(len(v) != dim for v in vectors):
        sys.exit(f"벡터 개수나 차원이 달라요 (있어야 할 차원 {dim}).")
    return vectors


def port_open(port: int) -> bool:
    with socket.socket() as s:
        s.settimeout(1)
        return s.connect_ex(("127.0.0.1", port)) == 0


# ---------- 벡터 ----------
def cosine(a, b) -> float:
    return sum(x * y for x, y in zip(a, b)) / (math.hypot(*a) * math.hypot(*b))


def to_pg(v) -> str:
    return "[" + ",".join(f"{x:.7f}" for x in v) + "]"


def from_pg(s: str) -> list[float]:
    return [float(x) for x in s.strip("[]").split(",")]


def text_of(r) -> str:
    return embedding_input(r.product_name, r.section_type, r.body)


# ---------- 보관 테이블 ----------
def tables_ready() -> bool:
    with conn() as c:
        return c.execute(text("SELECT to_regclass('embed_swap.vectors') IS NOT NULL")).scalar()


def create_tables() -> None:
    dim = get_settings().embedding_dim
    with conn() as c:
        c.execute(text("CREATE SCHEMA IF NOT EXISTS embed_swap"))
        c.execute(text(
            f"CREATE TABLE IF NOT EXISTS embed_swap.vectors (label text, chunk_id int, embedding vector({dim}) NOT NULL,"
            " PRIMARY KEY (label, chunk_id))"
        ))
        c.execute(text("CREATE TABLE IF NOT EXISTS embed_swap.state (active text NOT NULL, gguf text)"))
        c.execute(text("INSERT INTO embed_swap.state (active) SELECT 'base' WHERE NOT EXISTS (SELECT 1 FROM embed_swap.state)"))


def active_label() -> str:
    if not tables_ready():
        return "base"
    with conn() as c:
        return c.execute(text("SELECT active FROM embed_swap.state")).scalar()


def remember_gguf(gguf: Path) -> None:
    """다른 학습 결과의 벡터가 한 보관 자리에 섞이지 않게, 벡터를 만든 파일을 기억한다."""
    stamp = f"{gguf.name}:{gguf.stat().st_size}:{int(gguf.stat().st_mtime)}"
    with conn() as c:
        old = c.execute(text("SELECT gguf FROM embed_swap.state")).scalar()
        if old and old != stamp:
            sys.exit("앞서 만들던 벡터와 다른 모델 파일이에요. 섞이면 안 되니 멈췄어요. --gguf 경로를 확인해 주세요.")
        c.execute(text("UPDATE embed_swap.state SET gguf = :s"), {"s": stamp})


# ---------- 명령 ----------
def cmd_speed(args) -> None:
    with conn() as c:
        totals = c.execute(text(
            "SELECT d.kind, count(*) AS n, sum(length(c.body) + length(d.product_name) + length(s.section_type) + 5) AS chars"
            f" {SOURCE_SQL} GROUP BY d.kind ORDER BY d.kind DESC"
        )).all()
        samples = {t.kind: c.execute(text(
            f"SELECT d.product_name, s.section_type, c.body, c.embedding::text AS emb {SOURCE_SQL}"
            " AND d.kind = :k ORDER BY random() LIMIT 48"
        ), {"k": t.kind}).all() for t in totals}
    if not totals:
        sys.exit("DB에 벡터가 없어요.")
    with model_server("ufill", args.gguf) as run:
        check_colab_vectors(args.gguf, run)
        run(["준비 운동"] * BATCH)
        seconds_all = 0.0
        for t in totals:
            texts = [text_of(r) for r in samples[t.kind]]
            started = time.monotonic()
            vectors = [v for i in range(0, len(texts), BATCH) for v in run(texts[i : i + BATCH])]
            took = time.monotonic() - started
            estimate = took / sum(map(len, texts)) * float(t.chars)
            seconds_all += estimate
            near = sum(cosine(v, from_pg(r.emb)) for v, r in zip(vectors, samples[t.kind])) / len(vectors)
            print(f"{t.kind}: 글 조각 {t.n:,}개, 표본 {len(texts)}개에 {took:.0f}초 → 전부 약 {hours(estimate)}"
                  f" (지금 벡터와 비슷함 {near:.3f})")
    print(f"\n모두 만드는 데 약 {hours(seconds_all)} 걸려요. 표본으로 어림한 값이라 20~30%쯤 다를 수 있어요.")


def check_colab_vectors(gguf: Path, run) -> None:
    path = gguf.with_name(CHECK_FILE)
    if not path.is_file():
        print(f"코랩 비교 파일({CHECK_FILE})이 없어서 변환 확인은 건너뛰어요.")
        return
    data = json.loads(path.read_text(encoding="utf-8"))
    sims = [cosine(a, b) for a, b in zip(run(data["texts"]), data["vectors"])]
    ok = min(sims) >= SAME_MODEL
    print(f"코랩에서 학습한 모델과 비슷함: 평균 {sum(sims) / len(sims):.4f}, 가장 낮은 값 {min(sims):.4f} → "
          + ("정상" if ok else "이상해요"))
    if not ok:
        sys.exit("GGUF로 바꾸는 과정에서 모델이 달라진 것 같아요. 여기서 멈추고 이 줄을 알려 주세요.")


def hours(seconds: float) -> str:
    return f"{seconds / 3600:.1f}시간" if seconds >= 3600 else f"{max(1, round(seconds / 60))}분"


MISSING = " AND NOT EXISTS (SELECT 1 FROM embed_swap.vectors v WHERE v.label = :label AND v.chunk_id = c.id)"


def count_missing(label: str, c) -> int:
    return c.execute(text(f"SELECT count(*) {SOURCE_SQL} {MISSING}"), {"label": label}).scalar()


def build(label: str, gguf: Path) -> None:
    """label 모델의 벡터가 없는 글만 만든다. 사람 약부터, 그 안에서는 무작위 순서 (중간에 비교해도 공평하게)."""
    create_tables()
    with conn() as c:
        todo = c.execute(text(
            f"SELECT c.id, d.kind, length(c.body) + 30 AS chars {SOURCE_SQL} {MISSING} ORDER BY d.kind <> 'human', md5(c.id::text)"
        ), {"label": label}).all()
    if not todo:
        print(f"[{label}] 새로 만들 벡터가 없어요.")
        return
    left, done, done_chars = sum(r.chars for r in todo), 0, 0
    with model_server(label, gguf) as run:
        if label == "ufill":
            remember_gguf(gguf)
        print(f"[{label}] {len(todo):,}개를 만들어요. Ctrl+C로 멈춰도 다음에 이어서 해요.", flush=True)
        started = shown = time.monotonic()
        for i in range(0, len(todo), BATCH):
            ids = [r.id for r in todo[i : i + BATCH]]
            with conn() as c:
                rows = c.execute(text(
                    f"SELECT c.id, d.product_name, s.section_type, c.body {SOURCE_SQL} AND c.id = ANY(:ids)"
                ), {"ids": ids}).all()
            if rows:
                vectors = run([text_of(r) for r in rows])
                with conn() as c:
                    c.execute(text(
                        "INSERT INTO embed_swap.vectors (label, chunk_id, embedding) VALUES (:label, :id, CAST(:v AS vector))"
                        " ON CONFLICT (label, chunk_id) DO UPDATE SET embedding = EXCLUDED.embedding"
                    ), [{"label": label, "id": r.id, "v": to_pg(v)} for r, v in zip(rows, vectors)])
            done += len(ids)
            done_chars += sum(r.chars for r in todo[i : i + BATCH])
            now = time.monotonic()
            if now - shown >= 30 or done == len(todo):
                shown = now
                rest = (now - started) / done_chars * (left - done_chars)
                print(f"  {done:,}/{len(todo):,}" + (f" · 남은 시간 약 {hours(rest)}" if done < len(todo) else " · 끝"), flush=True)


def cmd_build(args) -> None:
    build("ufill", args.gguf)


def cmd_compare(args) -> None:
    if not tables_ready():
        sys.exit("먼저 build를 실행해 주세요.")
    active = active_label()
    if active not in ("base", "ufill"):
        sys.exit(f"모르는 상태예요: {active}")
    # 두 모델의 벡터가 모두 있는 글만 견준다. 지금 쓰는 쪽은 drug_chunks에서, 다른 쪽은 보관 테이블에서 읽는다
    other = "ufill" if active == "base" else "base"
    with conn() as c:
        ready = c.execute(text(
            f"SELECT count(*) {SOURCE_SQL} AND d.kind = 'human'"
            " AND EXISTS (SELECT 1 FROM embed_swap.vectors v WHERE v.label = :o AND v.chunk_id = c.id)"), {"o": other}).scalar()
        total = c.execute(text(f"SELECT count(*) {SOURCE_SQL} AND d.kind = 'human'")).scalar()
        names = c.execute(text(
            f"SELECT d.product_name, s.section_type {SOURCE_SQL} AND d.kind = 'human'"
            " AND s.section_type IN ('효능', '사용법', '주의사항', '상호작용', '부작용', '보관법')"
            " AND EXISTS (SELECT 1 FROM embed_swap.vectors v WHERE v.label = :o AND v.chunk_id = c.id)"
            " ORDER BY md5(c.id::text || 'q') LIMIT 60"), {"o": other}).all()
        side = c.execute(text("SELECT count(*) FROM embed_swap.vectors WHERE label = :o"), {"o": other}).scalar()
    if not side or not ready:
        sys.exit("비교할 벡터가 아직 없어요. build를 먼저 실행해 주세요.")
    print(f"사람 약 글 {ready:,}/{total:,}개로 비교해요." + ("" if ready == total else " (아직 만드는 중이라 만든 것끼리만 견줘요)"))

    name_tests = list({(short_name(r.product_name), r.section_type) for r in names if short_name(r.product_name)})
    queries = [q for q, _ in QUESTIONS] + [f"{n} {s}" for n, s in name_tests]
    results = {}
    for label in ("base", "ufill"):
        with model_server(label, args.gguf) as run:
            vectors = [v for i in range(0, len(queries), BATCH) for v in run(queries[i : i + BATCH])]
        with conn() as c:
            results[label] = [search(c, v, label == active, other) for v in vectors]

    n = len(QUESTIONS)
    rows = []
    for label in ("base", "ufill"):
        hits = [[r.section_type == "효능" and bool(re.search(pat, r.body)) for r in results[label][i]]
                for i, (_, pat) in enumerate(QUESTIONS)]
        named = [[r.section_type == s and short_name(r.product_name) == nm for r in results[label][n + i]]
                 for i, (nm, s) in enumerate(name_tests)]
        rows.append((label, hits, named))
    print(f"\n{'':<8}{'증상 1등':>8}{'증상 10개 중 맞는 약':>16}{'이름 1등':>10}{'이름 5등 안':>10}")
    for label, hits, named in rows:
        print(f"{label:<8}{sum(any(h[:1]) for h in hits):>8}/{n}{sum(map(sum, hits)) / n:>14.1f}개"
              f"{sum(any(h[:1]) for h in named):>10}/{len(named)}{sum(any(h[:5]) for h in named):>10}/{len(named)}")
    print("\n질문마다 (맞는 약 수, 1~3등):")
    for i, (q, _) in enumerate(QUESTIONS):
        print(f"\n[질문] {q}")
        for label, hits, _ in rows:
            top = " / ".join(("o " if ok else "x ") + r.product_name[:18] for ok, r in list(zip(hits[i], results[label][i]))[:3])
            print(f"  {label:<6} {sum(hits[i])}/10  {top}")
    print("\no는 효능 글에 그 증상 낱말이 있다는 뜻이에요. 낱말로만 본 것이라 직접 읽어 보고 판단해 주세요.")


def short_name(product: str) -> str:
    """'타이레놀정500밀리그람(아세트아미노펜)' → '타이레놀정'."""
    return re.split(r"[\d(\[_]", product)[0].strip()


def search(c, vector, use_app_table: bool, other: str):
    """앱의 의미 검색(PgVectorRetriever)과 같은 순서로 약 10개."""
    emb = "c.embedding" if use_app_table else "v.embedding"
    return c.execute(text(f"""
        WITH ranked AS (
            SELECT d.id AS drug_id, d.product_name, s.section_type, c.body,
                   ({emb} <=> CAST(:qv AS vector)) - CASE WHEN s.section_type = '효능' THEN :boost ELSE 0 END AS dist
            FROM drug_chunks c JOIN drug_sections s ON s.id = c.section_id JOIN drugs d ON d.id = s.drug_id
            JOIN embed_swap.vectors v ON v.chunk_id = c.id AND v.label = :o
            WHERE c.embedding IS NOT NULL AND d.kind = 'human'
        ), best AS (SELECT DISTINCT ON (drug_id) * FROM ranked ORDER BY drug_id, dist)
        SELECT * FROM best ORDER BY dist LIMIT 10
    """), {"qv": to_pg(vector), "boost": PgVectorRetriever.EFFICACY_BOOST, "o": other}).all()


def sample_match(c, run) -> tuple[int, int]:
    """DB 벡터 표본(무작위 16개 + 가장 최근 16개)이 run 모델의 벡터와 같은지. (같은 수, 본 수)."""
    rows = c.execute(text(
        f"SELECT * FROM (SELECT d.product_name, s.section_type, c.body, c.embedding::text AS emb {SOURCE_SQL} ORDER BY random() LIMIT 16) a"
        f" UNION ALL SELECT * FROM (SELECT d.product_name, s.section_type, c.body, c.embedding::text {SOURCE_SQL} ORDER BY c.id DESC LIMIT 16) b"
    )).all()
    vectors = [v for i in range(0, len(rows), BATCH) for v in run([text_of(r) for r in rows[i : i + BATCH]])]
    return sum(cosine(v, from_pg(r.emb)) >= SAME_MODEL for v, r in zip(vectors, rows)), len(rows)


def cmd_switch(args) -> None:
    target, current = args.target, active_label()
    if target == current:
        sys.exit(f"이미 {target} 벡터를 쓰고 있어요. 바꾸지 않았어요.")
    if port_open(8000):
        sys.exit("백엔드가 켜져 있어요(포트 8000). 백엔드 창에서 Ctrl+C로 끈 뒤 다시 실행해 주세요. 아직 바꾸지 않았어요.")
    create_tables()
    # 원래 벡터라고 보관할 것이 정말 지금 모델의 것인지 먼저 본다
    with model_server(current, args.gguf) as run, conn() as c:
        same, seen = sample_match(c, run)
    if same < seen:
        sys.exit(f"DB 벡터 표본 {seen}개 중 {seen - same}개가 {current} 모델과 달라요. 바꾸지 않고 멈췄어요. 이 줄을 알려 주세요.")
    build(target, args.gguf)  # 그사이 새로 들어온 약의 벡터까지 채운다
    with conn() as c:  # 여기부터 한 묶음: 하나라도 실패하면 모두 취소된다
        c.execute(text("LOCK TABLE drug_chunks IN SHARE ROW EXCLUSIVE MODE"))
        missing = count_missing(target, c)
        if missing:
            sys.exit(f"{target} 벡터가 {missing}개 모자라요. 바꾸지 않았어요. 다시 실행해 주세요.")
        kept = c.execute(text(
            "INSERT INTO embed_swap.vectors (label, chunk_id, embedding)"
            " SELECT :cur, id, embedding FROM drug_chunks WHERE embedding IS NOT NULL"
            " ON CONFLICT (label, chunk_id) DO UPDATE SET embedding = EXCLUDED.embedding"), {"cur": current}).rowcount
        changed = c.execute(text(
            "UPDATE drug_chunks c SET embedding = v.embedding FROM embed_swap.vectors v"
            " WHERE v.label = :t AND v.chunk_id = c.id AND c.embedding IS NOT NULL"), {"t": target}).rowcount
        if kept != changed:
            raise RuntimeError(f"보관한 수({kept})와 바꾼 수({changed})가 달라 취소했어요.")
        c.execute(text("UPDATE embed_swap.state SET active = :t"), {"t": target})
    print(f"\n{current} 벡터 {kept:,}개를 보관하고 {target} 벡터로 바꿨어요.")
    print("아직 백엔드를 켜지 마세요. models.jsonc의 bge-m3도 같은 모델로 바꾼 뒤 켜고, check로 확인해 주세요.")


def cmd_check(args) -> None:
    settings = get_settings()
    if settings.is_mock("embedding"):
        sys.exit("임베딩이 mock으로 되어 있어 확인할 수 없어요.")
    embedder = factory.make_embedding(settings)
    embedder.timeout = 300
    with conn() as c:
        same, seen = sample_match(c, embedder.embed)
    print(f"DB 벡터: {active_label()} · 표본 {seen}개 중 {same}개가 지금 켜진 AI 서버의 모델과 같아요.")
    print("정상이에요." if same == seen else "짝이 맞지 않아요! 검색 결과가 엉뚱해질 수 있어요. models.jsonc와 AI 서버 재시작을 확인해 주세요.")


def cmd_status(args) -> None:
    print(f"검색에 쓰는 벡터: {active_label()}")
    with conn() as c:
        total = c.execute(text(f"SELECT count(*) {SOURCE_SQL}")).scalar()
        print(f"전체 글 조각: {total:,}개")
        if tables_ready():
            for label in ("base", "ufill"):
                print(f"보관된 {label} 벡터: {total - count_missing(label, c):,}개")


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--gguf", type=Path, default=DEFAULT_GGUF, help=f"새 모델 파일 (기본: {DEFAULT_GGUF})")
    sub = p.add_subparsers(dest="command", required=True)
    for name, fn in {"speed": cmd_speed, "build": cmd_build, "compare": cmd_compare,
                     "check": cmd_check, "status": cmd_status}.items():
        sub.add_parser(name).set_defaults(fn=fn)
    s = sub.add_parser("switch")
    s.add_argument("target", choices=["ufill", "base"])
    s.set_defaults(fn=cmd_switch)
    args = p.parse_args()
    try:
        args.fn(args)
    except KeyboardInterrupt:
        sys.exit("\n멈췄어요. 다시 실행하면 이어서 해요.")


if __name__ == "__main__":
    main()

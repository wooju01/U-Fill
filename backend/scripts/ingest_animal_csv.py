"""동물용 약 CSV(농림축산검역본부 품목 등록현황) → drugs·drug_sections 저장 → 임베딩 → drug_chunks 저장.

실행 (backend 폴더에서):
    python -m scripts.ingest_animal_csv data/animal/animal_2023.csv              # 저장 + 임베딩
    python -m scripts.ingest_animal_csv data/animal/animal_2023.csv --no-embed   # 저장만 (임베딩 서버 없이)
    python -m scripts.ingest_animal_csv data/animal/animal_2019.csv --unlisted   # 옛 파일: 2023 목록에 없던 약만 '없음'으로 보탬

옛 파일(2019 등)은 2023 파일을 먼저 넣은 뒤 --unlisted로 넣는다. 이미 있는 약은 건너뛰므로 2023에도 있는 약은 '있음'이 유지되고,
옛 파일에만 있는 약은 '2023 허가 목록에 없음'(허가 취소 가능)으로 저장된다.

1단계: 약을 모두 저장한다 (몇 초~수십 초). 저장하면 '동물용 약' 탭 제품명 검색에 바로 나온다.
2단계: 아직 청크가 없는 '허가정보' 항목만 임베딩한다 → 통합 검색에도 나온다. 멈춰도 다시 실행하면 이어서 진행.
CSV에는 적응증이 없어 효능 문장은 만들지 않는다.
"""

import argparse
import logging
import time

from sqlalchemy import select, update

from app.core.config import get_settings
from app.db.database import get_sessionmaker
from app.db.models import Drug, DrugChunk
from app.db.models import DrugSection as DrugSectionRow
from app.providers import factory
from app.providers.public_data.animal_csv import LISTED, SOURCE, UNLISTED, parse_csv
from app.rag.chunker import chunk_text
from app.rag.indexer import embedding_input
from app.repositories.drugs import SqlDrugsRepository

log = logging.getLogger("ingest_animal_csv")

COMMIT_EVERY = 500  # 1단계 커밋 단위
EMBED_BATCH = 64  # 2단계 한 번에 임베딩할 항목 수


def save_all(session_factory, path: str, force: bool, permit_status: str = LISTED) -> None:
    drugs = parse_csv(path, permit_status)
    log.info("CSV에서 약 %d건 읽음 (의료기기 제외)", len(drugs))
    saved = skipped = 0
    with session_factory() as session:
        repo = SqlDrugsRepository(session)
        for i, d in enumerate(drugs, 1):
            if not force and repo.has_drug(d.item_code):
                skipped += 1
                continue
            repo.save_drug("animal", d, SOURCE, chunks=[])
            saved += 1
            if i % COMMIT_EVERY == 0:
                repo.commit()
                log.info("저장 %d · 건너뜀 %d / %d", saved, skipped, len(drugs))
        repo.commit()
        if permit_status == LISTED:
            # 실시간 검색(2019 자료)으로 먼저 저장된 약은 '없음'으로 들어가 있다 → 2023 목록에 있으면 '있음'으로 고친다
            codes = [d.item_code for d in drugs]
            fixed = 0
            for start in range(0, len(codes), COMMIT_EVERY):
                fixed += session.execute(
                    update(Drug)
                    .where(Drug.item_code.in_(codes[start : start + COMMIT_EVERY]))
                    .where(Drug.permit_status.is_distinct_from(LISTED))
                    .values(permit_status=LISTED)
                ).rowcount
            session.commit()
            if fixed:
                log.info("이미 있던 약 %d건의 허가 상태를 '%s'으로 고침", fixed, LISTED)
    log.info("1단계 끝: 저장 %d · 건너뜀(이미 있음) %d", saved, skipped)


def embed_missing(session_factory, embedder) -> None:
    done = 0
    started = time.monotonic()
    while True:
        with session_factory() as session:
            rows = session.execute(
                select(DrugSectionRow.id, DrugSectionRow.section_type, DrugSectionRow.body, Drug.product_name)
                .join(Drug, Drug.id == DrugSectionRow.drug_id)
                .where(DrugSectionRow.source == SOURCE)
                .where(~select(DrugChunk.id).where(DrugChunk.section_id == DrugSectionRow.id).exists())
                .order_by(DrugSectionRow.id)
                .limit(EMBED_BATCH)
            ).all()
            if not rows:
                break
            items = [(r.id, r.section_type, r.product_name, c) for r in rows for c in chunk_text(r.body)]
            vectors = embedder.embed([embedding_input(name, st, c) for _, st, name, c in items])
            session.add_all(
                DrugChunk(section_id=sid, body=c, embedding=v) for (sid, _, _, c), v in zip(items, vectors)
            )
            session.commit()
            done += len(rows)
            log.info("임베딩 %d건 · %.0f초", done, time.monotonic() - started)
    log.info("2단계 끝: 임베딩 %d건", done)


def main() -> None:
    parser = argparse.ArgumentParser(description="동물용 약 CSV를 적재하고 임베딩한다.")
    parser.add_argument("csv", help="공공데이터포털에서 받은 '동물용의약품등 품목 등록현황' CSV 경로")
    parser.add_argument("--no-embed", action="store_true", help="저장만 하고 임베딩은 하지 않음")
    parser.add_argument("--force", action="store_true", help="이미 저장된 약도 다시 저장 (임베딩도 다시)")
    parser.add_argument(
        "--unlisted", action="store_true", help="2023 목록이 아닌 옛 파일: 새로 넣는 약을 '2023 허가 목록에 없음'으로 저장"
    )
    args = parser.parse_args()

    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s", datefmt="%H:%M:%S")
    logging.getLogger("httpx").setLevel(logging.WARNING)
    settings = get_settings()
    session_factory = get_sessionmaker()

    if args.unlisted and args.force:
        raise SystemExit("--unlisted와 --force를 같이 쓰면 2023 목록에 있는 약까지 '없음'으로 덮어씁니다.")
    save_all(session_factory, args.csv, args.force, UNLISTED if args.unlisted else LISTED)
    if args.no_embed:
        return
    if settings.is_mock("embedding"):
        raise SystemExit("임베딩이 mock입니다. .env에 MOCK_EMBEDDING=false를 넣고 임베딩 서버를 켜세요.")
    embed_missing(session_factory, factory.make_embedding(settings))


if __name__ == "__main__":
    main()

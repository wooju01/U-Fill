"""식약처 e약은요 API → drugs·drug_sections 저장 → 청킹 → 임베딩 → drug_chunks(pgvector) 저장.

실행 (backend 폴더에서, 임베딩 서버가 떠 있어야 함):
    python -m scripts.ingest_e_drug                 # 전체 (약 4,700건)
    python -m scripts.ingest_e_drug --pages 2       # 앞의 2페이지(200건)만
    python -m scripts.ingest_e_drug --name 타이레놀  # 제품명으로 골라서

이미 같은 수정일로 저장된 약은 건너뛰므로 중간에 멈춰도 다시 실행하면 이어서 진행된다.
"""

import argparse
import logging
import time

from sqlalchemy.exc import IntegrityError

from app.core.config import get_settings
from app.db.database import get_sessionmaker
from app.providers import factory
from app.providers.public_data.e_drug import SOURCE
from app.rag.indexer import build_chunk_vectors
from app.repositories.drugs import SqlDrugsRepository

log = logging.getLogger("ingest_e_drug")


def main() -> None:
    parser = argparse.ArgumentParser(description="e약은요 데이터를 적재하고 임베딩한다.")
    parser.add_argument("--pages", type=int, default=0, help="가져올 페이지 수 (0이면 전체)")
    parser.add_argument("--start-page", type=int, default=1)
    parser.add_argument("--rows", type=int, default=100, help="페이지당 건수 (최대 100)")
    parser.add_argument("--name", default=None, help="제품명 검색어 (API itemName)")
    parser.add_argument("--force", action="store_true", help="이미 저장된 약도 다시 임베딩")
    args = parser.parse_args()

    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s", datefmt="%H:%M:%S")
    logging.getLogger("httpx").setLevel(logging.WARNING)  # 요청마다 찍히는 로그 끄기
    settings = get_settings()
    if settings.is_mock("embedding"):
        raise SystemExit("임베딩이 mock입니다. .env에 MOCK_EMBEDDING=false(또는 USE_MOCK=false)를 넣고 임베딩 서버를 켜세요.")

    api = factory.make_e_drug_client(settings)
    embedder = factory.make_embedding(settings)
    session_factory = get_sessionmaker()

    page = args.start_page
    saved = skipped = chunks_total = 0
    started = time.monotonic()
    while True:
        result = api.fetch_page(page, args.rows, args.name)
        if not result.items:
            break
        last_page = -(-result.total_count // args.rows)
        with session_factory() as session:
            repo = SqlDrugsRepository(session)
            for drug in result.items:
                if not args.force and repo.is_up_to_date(drug.item_code, drug.updated_at):
                    skipped += 1
                    continue
                try:
                    chunks = build_chunk_vectors(drug.product_name, drug.sections, embedder)
                    repo.save_drug("human", drug, SOURCE, chunks)
                    session.commit()  # 약 하나씩 커밋 (중간에 멈춰도 저장분은 남음)
                except IntegrityError:
                    # 검색 화면에서 같은 약을 동시에 받아 온 경우. 다음 실행 때 다시 처리된다
                    session.rollback()
                    log.warning("저장 충돌, 건너뜀: %s", drug.item_code)
                    continue
                saved += 1
                chunks_total += len(chunks)
        elapsed = time.monotonic() - started
        log.info(
            "페이지 %d/%d 완료 · 저장 %d · 건너뜀 %d · 청크 %d · %.0f초",
            page, last_page, saved, skipped, chunks_total, elapsed,
        )
        if page >= last_page or (args.pages and page - args.start_page + 1 >= args.pages):
            break
        page += 1

    log.info("끝: 저장 %d건, 건너뜀 %d건, 청크 %d개", saved, skipped, chunks_total)


if __name__ == "__main__":
    main()

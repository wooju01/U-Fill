"""식약처 DUR 품목정보 API → drugs·drug_sections 저장 → 청킹 → 임베딩 → drug_chunks 저장.

e약은요에 없는 약(대부분 전문의약품)을 보강한다. e약은요 정보가 이미 있는 약에는 DUR '주의사항'만 보탠다.

실행 (backend 폴더에서, 임베딩 서버가 떠 있어야 함):
    python -m scripts.ingest_dur              # 전체 (약 2만 3천 건)
    python -m scripts.ingest_dur --pages 2    # 앞의 2페이지(200건)만

먼저 유형별 상세(임부금기·노인주의 등, 약 3만 건)를 모두 받아 둔 뒤(몇 분) 품목을 적재한다.
이미 DUR 항목·청크가 있는 약은 건너뛰므로 멈춰도 다시 실행하면 이어서 진행된다.
"""

import argparse
import logging
import time

from sqlalchemy.exc import IntegrityError

from app.core.config import get_settings
from app.db.database import get_sessionmaker
from app.providers import factory
from app.providers.public_data.dur import LIST_OP, SOURCE, build_drug
from app.rag.indexer import build_chunk_vectors
from app.repositories.drugs import SqlDrugsRepository
from app.services.drug_loader import SKIP_EMBED_BY_SOURCE

log = logging.getLogger("ingest_dur")

# 보관법은 검색에 쓸모가 적어 임베딩하지 않는다 (저장은 함)
SKIP_EMBED = SKIP_EMBED_BY_SOURCE[SOURCE]


def main() -> None:
    parser = argparse.ArgumentParser(description="DUR 품목정보를 적재하고 임베딩한다.")
    parser.add_argument("--pages", type=int, default=0, help="가져올 품목 페이지 수 (0이면 전체)")
    parser.add_argument("--start-page", type=int, default=1)
    parser.add_argument("--rows", type=int, default=100, help="페이지당 건수 (최대 100)")
    parser.add_argument("--force", action="store_true", help="이미 저장된 약도 다시 임베딩")
    args = parser.parse_args()

    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s", datefmt="%H:%M:%S")
    logging.getLogger("httpx").setLevel(logging.WARNING)
    settings = get_settings()
    if settings.is_mock("embedding"):
        raise SystemExit("임베딩이 mock입니다. .env에 MOCK_EMBEDDING=false를 넣고 임베딩 서버를 켜세요.")

    api = factory.make_dur_client(settings)
    embedder = factory.make_embedding(settings)
    session_factory = get_sessionmaker()

    log.info("유형별 상세(임부금기·노인주의 등) 받는 중…")
    details = api.fetch_details()
    log.info("상세 %d개 품목분 받음", len(details))

    page = args.start_page
    saved = skipped = chunks_total = 0
    started = time.monotonic()
    while True:
        result = api.fetch(LIST_OP, page, args.rows)
        if not result.items:
            break
        last_page = -(-result.total_count // args.rows)
        with session_factory() as session:
            repo = SqlDrugsRepository(session)
            for item in result.items:
                drug = build_drug(item, details.get(str(item.get("ITEM_SEQ")), []))
                if not drug.item_code:
                    continue
                if not args.force and repo.is_up_to_date(drug.item_code, None, SOURCE):
                    skipped += 1
                    continue
                try:
                    drug = repo.sections_to_store(drug, SOURCE)
                    chunks = build_chunk_vectors(drug.product_name, drug.sections, embedder, SKIP_EMBED)
                    repo.save_drug("human", drug, SOURCE, chunks)
                    session.commit()
                except IntegrityError:
                    session.rollback()
                    log.warning("저장 충돌, 건너뜀: %s", drug.item_code)
                    continue
                saved += 1
                chunks_total += len(chunks)
        log.info(
            "페이지 %d/%d 완료 · 저장 %d · 건너뜀 %d · 청크 %d · %.0f초",
            page, last_page, saved, skipped, chunks_total, time.monotonic() - started,
        )
        if page >= last_page or (args.pages and page - args.start_page + 1 >= args.pages):
            break
        page += 1

    log.info("끝: 저장 %d건, 건너뜀 %d건, 청크 %d개", saved, skipped, chunks_total)


if __name__ == "__main__":
    main()

"""이미 저장된 사람 약의 마약류 구분(drugs.narcotic_kind)을 식약처 허가정보로 채운다.

새로 저장되는 약은 허가정보를 받을 때 함께 채워지므로, 마이그레이션 0017 전에 저장된 약에만 쓴다.
아직 확인하지 않은 약(narcotic_kind가 NULL)만 품목기준코드로 하나씩 조회한다. 멈춰도 다시 실행하면 이어서 한다.

실행 (backend 폴더에서, `alembic upgrade head` 뒤):
    uv run python -m scripts.backfill_narcotic              # 전체
    uv run python -m scripts.backfill_narcotic --limit 100  # 100개만 (먼저 시험)

허가정보는 한 건에 설명서 전문이 붙어 무겁고(한 번에 1~18초), 공공데이터포털 개발 계정은 하루 호출 수가 정해져 있다.
약이 많으면 며칠에 나눠 돌린다. 허가정보에서 못 찾은 약(조회 실패 포함)은 NULL로 두어 다음 실행 때 다시 본다.
"""

import argparse
import logging
from concurrent.futures import ThreadPoolExecutor

from sqlalchemy import select

from app.core.config import get_settings
from app.db.database import get_sessionmaker
from app.db.models import Drug
from app.providers import factory

log = logging.getLogger("backfill_narcotic")


def main() -> None:
    parser = argparse.ArgumentParser(description="저장된 사람 약의 마약류 구분을 식약처 허가정보로 채운다.")
    parser.add_argument("--limit", type=int, default=0, help="조회할 약 수 (0이면 전체)")
    parser.add_argument("--workers", type=int, default=4, help="동시에 조회할 수 (공공 API에 무리가 가지 않게 작게)")
    args = parser.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s")
    logging.getLogger("httpx").setLevel(logging.WARNING)  # 요청 주소에 키가 들어가므로 끈다

    label = factory.make_drug_label(get_settings())
    if not hasattr(label, "narcotic_kind"):
        raise SystemExit("식약처 약 설명서가 mock입니다. .env의 MOCK_WEB을 false로 하고 DATA_GO_KR_API_KEY를 넣어 주세요.")

    session = get_sessionmaker()()
    try:
        query = (
            select(Drug.id, Drug.item_code)
            .where(Drug.kind == "human", Drug.item_code.is_not(None), Drug.narcotic_kind.is_(None))
            .order_by(Drug.id)
        )
        if args.limit:
            query = query.limit(args.limit)
        rows = session.execute(query).all()
        log.info("확인할 약 %d개", len(rows))
        found = narcotic = missed = 0
        with ThreadPoolExecutor(max_workers=max(1, args.workers)) as pool:
            for n, ((drug_id, code), kind) in enumerate(zip(rows, pool.map(lambda r: label.narcotic_kind(r[1]), rows)), 1):
                if kind is None:
                    missed += 1
                else:
                    session.get(Drug, drug_id).narcotic_kind = kind[:20]
                    found += 1
                    narcotic += bool(kind)
                if n % 50 == 0:
                    session.commit()
                    log.info("%d/%d (채움 %d · 그중 마약류 %d · 못 찾음 %d)", n, len(rows), found, narcotic, missed)
        session.commit()
        log.info("끝: 채움 %d · 그중 마약류 %d · 못 찾음 %d (못 찾은 약은 다음 실행 때 다시 봄)", found, narcotic, missed)
    finally:
        session.close()


if __name__ == "__main__":
    main()

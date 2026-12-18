"""이미 저장된 사람 약의 성분(drugs.ingredients)이 비어 있으면 식약처 허가정보 → DUR 품목정보로 채운다.

e약은요에는 성분 칸이 없고, 채팅·검색이 허가정보로 저장한 약도 예전에는 성분을 넣지 않았다 (2026-12-18 실측: 사람 약 348개 중 240개가 빔,
게보린정에 카페인이 든 걸 채팅이 몰랐음). 새로 저장되는 허가정보·DUR 약은 저장할 때 함께 채워지므로, 이미 있는 약에만 쓴다.
성분이 비어 있는 약만 품목기준코드로 하나씩 조회한다. 멈춰도 다시 실행하면 이어서 한다.

실행 (backend 폴더에서):
    uv run python -m scripts.backfill_ingredients              # 전체
    uv run python -m scripts.backfill_ingredients --limit 50   # 50개만 (먼저 시험)

허가정보는 한 건에 설명서 전문이 붙어 무겁고(한 번에 1~18초), 공공데이터포털 개발 계정은 하루 호출 수가 정해져 있다.
약이 많으면 며칠에 나눠 돌린다. 두 곳 모두에서 못 찾은 약(조회 실패 포함)은 비워 두어 다음 실행 때 다시 본다.
"""

import argparse
import logging
from concurrent.futures import ThreadPoolExecutor

from sqlalchemy import func, or_, select

from app.core.config import get_settings
from app.db.database import get_sessionmaker
from app.db.models import Drug
from app.providers import factory

log = logging.getLogger("backfill_ingredients")


def main() -> None:
    parser = argparse.ArgumentParser(description="저장된 사람 약의 빈 성분을 식약처 허가정보·DUR 품목정보로 채운다.")
    parser.add_argument("--limit", type=int, default=0, help="조회할 약 수 (0이면 전체)")
    parser.add_argument("--workers", type=int, default=4, help="동시에 조회할 수 (공공 API에 무리가 가지 않게 작게)")
    args = parser.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s")
    logging.getLogger("httpx").setLevel(logging.WARNING)  # 요청 주소에 키가 들어가므로 끈다

    label = factory.make_drug_label(get_settings())
    if not hasattr(label, "ingredients_of"):
        raise SystemExit("식약처 약 설명서가 mock입니다. .env의 MOCK_WEB을 false로 하고 DATA_GO_KR_API_KEY를 넣어 주세요.")

    session = get_sessionmaker()()
    try:
        query = (
            select(Drug.id, Drug.item_code)
            .where(
                Drug.kind == "human",
                Drug.item_code.is_not(None),
                Drug.item_code != "",
                or_(Drug.ingredients.is_(None), func.cardinality(Drug.ingredients) == 0),
            )
            .order_by(Drug.id)
        )
        if args.limit:
            query = query.limit(args.limit)
        rows = session.execute(query).all()
        log.info("채울 약 %d개", len(rows))
        found = missed = 0
        with ThreadPoolExecutor(max_workers=max(1, args.workers)) as pool:
            for n, ((drug_id, _code), names) in enumerate(zip(rows, pool.map(lambda r: label.ingredients_of(r[1]), rows)), 1):
                if names:
                    session.get(Drug, drug_id).ingredients = [name[:200] for name in names]
                    found += 1
                else:
                    missed += 1
                if n % 50 == 0:
                    session.commit()
                    log.info("%d/%d (채움 %d · 못 찾음 %d)", n, len(rows), found, missed)
        session.commit()
        log.info("끝: 채움 %d · 못 찾음 %d (못 찾은 약은 다음 실행 때 다시 봄)", found, missed)
    finally:
        session.close()


if __name__ == "__main__":
    main()

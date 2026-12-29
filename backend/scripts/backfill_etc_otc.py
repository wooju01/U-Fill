"""이미 저장된 사람 약의 전문/일반 구분(drugs.etc_otc)이 비어 있으면 식약처 허가정보 → DUR 품목정보로 채운다.

e약은요에는 이 칸이 없어 e약은요로만 저장된 약은 비어 있다 (2026-12-29 실측: 이 PC 사람 약 461개 중 177개, 모두 e약은요만).
새로 저장되는 약은 저장한 뒤 뒤에서 채우므로(dependencies.fill_etc_otc_in_background), 이미 있는 약에만 쓴다.
비어 있는 약만 품목기준코드로 하나씩 조회한다. 멈춰도 다시 실행하면 이어서 한다.
허가정보·DUR 둘 다에 없으면 짐작해 넣지 않고 비워 둔다 (사용자 결정 — e약은요가 일반의약품 위주여도 '일반'으로 넣지 않음).

실행 (backend 폴더에서):
    uv run python -m scripts.backfill_etc_otc              # 전체
    uv run python -m scripts.backfill_etc_otc --limit 50   # 50개만 (먼저 시험)

허가정보는 한 건에 설명서 전문이 붙어 무겁고(한 번에 1~18초), 공공데이터포털 개발 계정은 하루 호출 수가 정해져 있다.
약이 많으면 며칠에 나눠 돌린다. 못 찾은 약(조회 실패 포함)은 비워 두어 다음 실행 때 다시 본다.
"""

import argparse
import logging
from concurrent.futures import ThreadPoolExecutor

from app.core.config import get_settings
from app.db.database import get_sessionmaker
from app.providers import factory
from app.repositories.drugs import SqlDrugsRepository

log = logging.getLogger("backfill_etc_otc")


def main() -> None:
    parser = argparse.ArgumentParser(description="저장된 사람 약의 빈 전문/일반 구분을 식약처 허가정보·DUR 품목정보로 채운다.")
    parser.add_argument("--limit", type=int, default=0, help="조회할 약 수 (0이면 전체)")
    parser.add_argument("--workers", type=int, default=4, help="동시에 조회할 수 (공공 API에 무리가 가지 않게 작게)")
    args = parser.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s")
    logging.getLogger("httpx").setLevel(logging.WARNING)  # 요청 주소에 키가 들어가므로 끈다

    label = factory.make_drug_label(get_settings())
    if not hasattr(label, "etc_otc_of"):
        raise SystemExit("식약처 약 설명서가 mock입니다. .env의 MOCK_WEB을 false로 하고 DATA_GO_KR_API_KEY를 넣어 주세요.")

    session = get_sessionmaker()()
    try:
        repo = SqlDrugsRepository(session)
        codes = repo.codes_missing_etc_otc(args.limit or 10_000_000)
        log.info("채울 약 %d개", len(codes))
        found = missed = 0
        with ThreadPoolExecutor(max_workers=max(1, args.workers)) as pool:
            for n, (code, value) in enumerate(zip(codes, pool.map(label.etc_otc_of, codes)), 1):
                if value and repo.set_etc_otc_by_code(code, value):  # 약마다 바로 커밋 — 멈춰도 채운 데까지 남음
                    found += 1
                else:
                    missed += 1
                if n % 50 == 0:
                    log.info("%d/%d (채움 %d · 못 찾음 %d)", n, len(codes), found, missed)
        log.info("끝: 채움 %d · 못 찾음 %d (못 찾은 약은 다음 실행 때 다시 봄)", found, missed)
    finally:
        session.close()


if __name__ == "__main__":
    main()

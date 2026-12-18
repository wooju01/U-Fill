"""식약처 의약품 낱알식별 정보 전체를 pill_identities 테이블에 받는다 (알약 사진으로 약 찾기).

이 API는 각인·모양·색으로 거르지 못해 전체(약 2만 5천 건)를 받아 둔다. 한 번에 500건, 전체 1~2분 (2026-12-18 실측).
같은 약은 품목일련번호(ITEM_SEQ)로 덮어써서 여러 번 실행해도 겹치지 않는다. 임베딩은 하지 않는다.

실행 (backend 폴더에서, .env에 PILL_ID_API_KEY 필요):
    uv run python -m scripts.ingest_pill_id
    uv run python -m scripts.ingest_pill_id --start-page 30   # 멈춘 쪽부터 이어서
"""

import argparse
import logging

from app.core.config import get_settings
from app.db.database import get_sessionmaker
from app.providers.public_data.pill_id import PillIdApiClient
from app.repositories.pill_identities import SqlPillIdentitiesRepository
from app.services.pill_photo import PAGE_ROWS, refresh_all


def main() -> None:
    parser = argparse.ArgumentParser(description="식약처 낱알식별 정보를 전체로 받는다.")
    parser.add_argument("--start-page", type=int, default=1)
    args = parser.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s")
    # 요청 주소에 인증키가 들어 있어 httpx 요청 로그는 끈다 (2026-12-08 결정)
    logging.getLogger("httpx").setLevel(logging.WARNING)
    settings = get_settings()
    if not settings.pill_id_api_key:
        raise SystemExit("backend/.env에 PILL_ID_API_KEY가 없습니다.")
    client = PillIdApiClient(settings.pill_id_api_url, settings.pill_id_api_key, settings.drug_label_timeout_seconds)
    with get_sessionmaker()() as session:
        refresh_all(client, SqlPillIdentitiesRepository(session), PAGE_ROWS, args.start_page)


if __name__ == "__main__":
    main()

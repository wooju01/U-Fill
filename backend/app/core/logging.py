"""로깅 설정. 요청 ID를 함께 남기기 쉽도록 형식을 통일한다."""

import logging


def setup_logging(level: str) -> None:
    logging.basicConfig(
        level=level.upper(),
        format="%(asctime)s %(levelname)s [%(name)s] %(message)s",
    )

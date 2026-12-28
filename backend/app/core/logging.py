"""로깅 설정. 요청 ID를 함께 남기기 쉽도록 형식을 통일한다."""

import logging


def setup_logging(level: str) -> None:
    logging.basicConfig(
        level=level.upper(),
        format="%(asctime)s %(levelname)s [%(name)s] %(message)s",
    )
    # httpx는 요청 주소 전체를 INFO로 남긴다. 공공데이터 API는 키가 주소(serviceKey)에 들어가므로 경고 이상만 남긴다
    for name in ("httpx", "httpx2"):
        logging.getLogger(name).setLevel(logging.WARNING)

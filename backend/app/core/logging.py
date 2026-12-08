"""로깅 설정. 요청 ID를 함께 남기기 쉽도록 형식을 통일한다."""

import logging


def setup_logging(level: str) -> None:
    logging.basicConfig(
        level=level.upper(),
        format="%(asctime)s %(levelname)s [%(name)s] %(message)s",
    )
    # httpx는 요청 주소 전체를 INFO로 남기는데, 공공데이터 API는 주소에 인증키(serviceKey)가 들어가므로 끈다
    logging.getLogger("httpx").setLevel(logging.WARNING)

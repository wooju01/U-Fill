"""무차별 대입·대량 쓰기 방지용 인메모리 속도 제한. FastAPI·DB에 의존하지 않는다."""

import threading
import time
from collections import deque

from fastapi import Request

from app.core.exceptions import AppError

# 분당 IP당 허용 횟수 (signup·login·logout·import 각각). mock 단계의 단일 프로세스용이며
# 여러 대로 늘리면 Redis 등 공유 저장소로 옮겨야 한다.
# import는 건당 최대 500건을 쓰는 대량 작업이라 한도를 낮게 잡는다.
_LIMITS = {"signup": 30, "login": 30, "logout": 30, "import": 10}
_WINDOW_SECONDS = 60.0

# 키(IP+엔드포인트)별 최근 요청 시각. 테스트에서 덮어쓸 수 있도록 모듈 변수로 둔다.
_ATTEMPTS: dict[str, deque[float]] = {}
_LOCK = threading.Lock()
_MAX_KEYS = 10000


def _allow(key: str, limit: int, now: float) -> bool:
    """윈도우 안 요청이 limit 미만이면 기록하고 True, 넘으면 False."""
    with _LOCK:
        queue = _ATTEMPTS.get(key)
        if queue is None:
            queue = _ATTEMPTS[key] = deque()
        while queue and queue[0] <= now - _WINDOW_SECONDS:
            queue.popleft()
        if len(queue) >= limit:
            return False
        queue.append(now)
        if len(_ATTEMPTS) > _MAX_KEYS:
            # 메모리 폭증 방지: 가장 오래된 키부터 버린다.
            for old_key in list(_ATTEMPTS)[: _MAX_KEYS // 10]:
                del _ATTEMPTS[old_key]
        return True


def reset_for_tests() -> None:
    """테스트 격리용. 속도 제한 기록을 모두 지운다 (테스트끼리 횟수를 합치지 않게)."""
    with _LOCK:
        _ATTEMPTS.clear()


def auth_rate_limit(endpoint: str):
    """인증 라우터에 거는 속도 제한 의존성을 만든다."""

    def _check(request: Request) -> None:
        ip = request.client.host if request.client else "unknown"
        if not _allow(f"{endpoint}:{ip}", _LIMITS[endpoint], time.monotonic()):
            raise AppError("TOO_MANY_REQUESTS", "요청이 너무 많습니다. 잠시 후 다시 시도하세요.", 429)

    return _check

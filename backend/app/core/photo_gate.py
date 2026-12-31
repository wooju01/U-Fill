"""사진 파이프라인 동시 처리 상한 (적응형). Rust `photo_gate.rs`와 같은 동작이다.

배경: 사진 50동시에서 프로세스가 죽었다 (`docs/tech/flood-local-extreme.md` §3).
ASGI 미들웨어(`app/middleware/photo_gate.py`)가 사진 5개 입구
(`/chat/photo`·`/ocr/envelope`·`/ocr/envelope/stream`·`/pills/look`·`/pills/imprint`)를
여기로 보낸다. 의존성(DB 세션)이 돌기 전에 문을 지나야 풀이 안 막힌다.

상한은 고정값이 아니라 적응형이다 (AIMD): 처리 지연이 기준선 근처면 천천히
올리고(+1), 기준선의 2배를 넘거나 오류가 나면 절반으로 내린다. 같은 구간에서
오류가 두 번이면 그 상한은 벽으로 배워 다시 안 올라간다 (풀 고갈 같은 절벽형
한계에서 진동하지 않게). 범위는 `PHOTO_MIN_CONCURRENT`~`PHOTO_MAX_CONCURRENT`
(기본 1~8), 시작은 `PHOTO_INITIAL_CONCURRENT`(기본 4).
`PHOTO_ADAPTIVE=false`면 초기값에 고정된다.
대기 줄 상한(`PHOTO_QUEUE_MAX`, 기본 32)·대기 한도(`PHOTO_QUEUE_TIMEOUT_SECONDS`,
기본 60초)를 넘으면 429 `PHOTO_BUSY`다.

이벤트 루프에서만 쓴다 (asyncio). 스레드에서는 부르지 않는다.
"""

import asyncio
import logging
import time
from dataclasses import dataclass

from app.core.exceptions import AppError

logger = logging.getLogger(__name__)

# Rust와 같은 값 (photo_gate.rs). 바꾸면 양쪽을 같이 바꾼다.
ALPHA_SLOW = 0.05  # 기준선 EWMA 가중 (느림)
ALPHA_FAST = 0.25  # 최근 지연 EWMA 가중 (한 번 튄 표본만으로 안 걸리게)
MIN_SAMPLES = 4  # 조절 한 번에 필요한 최소 표본 수
COOLDOWN_SECONDS = 5.0  # 조절 간격
UP_RATIO = 1.2  # 최근 < 기준선 × UP_RATIO면 +1
DOWN_RATIO = 2.0  # 최근 > 기준선 × DOWN_RATIO면 절반
MIN_BASELINE_MS = 1.0  # 비교 기준선 하한

PHOTO_BUSY_CODE = "PHOTO_BUSY"
PHOTO_BUSY_MESSAGE = "지금 사진 분석이 몰려 있어요. 잠시 후 다시 시도하세요."

# 사진 1건이 동시에 쥐는 DB 커넥션 수. 요청당 세션 8개 중 checkout하는 7개:
# 인증 users·sessions 2개 + history + drugs + ocr_jobs + consents + forms.
# 조회 저장용 lookup 세션(8번째)은 모르는 약을 저장할 때만 checkout이라 뺐다.
# 그 경우는 적응형이 흡수한다. C25→C100 측정에서 2 와이드에 수렴한 것과 일치
# (풀 15 ÷ 7 = 2). 체인이 바뀌면 `test_photo_chain_opens_eight_sessions`이 깨진다.
SESSIONS_PER_PHOTO = 7


def photo_busy() -> AppError:
    """사진 분석이 밀려 지금은 못 받음 (429)."""
    return AppError(PHOTO_BUSY_CODE, PHOTO_BUSY_MESSAGE, 429)


@dataclass
class PhotoGateConfig:
    """문 설정. `from_settings`가 환경 변수에서 읽는다."""

    initial: int = 4
    min_limit: int = 1
    max_limit: int = 8
    queue_max: int = 32
    wait_timeout: float = 60.0
    adaptive: bool = True

    @classmethod
    def from_settings(cls, settings) -> "PhotoGateConfig":
        """어긋난 값은 평탄화한다 (최소 1, 최소≤시작≤최대).

        시작 상한을 직접 적지 않았으면 풀 크기 ÷ 사진당 세션 수로 계산한다.
        첫 폭주부터 수렴 상태로 시작하게 (초기값 4로 출발했다가 풀에 막혀
        500을 내던 일을 막는다).
        """
        min_limit = max(1, settings.photo_min_concurrent)
        max_limit = max(min_limit, settings.photo_max_concurrent)
        pool = settings.db_pool_size + settings.db_max_overflow
        computed = max(1, pool // SESSIONS_PER_PHOTO)
        if settings.photo_initial_concurrent is None:
            # 계산 모드: 풀 용량이 벽이라 위로 탐침해 봤자 500만 난다.
            # 상한도 계산값으로 묶는다 (풀을 키우면 같이 올라간다).
            max_limit = min(max_limit, max(computed, min_limit))
            initial = min(max(computed, min_limit), max_limit)
            logger.info(
                "사진 초기 상한 계산: 풀 %d ÷ 사진당 세션 %d = %d (상한도 %d로 묶음)",
                pool, SESSIONS_PER_PHOTO, computed, max_limit,
            )
        else:
            initial = min(max(settings.photo_initial_concurrent, min_limit), max_limit)
            logger.info(
                "사진 초기 상한 직접 지정: %d (계산값 %d 무시, 풀 %d)",
                initial, computed, pool,
            )
        return cls(
            initial=initial,
            min_limit=min_limit,
            max_limit=max_limit,
            queue_max=settings.photo_queue_max,
            wait_timeout=settings.photo_queue_timeout_seconds,
            adaptive=settings.photo_adaptive,
        )


class AsyncPhotoPermit:
    """잡은 자리. `complete`로 응답 상태에 따라 표본을 남기고 놓는다."""

    def __init__(self, gate: "PhotoGate") -> None:
        self._gate = gate
        self._start = time.perf_counter()
        self._done = False

    async def complete(self, status: int) -> None:
        """응답이 끝났다. 2xx는 성공 표본, 5xx는 오류, 4xx는 표본 없이 놓는다."""
        if self._done:
            return
        self._done = True
        elapsed_ms = (time.perf_counter() - self._start) * 1000.0
        if status >= 500:
            await self._gate._finish(elapsed_ms, True)
        elif status >= 400:
            await self._gate._release_only()
        else:
            await self._gate._finish(elapsed_ms, False)

    async def abort(self) -> None:
        """응답을 못 끝냈다(예외·연결 끊김). 오류로 친다."""
        if self._done:
            return
        self._done = True
        elapsed_ms = (time.perf_counter() - self._start) * 1000.0
        await self._gate._finish(elapsed_ms, True)


class _Hold:
    """`async with gate.hold():`로 쓰고 놓는다 (테스트·향후용)."""

    def __init__(self, gate: "PhotoGate") -> None:
        self._gate = gate
        self._permit: AsyncPhotoPermit | None = None

    async def __aenter__(self) -> AsyncPhotoPermit:
        self._permit = await self._gate.enter()
        return self._permit

    async def __aexit__(self, exc_type, _exc, _tb) -> None:
        assert self._permit is not None
        if exc_type is None:
            await self._permit.complete(200)
        else:
            await self._permit.abort()


class PhotoGate:
    """사진 동시 처리 문. 같은 이벤트 루프 안에서만 쓴다."""

    def __init__(self, config: PhotoGateConfig | None = None) -> None:
        self._config = config or PhotoGateConfig()
        self._cond = asyncio.Condition()
        self._limit = max(1, self._config.initial)
        self._running = 0
        self._inflight = 0
        self._baseline_ms = 0.0
        self._recent_ms = 0.0
        self._seeded = False
        self._events = 0
        self._since_adjust = 0
        self._errors_since_adjust = 0
        self._failed_at: float = float("inf")
        self._last_adjust: float | None = None

    async def enter(self) -> AsyncPhotoPermit:
        """빈 자리 하나를 잡는다. 줄이 꽉 찼거나 오래 기다리면 429다."""
        async with self._cond:
            cap = self._limit + self._config.queue_max
            if self._inflight >= cap:
                raise photo_busy()
            self._inflight += 1
            try:
                async with asyncio.timeout(self._config.wait_timeout):
                    while self._running >= self._limit:
                        await self._cond.wait()
            except TimeoutError:
                self._inflight -= 1
                self._cond.notify_all()
                raise photo_busy()
            self._running += 1
            return AsyncPhotoPermit(self)

    def hold(self) -> _Hold:
        """`async with gate.hold():`로 쓰고 놓고 한다."""
        return _Hold(self)

    async def _finish(self, elapsed_ms: float, is_error: bool) -> None:
        async with self._cond:
            self._record(elapsed_ms, is_error)
            self._running -= 1
            self._inflight -= 1
            self._cond.notify_all()

    async def _release_only(self) -> None:
        async with self._cond:
            self._running -= 1
            self._inflight -= 1
            self._cond.notify_all()

    def _record(self, elapsed_ms: float, is_error: bool) -> None:
        """지연 표본을 남기고 필요하면 상한을 바꾼다. `self._cond`를 쥐고 부른다.
        오류는 기준선(EWMA)에 넣지 않지만 셈에는 넣어, 오류만 몰려도 내린다."""
        if not is_error:
            if not self._seeded:
                self._baseline_ms = elapsed_ms
                self._recent_ms = elapsed_ms
                self._seeded = True
            else:
                self._baseline_ms += ALPHA_SLOW * (elapsed_ms - self._baseline_ms)
                self._recent_ms += ALPHA_FAST * (elapsed_ms - self._recent_ms)
        self._events += 1
        self._since_adjust += 1
        if is_error:
            self._errors_since_adjust += 1
        self._maybe_adjust(is_error)

    def _maybe_adjust(self, is_error: bool) -> None:
        """조건이 차면 상한을 바꾼다. `self._cond`를 쥐고 부른다."""
        if not self._config.adaptive:
            return
        if self._events < MIN_SAMPLES or self._since_adjust < MIN_SAMPLES:
            return
        now = time.monotonic()
        if self._last_adjust is not None and now - self._last_adjust < COOLDOWN_SECONDS:
            return
        base = max(self._baseline_ms, MIN_BASELINE_MS)
        target = self._limit
        if is_error:
            # 같은 구간에서 오류가 두 번이면 이 상한은 벽이다. 다시 안 올라간다.
            if self._errors_since_adjust >= 2:
                self._failed_at = min(self._failed_at, target)
            nxt = max(target // 2, self._config.min_limit)
            why = "오류"
        elif self._recent_ms > base * DOWN_RATIO:
            nxt = max(target // 2, self._config.min_limit)
            why = "지연 급증"
        elif self._recent_ms < base * UP_RATIO:
            # 배운 상한 밑으로만 올린다.
            up_cap = min(self._config.max_limit, max(self._failed_at - 1, 1))
            nxt = min(target + 1, up_cap)
            why = "지연 안정"
        else:
            return
        if nxt == target:
            return
        self._since_adjust = 0
        self._errors_since_adjust = 0
        self._last_adjust = now
        self._limit = nxt
        logger.info(
            "사진 동시 상한 변경 %d→%d (근거: %s, 기준선 %.0fms, 최근 %.0fms, 오류 %s)",
            target,
            nxt,
            why,
            base,
            self._recent_ms,
            is_error,
        )

    @property
    def current_limit(self) -> int:
        """지금 상한 (관측·테스트용)."""
        return self._limit

    @property
    def inflight(self) -> int:
        """문 안에 있는 수, 실행 중 + 대기 중 (관측·테스트용)."""
        return self._inflight

    @property
    def available(self) -> int:
        """지금 빈 자리 수 (관측·테스트용)."""
        return max(0, self._limit - self._running)


_gate: PhotoGate | None = None


def get_photo_gate() -> PhotoGate:
    """프로세스 전역 문. 설정에서 처음 한 번 만든다. 이벤트 루프에서만 부른다."""
    global _gate
    if _gate is None:
        from app.core.config import get_settings

        _gate = PhotoGate(PhotoGateConfig.from_settings(get_settings()))
    assert _gate is not None
    return _gate


def reset_photo_gate(config: PhotoGateConfig | None = None) -> PhotoGate:
    """문을 새 것으로 바꾼다 (테스트 격리용)."""
    global _gate
    _gate = PhotoGate(config or PhotoGateConfig())
    return _gate

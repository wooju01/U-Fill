"""사진 동시 상한 (적응형, 미들웨어). Rust `photo_gate.rs` 테스트와 같은 경우를 둔다.

게이트는 이벤트 루프에서만 돈다. 비동기 검사는 `asyncio.run`으로 루프 하나에
몰아넣는다 (루프를 섞으면 `asyncio.Condition`이 깨진다).
"""

import asyncio
import threading
import time

import pytest

from app.core.config import Settings
from app.core.exceptions import AppError
from app.core.photo_gate import (
    SESSIONS_PER_PHOTO,
    PhotoGate,
    PhotoGateConfig,
    get_photo_gate,
    reset_photo_gate,
)
from app.dependencies import consents_repo_dep
from app.main import app
from app.repositories.consents import InMemoryConsentFormsRepository, InMemoryConsentsRepository
from app.services.consents import HEALTH_INFO_KEY
from tests.conftest import assert_error, assert_ok


def fixed(initial=1, queue_max=8, wait_timeout=60.0):
    return PhotoGate(
        PhotoGateConfig(
            initial=initial, min_limit=1, max_limit=initial,
            queue_max=queue_max, wait_timeout=wait_timeout, adaptive=False,
        )
    )


def adaptive(initial=2, min_limit=1, max_limit=8):
    return PhotoGate(
        PhotoGateConfig(
            initial=initial, min_limit=min_limit, max_limit=max_limit,
            queue_max=32, wait_timeout=60.0, adaptive=True,
        )
    )


def feed(gate, ms, is_error=False):
    """표본을 직접 넣는다. 시간 재기를 타지 않아 확정적이다."""
    gate._record(ms, is_error)


async def wait_for(pred, timeout=5.0):
    start = time.monotonic()
    while not pred():
        assert time.monotonic() - start < timeout, "조건이 안 찼다"
        await asyncio.sleep(0.001)


def test_takes_and_returns_permit():
    async def main():
        gate = fixed(1)
        assert gate.available == 1
        async with gate.hold():
            assert gate.available == 0
            assert gate.inflight == 1
        assert gate.available == 1
        assert gate.inflight == 0

    asyncio.run(main())


def test_queue_full_rejects_at_once():
    """실행 1 + 대기 1까지만 받고, 그 다음은 기다리지 않고 429다."""

    async def main():
        gate = fixed(1, queue_max=1)
        first = await gate.enter()

        async def second():
            await gate.enter()

        task = asyncio.create_task(second())
        await wait_for(lambda: gate.inflight == 2)
        start = time.monotonic()
        with pytest.raises(AppError) as exc:
            await gate.enter()
        assert time.monotonic() - start < 5.0, "기다리지 않고 돌아온다"
        assert exc.value.status == 429
        assert exc.value.code == "PHOTO_BUSY"
        assert exc.value.message
        assert gate.inflight == 2, "거절된 셋째는 세지 않는다"
        await first.complete(200)
        await asyncio.wait_for(task, 5)

    asyncio.run(main())


def test_wait_timeout_rejects():
    async def main():
        gate = fixed(1, wait_timeout=0.02)
        first = await gate.enter()
        start = time.monotonic()
        with pytest.raises(AppError) as exc:
            await gate.enter()
        assert exc.value.status == 429
        assert time.monotonic() - start < 5.0, "한도 안에 돌아온다"
        assert gate.inflight == 1, "시간 다 된 건 빠진다"
        await first.complete(200)

    asyncio.run(main())


def test_permit_returns_on_exception():
    async def main():
        gate = fixed(1)
        with pytest.raises(RuntimeError):
            async with gate.hold():
                raise RuntimeError("분석 실패 흉내")
        assert gate.available == 1, "예외에도 자리가 돌아온다"
        assert gate.inflight == 0

    asyncio.run(main())


def test_rises_slowly_on_stable_latency():
    gate = adaptive(2, 1, 8)
    for _ in range(4):
        feed(gate, 100.0)
    assert gate.current_limit == 3, "안정 지연에 +1"
    assert gate.available == 3, "자릿수도 함께 는다"


def test_single_sample_does_not_move():
    gate = adaptive(4, 1, 8)
    for _ in range(3):
        feed(gate, 100.0)
    assert gate.current_limit == 4, "최소 표본 전에는 그대로"
    feed(gate, 100.0)
    assert gate.current_limit == 5, "최소 표본이 차면 오른다"


def test_halves_on_latency_spike():
    gate = adaptive(4, 1, 8)
    for _ in range(8):
        feed(gate, 100.0)
    grown = gate.current_limit
    assert grown > 4, "기준선이 잡히고 오른다"
    gate._last_adjust = None  # 쿨다운 해제 (테스트 전용)
    gate._since_adjust = 4
    for _ in range(4):
        feed(gate, 500.0)
    assert gate.current_limit < grown, "기준선 2배 초과에 절반으로 내린다"


def test_halves_on_error():
    gate = adaptive(4, 1, 8)
    for _ in range(4):
        feed(gate, 100.0)
    assert gate.current_limit == 5
    gate._last_adjust = None
    gate._since_adjust = 4
    feed(gate, 0.0, is_error=True)
    assert gate.current_limit == 2, "오류에 절반으로 내린다"


def test_errors_learn_ceiling():
    # 같은 구간 오류 두 번이면 그 상한은 벽이다. 밑으로만 다시 올린다.
    gate = adaptive(4, 1, 8)
    for _ in range(4):
        feed(gate, 0.0, is_error=True)
    assert gate.current_limit == 2, "오류에 절반으로 내린다"
    for _ in range(3):
        gate._last_adjust = None
        gate._since_adjust = 4
        for _ in range(4):
            feed(gate, 100.0)
    assert gate.current_limit == 3, "배운 벽(4) 밑으로만 올린다"


def test_single_error_learns_no_ceiling():
    # 오류 한 번은 내리기만 하고 벽으로 안 배운다. 다시 위로 회복된다.
    gate = adaptive(4, 1, 8)
    for _ in range(4):
        feed(gate, 100.0)
    assert gate.current_limit == 5
    gate._last_adjust = None
    gate._since_adjust = 4
    feed(gate, 0.0, is_error=True)
    assert gate.current_limit == 2
    for _ in range(3):
        gate._last_adjust = None
        gate._since_adjust = 4
        for _ in range(4):
            feed(gate, 100.0)
    assert gate.current_limit == 5, "벽을 안 배웠으니 원래대로 올린다"


def test_errors_alone_can_halve():
    # 성공 없이 오류만 몰려도 최소 표본이 차면 내린다.
    gate = adaptive(4, 1, 8)
    for _ in range(3):
        feed(gate, 0.0, is_error=True)
    assert gate.current_limit == 4, "최소 표본 전에는 그대로"
    feed(gate, 0.0, is_error=True)
    assert gate.current_limit == 2, "오류 4개에 절반으로 내린다"


def test_stays_within_range():
    gate = adaptive(4, 1, 8)
    for _ in range(40):
        gate._last_adjust = None
        gate._since_adjust = 4
        feed(gate, 100.0)
    assert gate.current_limit == 8, "최대를 넘지 않는다"
    for _ in range(40):
        gate._last_adjust = None
        gate._since_adjust = 4
        feed(gate, 0.0, is_error=True)
    assert gate.current_limit == 1, "최소 밑으로 안 내려간다"


def test_fixed_mode_does_not_move():
    gate = fixed(4, queue_max=32)
    for _ in range(20):
        feed(gate, 100.0)
    feed(gate, 0.0, is_error=True)
    for _ in range(20):
        feed(gate, 10_000.0)
    assert gate.current_limit == 4, "고정 모드에서는 안 움직인다"


def test_cooldown_suppresses_rapid_adjusts():
    gate = adaptive(2, 1, 8)
    for _ in range(4):
        feed(gate, 100.0)
    assert gate.current_limit == 3
    for _ in range(4):
        feed(gate, 100.0)
    assert gate.current_limit == 3, "쿨다운 안에는 그대로"


# ─── 배선: 미들웨어가 사진 입구를 문으로 보낸다 ───

IMAGE = {"image": ("envelope.jpg", b"fake-image", "image/jpeg")}
FRONT = {"front": ("front.jpg", b"fake-image", "image/jpeg")}


@pytest.fixture
def consents(client):
    repo = InMemoryConsentsRepository()
    app.dependency_overrides[consents_repo_dep] = lambda: repo
    yield repo
    app.dependency_overrides.pop(consents_repo_dep, None)


@pytest.fixture
def agreed(client, auth_headers, consents):
    version = InMemoryConsentFormsRepository().get(HEALTH_INFO_KEY).version
    assert_ok(client.post(f"/api/v1/consents/{HEALTH_INFO_KEY}", json={"version": version}, headers=auth_headers))
    return auth_headers


@pytest.fixture
def tiny_gate():
    """자리 1개·대기 0개인 전역 문. 끝나면 기본값으로 되돌린다."""
    reset_photo_gate(PhotoGateConfig(initial=1, min_limit=1, max_limit=1, queue_max=0, adaptive=False))
    yield get_photo_gate()
    reset_photo_gate()


def test_all_photo_entries_share_one_gate(client, agreed, auth_headers, tiny_gate, monkeypatch):
    """자리를 쥐면 사진 5종이 전부 429 `PHOTO_BUSY`다."""
    import app.services.ocr as envelope_service

    entered = threading.Event()
    original = envelope_service.analyze_envelope

    def slow(*args, **kwargs):
        entered.set()
        time.sleep(5)
        return original(*args, **kwargs)

    monkeypatch.setattr(envelope_service, "analyze_envelope", slow)
    holder = threading.Thread(
        target=lambda: client.post("/api/v1/chat/photo", files=IMAGE, headers=agreed)
    )
    holder.start()
    assert entered.wait(10), "잡는 요청이 분석에 들어갔다"
    # 문 안에 들었는지 센다 (잠자기 맞추기 없이 확정적으로).
    start = time.monotonic()
    while tiny_gate.inflight < 1:
        assert time.monotonic() - start < 10, "문이 잡혔다"
        time.sleep(0.005)
    try:
        calls = [
            ("/api/v1/chat/photo", IMAGE, agreed),
            ("/api/v1/ocr/envelope", IMAGE, agreed),
            ("/api/v1/ocr/envelope/stream", IMAGE, agreed),
            ("/api/v1/pills/look", FRONT, auth_headers),
            ("/api/v1/pills/imprint", FRONT, auth_headers),
        ]
        for uri, files, headers in calls:
            res = client.post(uri, files=files, headers=headers)
            assert_error(res, 429, "PHOTO_BUSY")
    finally:
        holder.join(timeout=15)


def test_released_permit_serves_again(client, agreed, tiny_gate):
    """느린 요청이 끝나면(자리 반납) 사진 요청이 다시 200이다."""
    import app.services.ocr as envelope_service

    entered = threading.Event()
    original = envelope_service.analyze_envelope

    def slow(*args, **kwargs):
        entered.set()
        time.sleep(2)
        return original(*args, **kwargs)

    envelope_service.analyze_envelope = slow
    try:
        holder = threading.Thread(
            target=lambda: client.post("/api/v1/chat/photo", files=IMAGE, headers=agreed)
        )
        holder.start()
        assert entered.wait(10)
        start = time.monotonic()
        while tiny_gate.inflight < 1:
            assert time.monotonic() - start < 10
            time.sleep(0.005)
        assert_error(
            client.post("/api/v1/chat/photo", files=IMAGE, headers=agreed), 429, "PHOTO_BUSY"
        )
        holder.join(timeout=15)
    finally:
        envelope_service.analyze_envelope = original
    start = time.monotonic()
    while tiny_gate.inflight > 0:
        assert time.monotonic() - start < 10, "자리가 돌아온다"
        time.sleep(0.005)
    body = assert_ok(client.post("/api/v1/chat/photo", files=IMAGE, headers=agreed))
    assert "drugs" in body, "채팅 사진 응답 모양"


# ─── 시작 상한 계산 ───

def base_settings(**kwargs):
    args = {"database_url": "postgresql://x", "llm_base_url": "http://x", "embedding_dim": 8}
    args.update(kwargs)
    return Settings(**args)


def test_initial_computed_from_pool():
    # 풀 15 ÷ 사진당 7 = 2. 측정에서 수렴한 값과 같다.
    cfg = PhotoGateConfig.from_settings(base_settings())
    assert cfg.initial == 2
    assert cfg.max_limit == 2, "계산 모드에서는 상한도 계산값으로 묶는다"


def test_computed_cap_follows_pool():
    # 풀을 키우면 상한도 같이 올라간다 (최대 8).
    cfg = PhotoGateConfig.from_settings(base_settings(db_pool_size=50, db_max_overflow=50))
    assert cfg.max_limit == 8, "100 ÷ 7 = 14 → 8로 자른다"
    cfg = PhotoGateConfig.from_settings(base_settings(db_pool_size=5, db_max_overflow=0))
    assert cfg.max_limit == 1, "5 ÷ 7 = 0 → 1"


def test_explicit_initial_keeps_range():
    # 직접 지정하면 범위는 그대로 둔다 (책임은 지정한 사람).
    cfg = PhotoGateConfig.from_settings(base_settings(photo_initial_concurrent=6))
    assert cfg.initial == 6
    assert cfg.max_limit == 8


def test_initial_stays_in_range():
    # 풀이 커도 최대 8, 작아도 최소 1이다.
    cfg = PhotoGateConfig.from_settings(base_settings(db_pool_size=50, db_max_overflow=50))
    assert cfg.initial == 8, "100 ÷ 7 = 14 → 8로 자른다"
    cfg = PhotoGateConfig.from_settings(base_settings(db_pool_size=5, db_max_overflow=0))
    assert cfg.initial == 1, "5 ÷ 7 = 0 → 1로 올린다"


def test_photo_chain_opens_eight_sessions(monkeypatch):
    """사진 경로 의존성이 여는 세션을 코드로 센다. 8개 중 checkout은 7개다.

    체인(users·sessions·history·drugs·jobs·consents·forms·lookup)이 바뀌면
    여기서 깨진다. 깨지면 SESSIONS_PER_PHOTO 근거를 다시 세어야 한다.
    """
    from unittest.mock import MagicMock

    import app.dependencies as deps
    from fastapi import BackgroundTasks

    created = []

    def fake_maker():
        session = MagicMock()
        created.append(session)
        return session

    monkeypatch.setattr(deps, "get_sessionmaker", lambda: fake_maker)
    settings = base_settings(
        use_mock_db=False,
        mock_drug_db=False,
        e_drug_api_url="http://fake",
        data_go_kr_api_key="fake",
    )
    gens = [
        deps.users_repo_dep(settings),
        deps.sessions_repo_dep(settings),
        deps.chat_history_repo_dep(settings),
        deps.drugs_repo_dep(settings),
        deps.ocr_jobs_repo_dep(settings),
        deps.consents_repo_dep(settings),
        deps.consent_forms_repo_dep(settings),
        deps.envelope_lookup_dep(BackgroundTasks(), settings),
    ]
    try:
        repos = [next(g) for g in gens]  # 요청처럼 전부 열어 둔다
        assert len(repos) == 8
        assert len(created) == 8, "사진 경로가 여는 세션 수"
        assert SESSIONS_PER_PHOTO == 7, "그 중 lookup 1개는 게으름이라 뺀다"
    finally:
        for g in gens:
            g.close()


def test_engine_uses_pool_settings(monkeypatch):
    """엔진이 풀 설정을 그대로 쓴다 (기본 5+10이면 전과 같다)."""
    from unittest.mock import MagicMock

    import app.db.database as db

    calls = {}
    monkeypatch.setattr(
        db, "create_engine", lambda *args, **kwargs: (calls.update(kwargs), MagicMock())[1]
    )
    monkeypatch.setattr(
        db, "get_settings", lambda: base_settings(db_pool_size=3, db_max_overflow=4)
    )
    db.get_engine.cache_clear()
    try:
        db.get_engine()
    finally:
        db.get_engine.cache_clear()
    assert calls["pool_size"] == 3
    assert calls["max_overflow"] == 4

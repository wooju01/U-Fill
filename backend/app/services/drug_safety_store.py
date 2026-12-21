"""복용 주의 자료를 DB에 남기고, 없는 것은 뒤에서 받는다 (식약처 응답이 1초~1분이라 화면을 기다리게 하지 않는다).

- 저장된 것은 바로 돌려준다. 30일이 지났으면 그대로 돌려주면서 뒤에서 새로 받는다.
- 없으면 받기를 맡기고 LookupPending을 낸다. 받는 중에 또 물어도 두 번 부르지 않는다.
- 실패하면 줄 맨 뒤에서 다시 시도하고, 끝내 안 되면 실패로 기억해 forget_failures() 전까지 오류를 낸다.
- 제품을 찾으면 그 약의 병용금기·효능군도 이어서 받는다.
"""

import logging
import queue
import threading
import time
from collections.abc import Callable
from datetime import UTC, datetime, timedelta
from typing import Any

from pydantic import TypeAdapter

from app.core.exceptions import AppError
from app.providers.drug_safety.base import DrugFact, DrugSafetyProvider, LookupPending
from app.repositories.drug_safety import DrugSafetyLookups
from app.rules.intake_limits import Limit

logger = logging.getLogger(__name__)

FRESH = timedelta(days=30)
NOT_FOUND_SECONDS = 86400
MAX_TRIES = 4
_WORKERS = 4

# 자료를 읽는 방식(parse_…)을 고치면 숫자를 올린다 — 예전 방식으로 저장한 것을 쓰지 않게
FACT, LIMITS, TABOOS, EFFICACY = "fact_v1", "limits_v1", "taboos_v1", "efficacy_v1"
_TYPES: dict[str, TypeAdapter] = {
    FACT: TypeAdapter(DrugFact),
    LIMITS: TypeAdapter(list[Limit]),
    TABOOS: TypeAdapter(list[dict]),
    EFFICACY: TypeAdapter(list[str]),
}
_Key = tuple[str, str]


class StoredDrugSafety:
    def __init__(self, inner: DrugSafetyProvider, store: DrugSafetyLookups, workers: int = _WORKERS) -> None:
        self._inner, self._store, self._workers = inner, store, workers
        self._queue: queue.Queue[tuple[_Key, Callable[[], Any], int]] = queue.Queue()
        self._lock = threading.Lock()
        self._working: set[_Key] = set()
        self._failed: set[_Key] = set()
        # 없는 약은 사용자가 적은 글자일 수 있어 DB에 남기지 않고 메모리에만 하루 기억한다
        self._not_found: dict[_Key, float] = {}
        self._started = False

    # ---------- 자료 ----------

    def find(self, insurance_code: str, item_code: str, name: str) -> DrugFact | None:
        key = "|".join((insurance_code, item_code, name))[:500]
        return self._read(FACT, key, lambda: self._inner.find(insurance_code, item_code, name))

    def limits(self) -> list[Limit]:
        return self._read(LIMITS, "", self._inner.limits)

    def combo_taboos(self, item_code: str) -> list[dict]:
        return self._read(TABOOS, item_code, lambda: self._inner.combo_taboos(item_code))

    def efficacy_groups(self, item_code: str) -> list[str]:
        return self._read(EFFICACY, item_code, lambda: self._inner.efficacy_groups(item_code))

    def forget_failures(self) -> None:
        with self._lock:
            self._failed.clear()

    # ---------- 저장된 것 읽기 ----------

    def _read(self, kind: str, key: str, fetch: Callable[[], Any]) -> Any:
        job = (kind, key)
        saved = self._store.get(kind, key)
        if saved is not None:
            value, fetched_at = saved
            if datetime.now(UTC) - fetched_at > FRESH:
                self._order(job, fetch)
            return _TYPES[kind].validate_python(value)
        missed = self._not_found.get(job)
        if missed is not None and time.monotonic() - missed < NOT_FOUND_SECONDS:
            return None
        if not self._order(job, fetch):
            raise AppError("PUBLIC_API_ERROR", "식약처 조회 실패", 502)
        raise LookupPending

    # ---------- 뒤에서 받기 ----------

    def _order(self, job: _Key, fetch: Callable[[], Any]) -> bool:
        """받기를 맡긴다. 이미 여러 번 실패한 것이면 맡기지 않고 False."""
        with self._lock:
            if job in self._failed:
                return False
            if job in self._working:
                return True
            self._working.add(job)
            if not self._started:
                self._started = True
                for _ in range(self._workers):  # 데몬 스레드: 백엔드를 끌 때 식약처 응답을 기다리지 않게
                    threading.Thread(target=self._work, name="drug-safety", daemon=True).start()
        self._queue.put((job, fetch, 1))
        return True

    def _work(self) -> None:
        while True:
            job, fetch, tries = self._queue.get()
            try:
                value = fetch()
                self._keep(job, value)
            except Exception as e:  # 약 이름은 건강정보라 로그에 남기지 않는다
                logger.warning("복용 주의 자료(%s) 받기 실패 %d/%d: %s", job[0], tries, MAX_TRIES, type(e).__name__)
                if tries < MAX_TRIES:
                    self._queue.put((job, fetch, tries + 1))
                    continue
                with self._lock:
                    self._failed.add(job)
                    self._working.discard(job)
                continue
            if isinstance(value, DrugFact) and value.item_code:
                self._follow(value.item_code)
            with self._lock:
                self._working.discard(job)

    def _keep(self, job: _Key, value: Any) -> None:
        if value is None:
            self._not_found[job] = time.monotonic()
        else:
            self._store.save(*job, _TYPES[job[0]].dump_python(value, mode="json"))

    def _follow(self, item_code: str) -> None:
        for read in (self.combo_taboos, self.efficacy_groups):
            try:
                read(item_code)
            except AppError:
                pass  # 예전에 실패한 것 — 화면에서 다시 확인할 때 받는다
            except LookupPending:
                pass
            except Exception:
                logger.warning("복용 주의 자료를 이어 받지 못함", exc_info=True)

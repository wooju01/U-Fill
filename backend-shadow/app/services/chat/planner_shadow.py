"""초소형 플래너 섀도 모드 (0~1단계): 기존 결정 뒤에 병행 호출해 일치율만 잰다.

- 플래너 결과는 버린다. 도구 실행·답변 생성·chat_guard 경로는 기존 결정만 쓴다.
- 플래너 호출 실패·타임아웃·형식 오류는 사용자 응답에 영향을 주지 않게 삼키고 카운터+로그로만 남긴다. 재시도는 하지 않는다.
- 섀도 호출은 데몬 스레드로 돌려 응답 지연을 만들지 않고, 프로세스 종료 때 매달리지 않는다.
- 개인정보 금지: 사용자 질문 원문·약 이름·복약 기록은 로그에 남기지 않는다 (query는 해시·일치 플래그만).
"""

import hashlib
import hmac
import json
import logging
import queue
import secrets
import threading
import time
from collections.abc import Generator
from pathlib import Path
from typing import Any

from app.providers.llm.base import ChatTurn, LLMProvider
from app.providers.web_search.text import clean_query
from app.services.chat.plan import (
    _PLAN_SCHEMA,
    _QUERY_LIMIT,
    _build_system,
    _plan_json,
    _stream_plan_call,
    decide,
)
from app.services.chat_tools import ANSWER, NO_TOOL, TOOLS

logger = logging.getLogger(__name__)

# 모델 교체(swap) 횟수를 셀 수 있는 기존 신호: 없음.
# 모델 선택은 요청마다 chat_model_parts()로 갈릴 뿐 카운터가 없어 로그에는 None을 둔다 (지표를 지어내지 않음).
MODEL_SWAP_SIGNAL = None

# 운영 배선에서 쓸 기본 로그 경로 (측정 백엔드 cwd=backend 기준). 새 설정 로딩 방식은 두지 않는다.
DEFAULT_LOG_PATH = Path("logs/planner_shadow.jsonl")

# query 해시용 프로세스 임시 키. 무염 sha256은 약 이름 사전으로 역추적 가능하므로 HMAC을 쓴다.
# 프로세스마다 새로 뽑아 재시작하면 이전 로그의 해시와 견줄 수 없다 — 견줌은 일치 플래그로 한다.
_HMAC_KEY = secrets.token_bytes(32)

_COUNTS: dict[str, int] = {}
_COUNTS_LOCK = threading.Lock()


def _bump(key: str) -> None:
    """실패·성공 카운터 (스레드 안전). 사용자 응답에는 쓰지 않는다."""
    with _COUNTS_LOCK:
        _COUNTS[key] = _COUNTS.get(key, 0) + 1


def get_counts() -> dict[str, int]:
    """누적 카운터를 돌려준다 (리포트·테스트용)."""
    with _COUNTS_LOCK:
        return dict(_COUNTS)


def reset_counts() -> None:
    """카운터를 비운다 (테스트용)."""
    with _COUNTS_LOCK:
        _COUNTS.clear()


def _short_hash(text: str) -> str:
    """query 문자열 대신 기록하는 HMAC (원문 복원 불가, 같은 프로세스 안에서 일치 비교용)."""
    return hmac.new(_HMAC_KEY, text.encode("utf-8"), hashlib.sha256).hexdigest()[:16]


def _classify_error(exc: BaseException) -> str:
    """플래너 오류 종류 (개인정보 없이 종류만)."""
    name = type(exc).__name__.lower()
    msg = str(exc)[:200].lower()
    if "timeout" in name or "timed out" in msg or "timeout" in msg:
        return "timeout"
    if "connect" in name or "connect" in msg:
        return "connection"
    return "unknown"


def _normalize_query(raw: Any) -> str:
    return clean_query(str(raw or ""))[:_QUERY_LIMIT]


def run_planner_once(
    planner_llm: LLMProvider,
    system: str,
    turns: list[ChatTurn],
    timeout_seconds: float = 15.0,
) -> tuple[str | None, str | None, float, str | None]:
    """플래너를 한 번 부른다 (think 예산 0, 재시도 없음). (행동, 검색어, 지연ms, 오류종류).

    형식 오류(깨진 JSON·허용 밖 action)도 오류 종류 "format"으로 돌려준다.
    타임아웃은 데몬 작업 스레드 + 큐 대기로 강제한다 (호출 스레드는 막지 않음).
    """
    out: queue.Queue = queue.Queue(maxsize=1)
    t0 = time.perf_counter()

    def _work() -> None:
        try:
            raw = "".join(_stream_plan_call(planner_llm, system, turns, _PLAN_SCHEMA, think=False))
        except BaseException as exc:  # noqa: BLE001 - 섀도는 어떤 오류도 삼킨다
            out.put(("error", exc))
            return
        out.put(("ok", raw))

    worker = threading.Thread(target=_work, daemon=True)
    worker.start()
    try:
        kind, payload = out.get(timeout=timeout_seconds)
    except queue.Empty:
        return None, None, (time.perf_counter() - t0) * 1000.0, "timeout"
    latency_ms = (time.perf_counter() - t0) * 1000.0
    if kind == "error":
        return None, None, latency_ms, _classify_error(payload)
    decision = _plan_json(payload)
    action = decision.get("action")
    if action not in TOOLS and action not in (ANSWER, NO_TOOL):
        return None, None, latency_ms, "format"
    return str(action), _normalize_query(decision.get("query")), latency_ms, None


def _append_log(log_path: str | Path, record: dict) -> None:
    try:
        path = Path(log_path)
        if path.parent != Path(".") and str(path.parent):
            path.parent.mkdir(parents=True, exist_ok=True)
        with open(path, "a", encoding="utf-8") as f:
            f.write(json.dumps(record, ensure_ascii=False) + "\n")
    except OSError:
        logger.exception("섀도 로그 기록 실패 (응답에는 영향 없음)")


def fire_shadow(
    planner_llm: LLMProvider,
    prompts: Any,
    turns: list[ChatTurn],
    done: list,
    hints: list[str],
    default_query: str,
    main_action: str,
    main_query: str,
    plan_latency_ms: float,
    log_path: str | Path | None,
    timeout_seconds: float = 15.0,
    join_timeout: float | None = None,
) -> threading.Thread | None:
    """기존 결정 확정 뒤 플래너를 데몬 스레드로 병행 호출한다. 결과는 버리고 로그·카운터만 남긴다.

    join_timeout을 주면 테스트가 로그 기록까지 기다릴 수 있다 (실전에서는 None으로 논블로킹).
    """
    if planner_llm is None:
        return None
    system = _build_system(prompts, done, hints)
    main_norm = _normalize_query(main_query)

    def _run() -> None:
        action, query, latency_ms, error = run_planner_once(planner_llm, system, turns, timeout_seconds)
        _bump("planner_error:" + error if error else "planner_ok")
        if log_path is None:
            return
        record = {
            "main_action": main_action,
            "planner_action": action,
            "action_match": action == main_action if action else False,
            "query_match": (query == main_norm) if query is not None else False,
            "query_hash_main": _short_hash(main_norm),
            "query_hash_planner": _short_hash(query) if query is not None else None,
            "plan_latency_ms": round(plan_latency_ms, 1),
            "planner_latency_ms": round(latency_ms, 1),
            "planner_error": error,
            "hint_conflict": bool(hints) and (action not in hints if action else False),
            "by_rule_main": None,
            "model": getattr(planner_llm, "model", None),
            "model_swap": MODEL_SWAP_SIGNAL,
        }
        _append_log(log_path, record)

    thread = threading.Thread(target=_run, daemon=True)
    thread.start()
    if join_timeout is not None:
        thread.join(timeout=join_timeout)
    return thread


def decide_with_shadow(
    llm: LLMProvider,
    prompts: Any,
    turns: list[ChatTurn],
    done: list,
    hints: list[str],
    default_query: str,
    planner_llm: LLMProvider | None,
    log_path: str | Path | None = None,
    timeout_seconds: float = 15.0,
    join_timeout: float | None = None,
) -> Generator:
    """decide()와 같은 제너레이터. 기존 결정을 그대로 돌려주고, 확정 뒤에만 섀도를 병행 호출한다.

    planner_llm이 None이면 decide()와 완전히 동일하다 (스레드·로그 없음).
    yield from의 반환값(최종 결정)을 그대로 바깥에 돌려주므로 도구·답변 경로는 기존 결정만 쓴다.
    """
    t0 = time.perf_counter()
    result = yield from decide(llm, prompts, turns, done, hints, default_query)
    plan_ms = (time.perf_counter() - t0) * 1000.0
    if planner_llm is not None:
        action, query, _thought, _by_rule = result
        fire_shadow(
            planner_llm, prompts, turns, done, hints, default_query,
            action, query, plan_ms, log_path, timeout_seconds, join_timeout,
        )
    return result

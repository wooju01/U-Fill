"""llama.cpp llama-server(OpenAI 호환 API) 공통 HTTP 호출.

연결 실패·타임아웃·서버 오류를 표준 오류(AppError)로 바꾼다. 채팅·임베딩 클라이언트가 함께 쓴다.

'시간 초과' 하나로 뭉뚱그리지 않고 왜 늦었는지 나눈다 (사양이 낮은 컴퓨터에서 자주 나서):
- LLM_LOADING       모델을 올리거나 내려받는 중 (라우터 /models 상태가 loading)
- LLM_SLOW_START    첫 글자가 오기 전에 시간 초과 — 질문·자료를 읽는 데(프롬프트 처리) 오래 걸림
- LLM_STALLED       글자를 받다가 멈춤 — 답을 쓰다가 느려짐
- LLM_TIMEOUT       한 번에 받는 요청(스트리밍 아님)이라 위 둘을 가릴 수 없음
- LLM_CRASHED       받는 중에 연결이 끊김 (모델이 꺼짐 — 메모리 부족일 수 있음)
- LLM_UNAVAILABLE   서버에 연결할 수 없음 (꺼져 있음, 또는 잠깐 끊김)
- LLM_CONTEXT_FULL  질문+자료가 모델 문맥 길이를 넘음 (400)
details에 model·timeout_seconds·elapsed_seconds·received_chars와 상황(note)을 넣고,
메시지 끝 괄호에 '모델 · 상황'을 붙인다. 어느 단계였는지는 서비스가 core.exceptions.error_stage로 더한다.
"""

import json
import time
from collections.abc import Iterator
from typing import Any
from urllib.parse import urlparse

import httpx

from app.core.exceptions import AppError, add_context

# 진단(/health·/models)은 짧게만 묻는다 — 오류 메시지를 만드는 데 오래 걸리면 안 된다
_PROBE_TIMEOUT = 2.0
_SLOW_HINT = "컴퓨터가 느리면 backend/.env의 REQUEST_TIMEOUT_SECONDS를 늘려 보세요."
_CONTEXT_WORDS = ("context", "n_ctx", "too long", "exceed")


def _root(url: str) -> str:
    """'http://127.0.0.1:8080/v1/chat/completions' → 'http://127.0.0.1:8080' (health·models는 /v1 밖)."""
    u = urlparse(url)
    return f"{u.scheme}://{u.netloc}"


def _probe(url: str, path: str, transport: httpx.BaseTransport | None) -> httpx.Response | None:
    try:
        with httpx.Client(timeout=_PROBE_TIMEOUT, transport=transport) as client:
            return client.get(f"{_root(url)}{path}")
    except httpx.HTTPError:
        return None


def _model_loading(url: str, model: str | None, transport: httpx.BaseTransport | None) -> bool:
    """라우터가 이 모델을 올리는(처음이면 내려받는) 중인지. 단독 서버이거나 물을 수 없으면 False."""
    if not model:
        return False
    res = _probe(url, "/models", transport)
    if res is None or res.status_code != 200:
        return False
    try:
        items = res.json().get("data", [])
    except (ValueError, AttributeError):
        return False
    for item in items:
        if isinstance(item, dict) and item.get("id") == model:
            return (item.get("status") or {}).get("value") == "loading"
    return False


def _server_up(url: str, transport: httpx.BaseTransport | None) -> bool:
    res = _probe(url, "/health", transport)
    return res is not None and res.status_code == 200


def _error(code: str, message: str, status: int, url: str, model: str | None, note: str, **details: Any) -> AppError:
    exc = AppError(code, message, status, {"url": url, **details})
    return add_context(exc, model=model or "", note=note)


def _timeout_error(
    url: str, model: str | None, timeout: float, started: float, received: int | None,
    transport: httpx.BaseTransport | None,
) -> AppError:
    """시간 초과의 이유를 나눈다. received: 받은 글자 수 (스트리밍이 아니면 None)."""
    elapsed = round(time.monotonic() - started)
    common = {"timeout_seconds": timeout, "elapsed_seconds": elapsed}
    if _model_loading(url, model, transport):
        return _error(
            "LLM_LOADING",
            "AI 모델을 불러오는 중이에요(처음이면 내려받는 중이라 몇 분 걸려요). 잠시 뒤에 다시 물어봐 주세요.",
            503, url, model, "모델 준비 중", **common,
        )
    if received is None:
        return _error(
            "LLM_TIMEOUT",
            f"AI가 {timeout:g}초 안에 답하지 않았어요. {_SLOW_HINT}",
            504, url, model, f"{elapsed}초 기다림", **common,
        )
    if received == 0:
        return _error(
            "LLM_SLOW_START",
            f"AI가 질문과 찾은 자료를 읽는 데 {timeout:g}초가 넘게 걸려 멈췄어요. {_SLOW_HINT}",
            504, url, model, f"{timeout:g}초 동안 첫 글자 없음", received_chars=0, **common,
        )
    return _error(
        "LLM_STALLED",
        f"AI가 답을 쓰다가 {timeout:g}초 넘게 멈췄어요. {_SLOW_HINT}",
        504, url, model, f"{received}자 받은 뒤 멈춤", received_chars=received, **common,
    )


def _connection_error(
    url: str, model: str | None, exc: httpx.HTTPError, received: int | None, transport: httpx.BaseTransport | None
) -> AppError:
    """연결 오류: 처음부터 못 붙었으면 꺼져 있거나 잠깐 끊긴 것, 받는 중에 끊겼으면 모델이 꺼진 것으로 본다."""
    if isinstance(exc, httpx.ConnectError):
        if not _server_up(url, transport):
            return _error(
                "LLM_UNAVAILABLE",
                "AI 서버에 연결할 수 없어요. 꺼져 있으면 scripts/start_llm.sh로 켜 주세요.",
                503, url, model, "서버 꺼짐",
            )
        # 서버는 살아 있는데 연결을 못 함 — 잠깐 끊긴 것. 임베딩은 이 코드만 다시 시도한다
        return _error("LLM_UNAVAILABLE", "AI 서버 연결이 잠깐 끊겼어요. 다시 시도해 주세요.", 503, url, model, "연결 실패")
    if _model_loading(url, model, transport):
        return _error(
            "LLM_LOADING",
            "AI 모델을 다시 불러오는 중이에요. 잠시 뒤에 다시 물어봐 주세요.",
            503, url, model, "모델 준비 중",
        )
    where = f"{received}자 받은 뒤 끊김" if received else "응답 전에 끊김"
    if not _server_up(url, transport):
        message = "AI 서버가 답하는 중에 꺼졌어요. 메모리가 모자랐을 수 있어요 — 다른 프로그램을 닫고 llama 서버를 다시 켜 주세요."
    else:
        message = "AI 모델이 답하는 중에 멈췄어요. 메모리가 모자랐을 수 있어요 — 다른 프로그램을 닫고 다시 시도해 주세요."
    return _error("LLM_CRASHED", message, 503, url, model, where, received_chars=received or 0)


def _status_error(url: str, model: str | None, status: int, body: str) -> AppError:
    if status == 400 and any(w in body.lower() for w in _CONTEXT_WORDS):
        return _error(
            "LLM_CONTEXT_FULL",
            "질문과 찾은 자료가 AI가 한 번에 읽을 수 있는 길이를 넘었어요. 새 대화에서 짧게 물어봐 주세요.",
            502, url, model, "문맥 길이 초과", http_status=status, body=body[:300],
        )
    return _error("LLM_ERROR", "AI 서버가 오류를 돌려줬어요.", 502, url, model, f"HTTP {status}", http_status=status, body=body[:300])


def post_json(
    url: str, payload: dict[str, Any], timeout: float, transport: httpx.BaseTransport | None = None
) -> dict[str, Any]:
    """JSON을 POST하고 JSON 응답을 돌려준다. transport는 테스트에서 가짜 응답을 넣을 때 쓴다."""
    model = payload.get("model")
    started = time.monotonic()
    try:
        with httpx.Client(timeout=timeout, transport=transport) as client:
            res = client.post(url, json=payload)
    except httpx.TimeoutException:
        raise _timeout_error(url, model, timeout, started, None, transport) from None
    except httpx.HTTPError as exc:
        raise _connection_error(url, model, exc, None, transport) from None

    if res.status_code >= 400:
        raise _status_error(url, model, res.status_code, res.text)
    try:
        return res.json()
    except ValueError as exc:
        raise AppError("LLM_BAD_RESPONSE", "AI 서버 응답을 읽을 수 없습니다.", 502, {"url": url}) from exc


def stream_events(
    url: str, payload: dict[str, Any], timeout: float, transport: httpx.BaseTransport | None = None
) -> Iterator[dict[str, Any]]:
    """stream=true 요청을 보내고 SSE의 data 줄(JSON)을 하나씩 돌려준다. 오류는 post_json과 같은 표준 오류로 바꾼다.

    httpx의 읽기 시간 제한은 조각 사이마다 걸리므로, 첫 글자 전 시간 초과는 '읽는 데 오래 걸림',
    글자를 받은 뒤 시간 초과는 '쓰다가 멈춤'이다.
    """
    model = payload.get("model")
    started = time.monotonic()
    received = 0
    try:
        with httpx.Client(timeout=timeout, transport=transport) as client:
            with client.stream("POST", url, json={**payload, "stream": True}) as res:
                if res.status_code >= 400:
                    res.read()
                    raise _status_error(url, model, res.status_code, res.text)
                for line in res.iter_lines():
                    if not line.startswith("data:"):
                        continue
                    data = line[5:].strip()
                    if data == "[DONE]":
                        return
                    try:
                        event = json.loads(data)
                    except ValueError:
                        continue
                    received += _content_len(event)
                    yield event
    except httpx.TimeoutException:
        raise _timeout_error(url, model, timeout, started, received, transport) from None
    except httpx.HTTPError as exc:
        raise _connection_error(url, model, exc, received, transport) from None


def _content_len(event: Any) -> int:
    """스트림 조각에 든 글자 수 (choices[0].delta의 content + 생각 글 reasoning_content). 모양이 다르면 0.

    생각 글도 센다 — 생각하는 동안 시간이 다 되면 '첫 글자 전'이 아니라 '받다가 멈춤'이 맞다.
    """
    try:
        delta = event["choices"][0]["delta"]
        return len(delta.get("content") or "") + len(delta.get("reasoning_content") or "")
    except (KeyError, IndexError, TypeError, AttributeError):
        return 0

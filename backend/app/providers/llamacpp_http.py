"""llama.cpp llama-server(OpenAI 호환 API) 공통 HTTP 호출.

연결 실패·타임아웃·서버 오류를 표준 오류(AppError)로 바꾼다. 채팅·임베딩 클라이언트가 함께 쓴다.
"""

import json
from collections.abc import Iterator
from typing import Any

import httpx

from app.core.exceptions import AppError


def post_json(
    url: str, payload: dict[str, Any], timeout: float, transport: httpx.BaseTransport | None = None
) -> dict[str, Any]:
    """JSON을 POST하고 JSON 응답을 돌려준다. transport는 테스트에서 가짜 응답을 넣을 때 쓴다."""
    try:
        with httpx.Client(timeout=timeout, transport=transport) as client:
            res = client.post(url, json=payload)
    except httpx.TimeoutException as exc:
        # 라우터가 모델을 처음 내려받거나 교체하는 중이면 오래 걸릴 수 있다
        raise AppError(
            "LLM_TIMEOUT",
            "AI 서버 응답이 너무 늦습니다. 잠시 후 다시 시도하세요.",
            504,
            {"url": url, "timeout_seconds": timeout},
        ) from exc
    except httpx.HTTPError as exc:
        raise AppError(
            "LLM_UNAVAILABLE",
            "AI 서버에 연결할 수 없습니다. scripts/start_llm.sh가 켜져 있는지 확인하세요.",
            503,
            {"url": url},
        ) from exc

    if res.status_code >= 400:
        raise AppError(
            "LLM_ERROR",
            "AI 서버가 오류를 돌려줬습니다.",
            502,
            {"url": url, "status": res.status_code, "body": res.text[:300]},
        )
    try:
        return res.json()
    except ValueError as exc:
        raise AppError("LLM_BAD_RESPONSE", "AI 서버 응답을 읽을 수 없습니다.", 502, {"url": url}) from exc


def stream_events(
    url: str, payload: dict[str, Any], timeout: float, transport: httpx.BaseTransport | None = None
) -> Iterator[dict[str, Any]]:
    """stream=true 요청을 보내고 SSE의 data 줄(JSON)을 하나씩 돌려준다. 오류는 post_json과 같은 표준 오류로 바꾼다."""
    try:
        with httpx.Client(timeout=timeout, transport=transport) as client:
            with client.stream("POST", url, json={**payload, "stream": True}) as res:
                if res.status_code >= 400:
                    res.read()
                    raise AppError(
                        "LLM_ERROR",
                        "AI 서버가 오류를 돌려줬습니다.",
                        502,
                        {"url": url, "status": res.status_code, "body": res.text[:300]},
                    )
                for line in res.iter_lines():
                    if not line.startswith("data:"):
                        continue
                    data = line[5:].strip()
                    if data == "[DONE]":
                        return
                    try:
                        yield json.loads(data)
                    except ValueError:
                        continue
    except httpx.TimeoutException as exc:
        raise AppError(
            "LLM_TIMEOUT", "AI 서버 응답이 너무 늦습니다. 잠시 후 다시 시도하세요.", 504, {"url": url, "timeout_seconds": timeout}
        ) from exc
    except httpx.HTTPError as exc:
        raise AppError(
            "LLM_UNAVAILABLE", "AI 서버에 연결할 수 없습니다. scripts/start_llm.sh가 켜져 있는지 확인하세요.", 503, {"url": url}
        ) from exc

"""llama.cpp llama-server 라우터(OpenAI 호환 API) 채팅 클라이언트. 모델: 기본 채팅 모델(models.jsonc의 default_chat)."""

import json
import os
from collections.abc import Iterator

import httpx

from app.core.exceptions import AppError
from app.providers.llamacpp_http import post_json, stream_events
from app.providers.llm.base import ChatTurn, LLMProvider

# JSON 답을 기다릴 때 가정하는 가장 느린 생성 속도(토큰/초). 800토큰 항목별 정리면 80초까지 기다린다.
# 짧은 답(에이전트 한 단계, 192토큰)은 설정의 타임아웃(30초)이 더 길어 그대로 쓴다
JSON_MIN_TOKENS_PER_SECOND = 10


class LlamaCppLLM(LLMProvider):
    def __init__(
        self,
        base_url: str,
        model: str,
        timeout: float,
        max_tokens: int = 512,
        transport: httpx.BaseTransport | None = None,
    ) -> None:
        self.base_url = base_url.rstrip("/")  # LLM_BASE_URL (라우터, 포트 하나)
        self.model = model  # models.jsonc 이름 — 라우터가 이 이름으로 모델을 골라 올린다
        self.timeout = timeout
        self.max_tokens = max_tokens
        self.transport = transport  # 테스트용 가짜 응답

    def _chat_payload(self, system: str, turns: list[ChatTurn]) -> dict:
        messages = [{"role": "system", "content": system}]
        messages += [{"role": t.role, "content": t.content} for t in turns]
        return {
            "model": self.model,
            "messages": messages,
            "max_tokens": self.max_tokens,
            # 측정 전용: U_FILL_ANSWER_TEMPERATURE=0으로 하면 답변 생성을 결정적으로 잰다.
            # 비우면 운영 기본값 0.2 그대로라 기존 동작과 완전히 동일하다.
            "temperature": float(os.getenv("U_FILL_ANSWER_TEMPERATURE", "0.2")),
        }

    def chat_stream(self, system: str, turns: list[ChatTurn]) -> Iterator[str]:
        # 답변을 만들어지는 대로 받는다 (OpenAI 호환 SSE: choices[0].delta.content)
        url = f"{self.base_url}/chat/completions"
        for data in stream_events(url, self._chat_payload(system, turns), self.timeout, self.transport):
            try:
                piece = data["choices"][0]["delta"].get("content")
            except (KeyError, IndexError, TypeError, AttributeError):
                continue
            if piece:
                yield piece

    def chat(self, system: str, turns: list[ChatTurn]) -> str:
        data = post_json(f"{self.base_url}/chat/completions", self._chat_payload(system, turns), self.timeout, self.transport)
        try:
            return data["choices"][0]["message"]["content"].strip()
        except (KeyError, IndexError, TypeError, AttributeError) as exc:
            raise AppError("LLM_BAD_RESPONSE", "AI 서버 응답 형식이 올바르지 않습니다.", 502) from exc

    def _json_payload(self, system: str, turns: list[ChatTurn], schema: dict, tokens: int, thinking: bool = False) -> dict:
        messages = [{"role": "system", "content": system}]
        messages += [{"role": t.role, "content": t.content} for t in turns]
        payload = {
            "model": self.model,
            "messages": messages,
            # 기본은 에이전트 한 단계(생각 한 문장 + 도구 + 검색어). 항목별 정리처럼 칸이 많으면 늘려서 부른다
            "max_tokens": tokens,
            "temperature": 0,
            "response_format": {"type": "json_schema", "json_schema": {"name": "plan", "schema": schema}},
        }
        # 생각 끄기도 명시한다: 서버 기본값(auto)은 모델 템플릿이 정해서, 끄지 않으면
        # 생각 모델의 영어 생각이 토큰 예산을 다 쓰고 답이 비어 형식 오류가 난다 (실측 medgemma2 judge).
        # plan처럼 생각이 필요한 호출만 True로 켠다.
        payload["chat_template_kwargs"] = {"enable_thinking": thinking}
        return payload

    def chat_json_stream(
        self, system: str, turns: list[ChatTurn], schema: dict, max_tokens: int | None = None
    ) -> Iterator[str]:
        # 스키마 강제(문법)는 스트리밍에서도 그대로 된다. 조각마다 기다리므로 설정 타임아웃이면 충분하다
        url = f"{self.base_url}/chat/completions"
        for data in stream_events(url, self._json_payload(system, turns, schema, max_tokens or 192), self.timeout, self.transport):
            try:
                piece = data["choices"][0]["delta"].get("content")
            except (KeyError, IndexError, TypeError, AttributeError):
                continue
            if piece:
                yield piece

    def chat_json_stream_think(
        self, system: str, turns: list[ChatTurn], schema: dict, max_tokens: int | None = None
    ) -> Iterator[str]:
        # 계획 호출용: 생각을 켜면 생각 토큰이 content가 아닌 reasoning_content 조각으로 먼저 온다.
        # 생각 조각은 화면에 보이지 않지만(부분 JSON이 아니므로) 받는 글자로 세어 시간 초과 오진을 막는다.
        # 생각+답이 예산을 함께 쓰므로 기본 768 (실측: 생각 약 600 + JSON 약 150)
        url = f"{self.base_url}/chat/completions"
        for data in stream_events(
            url, self._json_payload(system, turns, schema, max_tokens or 768, thinking=True), self.timeout, self.transport
        ):
            try:
                piece = data["choices"][0]["delta"].get("content")
            except (KeyError, IndexError, TypeError, AttributeError):
                continue
            if piece:
                yield piece

    def chat_json(self, system: str, turns: list[ChatTurn], schema: dict, max_tokens: int | None = None) -> dict | None:
        # llama-server는 response_format의 JSON 스키마로 출력 형식을 강제한다 (문법 기반 샘플링)
        # 스트리밍이 아니라 다 만들어질 때까지 기다리므로, 출력을 길게 요청하면 그만큼 더 기다린다
        # (실측: 자렐토 항목별 정리 659토큰, 초당 26.7토큰 → 31초로 30초 제한을 넘겼음)
        tokens = max_tokens or 192
        timeout = max(self.timeout, tokens / JSON_MIN_TOKENS_PER_SECOND)
        data = post_json(f"{self.base_url}/chat/completions", self._json_payload(system, turns, schema, tokens), timeout, self.transport)
        try:
            parsed = json.loads(data["choices"][0]["message"]["content"])
        except (KeyError, IndexError, TypeError, ValueError):
            return None
        return parsed if isinstance(parsed, dict) else None

    def chat_json_think(
        self, system: str, turns: list[ChatTurn], schema: dict, max_tokens: int | None = None
    ) -> dict | None:
        # 판단 호출용: 생각+답이 예산을 함께 쓰므로 기본 768. 타임아웃은 토큰 비례로 자동 연장된다
        tokens = max_tokens or 768
        timeout = max(self.timeout, tokens / JSON_MIN_TOKENS_PER_SECOND)
        data = post_json(
            f"{self.base_url}/chat/completions", self._json_payload(system, turns, schema, tokens, thinking=True), timeout, self.transport
        )
        try:
            parsed = json.loads(data["choices"][0]["message"]["content"])
        except (KeyError, IndexError, TypeError, ValueError):
            return None
        return parsed if isinstance(parsed, dict) else None

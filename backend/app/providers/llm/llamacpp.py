"""llama.cpp llama-server 라우터(OpenAI 호환 API) 채팅 클라이언트. 모델: 기본 채팅 모델(models.jsonc의 default_chat)."""

import json
from collections.abc import Iterator

import httpx

from app.core.exceptions import AppError
from app.providers.llamacpp_http import post_json, stream_events
from app.providers.llm.base import ChatTurn, LLMProvider

# JSON 답을 기다릴 때 가정하는 가장 느린 생성 속도(토큰/초). 800토큰 항목별 정리면 80초까지 기다린다.
# 짧은 답(에이전트 한 단계, 192토큰)은 설정의 타임아웃(30초)이 더 길어 그대로 쓴다
JSON_MIN_TOKENS_PER_SECOND = 10


def json_object(text) -> dict | None:
    """형식 강제 없이 받은 글에서 첫 JSON 객체를 읽는다. 앞뒤에 다른 글(생각 표시·```json 등)이 붙어도 되고, 못 읽으면 None."""
    if not isinstance(text, str):
        return None
    decoder = json.JSONDecoder()
    start = text.find("{")
    while start != -1:
        try:
            parsed, _ = decoder.raw_decode(text, start)
        except ValueError:
            start = text.find("{", start + 1)
            continue
        return parsed if isinstance(parsed, dict) else None
    return None


class LlamaCppLLM(LLMProvider):
    def __init__(
        self,
        base_url: str,
        model: str,
        timeout: float,
        max_tokens: int = 512,
        transport: httpx.BaseTransport | None = None,
        think_budget: int = 0,
        overview_think_budget: int = 0,
        plan_lora: bool = False,
    ) -> None:
        self.base_url = base_url.rstrip("/")  # LLM_BASE_URL (라우터, 포트 하나)
        self.model = model  # models.jsonc 이름 — 라우터가 이 이름으로 모델을 골라 올린다
        self.timeout = timeout
        self.max_tokens = max_tokens
        self.transport = transport  # 테스트용 가짜 응답
        # 답 쓰기에서 먼저 생각할 토큰 수 (models.jsonc의 think_budget, 0이면 생각 안 함).
        # 서버는 생각을 꺼 두고(계획·칸 채우기 JSON은 생각 없이) 답 쓰기 요청에서만 켠다
        self.think_budget = think_budget
        # 항목별 정리(칸 채우기)에서 먼저 생각할 토큰 수 (models.jsonc의 overview_think_budget, 0이면 지금처럼 생각 끔).
        # 실측(E4B, 2026-12-16): 생각을 꺼 둬도 자료가 길면 몰래 생각해 1,600토큰을 다 쓰고 칸은 0자 → 상한을 줘서 끝내게 한다
        self.overview_think_budget = overview_think_budget
        # 질문 정리에만 학습한 LoRA 어댑터(서버의 어댑터 0번)를 켠다 (QUESTION_PLAN_LORA, 시험).
        # 어댑터는 생각 없이 바로 JSON을 쓰도록 학습했다(학습 글이 생각 예산 0의 모양). 다른 요청은 어댑터 없이 베이스 그대로
        self.plan_lora = plan_lora

    def _chat_payload(self, system: str, turns: list[ChatTurn]) -> dict:
        messages = [{"role": "system", "content": system}]
        messages += [{"role": t.role, "content": t.content} for t in turns]
        return self._without_plan_lora({
            "model": self.model,
            "messages": messages,
            "max_tokens": self.max_tokens,
            "temperature": 0.2,  # 근거에서 벗어나지 않도록 낮게
        })

    def _without_plan_lora(self, payload: dict) -> dict:
        """질문 정리 어댑터가 서버에 올라가 있으면 다른 요청에는 꺼짐(scale 0)을 꼭 적어 보낸다.
        실측(2026-12-29): 라우터 프리셋의 lora-init-without-apply가 먹지 않아, 적지 않은 요청(계획·답 쓰기)에도
        어댑터가 켜져 답이 {"answer": …} JSON 모양으로 나왔음."""
        if self.plan_lora:
            payload["lora"] = [{"id": 0, "scale": 0.0}]
        return payload

    def _think_payload(self, system: str, turns: list[ChatTurn]) -> dict:
        """생각을 켠 답 쓰기 요청. 생각은 think_budget까지만 하고(넘으면 서버가 생각을 끝냄) 답 한도는 따로 남긴다.

        실측(E4B): 생각을 켜고 예산이 없으면 600토큰을 생각으로 다 써서 답이 비었음, thinking_budget_tokens를 주면 지킴.
        생각 글은 delta.reasoning_content로 따로 온다 (영어).
        """
        payload = self._chat_payload(system, turns)
        payload["max_tokens"] = self.max_tokens + self.think_budget
        payload["chat_template_kwargs"] = {"enable_thinking": True}
        payload["thinking_budget_tokens"] = self.think_budget
        return payload

    def chat_stream_parts(self, system: str, turns: list[ChatTurn], think: bool = True) -> Iterator[tuple[str, str]]:
        if not (think and self.think_budget > 0):
            yield from super().chat_stream_parts(system, turns, think)
            return
        url = f"{self.base_url}/chat/completions"
        for data in stream_events(url, self._think_payload(system, turns), self.timeout, self.transport):
            try:
                delta = data["choices"][0]["delta"]
            except (KeyError, IndexError, TypeError, AttributeError):
                continue
            if not isinstance(delta, dict):
                continue
            if delta.get("reasoning_content"):
                yield ("reasoning", delta["reasoning_content"])
            if delta.get("content"):
                yield ("answer", delta["content"])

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

    def _json_payload(self, system: str, turns: list[ChatTurn], schema: dict, tokens: int) -> dict:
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
        self._without_plan_lora(payload)
        if self.think_budget > 0:
            # 생각하는 모델(MedGemma 2)은 JSON(계획·질문 정리 등)을 쓸 때 생각을 켜고 예산 0을 준다 — 바로 JSON을 쓴다.
            # 서버에서 생각을 꺼도 몰래 생각해 192토큰 한도를 다 쓰고 JSON이 잘려 계획을 다시 묻느라 20~60초씩 들었음(2026-12-22 실측).
            # 계획 JSON의 thought 칸(AI가 적는 이유)은 그대로다. 칸 채우기(chat_json_stream_parts)는 아래에서 자기 예산으로 덮어쓴다
            payload |= {"chat_template_kwargs": {"enable_thinking": True}, "thinking_budget_tokens": 0}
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

    def chat_json_stream_parts(
        self, system: str, turns: list[ChatTurn], schema: dict, max_tokens: int | None = None
    ) -> Iterator[tuple[str, str]]:
        budget = self.overview_think_budget
        if budget <= 0:
            yield from super().chat_json_stream_parts(system, turns, schema, max_tokens)
            return
        # 생각은 budget까지만(넘으면 서버가 생각을 끝냄), 칸 JSON 한도는 따로 남긴다. 생각 글은 delta.reasoning_content (영어)
        payload = self._json_payload(system, turns, schema, (max_tokens or 192) + budget)
        payload["chat_template_kwargs"] = {"enable_thinking": True}
        payload["thinking_budget_tokens"] = budget
        url = f"{self.base_url}/chat/completions"
        for data in stream_events(url, payload, self.timeout, self.transport):
            try:
                delta = data["choices"][0]["delta"]
            except (KeyError, IndexError, TypeError, AttributeError):
                continue
            if not isinstance(delta, dict):
                continue
            if delta.get("reasoning_content"):
                yield ("reasoning", delta["reasoning_content"])
            if delta.get("content"):
                yield ("answer", delta["content"])

    def chat_json_think(
        self, system: str, turns: list[ChatTurn], schema: dict, think_budget: int, max_tokens: int | None = None
    ) -> dict | None:
        # 생각하는 모델(think_budget이 있는 묶음)만 생각을 켠다. 생각 글(reasoning_content)은 버리고 JSON만 쓴다
        if self.think_budget <= 0 or think_budget <= 0:
            return self.chat_json(system, turns, schema, max_tokens, no_think=True)
        tokens = (max_tokens or 192) + think_budget
        payload = self._json_payload(system, turns, schema, tokens)
        payload["chat_template_kwargs"] = {"enable_thinking": True}
        payload["thinking_budget_tokens"] = think_budget
        timeout = max(self.timeout, tokens / JSON_MIN_TOKENS_PER_SECOND)
        data = post_json(f"{self.base_url}/chat/completions", payload, timeout, self.transport)
        try:
            parsed = json.loads(data["choices"][0]["message"]["content"])
        except (KeyError, IndexError, TypeError, ValueError):
            return None
        return parsed if isinstance(parsed, dict) else None

    def chat_json_plan(self, system: str, turns: list[ChatTurn], schema: dict, think_budget: int) -> dict | None:
        if not self.plan_lora:
            return self.chat_json_think(system, turns, schema, think_budget)
        # 실측(2026-12-29, 시험 문항 42개): 어댑터 + 생각 0이 100%·2.6초, 어댑터 없이 생각 128은 68%·8.5초
        tokens = 192
        payload = self._json_payload(system, turns, schema, tokens)
        # (2026-12-30) 어댑터를 켤 때는 JSON 형식 강제(response_format)를 빼고 받은 글에서 JSON을 읽는다.
        # 실측: 새로 학습한 어댑터가 형식 강제 + 배율 1에서만 첫머리를 건너뛰고 '{"kind":"none","keywords":"<unused2128>…'로
        # 무너졌고(형식 강제 없이는 배율 1에서도 학습한 모양 그대로), 1922 어댑터는 첫 자리 '{' 확률이 낮아 걸리지 않았을 뿐임.
        # 형식은 학습으로 맞추고, 칸 값은 부르는 쪽(symptom._ask_plan)이 검사한다
        payload.pop("response_format", None)
        payload |= {"chat_template_kwargs": {"enable_thinking": True}, "thinking_budget_tokens": 0,
                    "lora": [{"id": 0, "scale": 1.0}]}
        data = post_json(f"{self.base_url}/chat/completions", payload, max(self.timeout, tokens / JSON_MIN_TOKENS_PER_SECOND),
                         self.transport)
        try:
            return json_object(data["choices"][0]["message"]["content"])
        except (KeyError, IndexError, TypeError):
            return None

    def chat_json(
        self, system: str, turns: list[ChatTurn], schema: dict, max_tokens: int | None = None, no_think: bool = False
    ) -> dict | None:
        # llama-server는 response_format의 JSON 스키마로 출력 형식을 강제한다 (문법 기반 샘플링)
        # 스트리밍이 아니라 다 만들어질 때까지 기다리므로, 출력을 길게 요청하면 그만큼 더 기다린다
        # (실측: 자렐토 항목별 정리 659토큰, 초당 26.7토큰 → 31초로 30초 제한을 넘겼음)
        tokens = max_tokens or 192
        timeout = max(self.timeout, tokens / JSON_MIN_TOKENS_PER_SECOND)
        payload = self._json_payload(system, turns, schema, tokens)
        if no_think:
            # 생각을 켜고 예산 0을 주면 바로 JSON을 쓴다 (생각 예산이 없는 모델도 이 호출만은 바로 쓰게)
            payload |= {"chat_template_kwargs": {"enable_thinking": True}, "thinking_budget_tokens": 0}
        data = post_json(f"{self.base_url}/chat/completions", payload, timeout, self.transport)
        try:
            parsed = json.loads(data["choices"][0]["message"]["content"])
        except (KeyError, IndexError, TypeError, ValueError):
            return None
        return parsed if isinstance(parsed, dict) else None

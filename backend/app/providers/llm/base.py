"""LLM 인터페이스. 판정은 규칙 엔진이 하고, AI는 근거를 설명하는 문장만 만든다."""

import json
from abc import ABC, abstractmethod
from collections.abc import Iterator
from dataclasses import dataclass
from typing import Literal


@dataclass(frozen=True)
class ChatTurn:
    """대화 한 턴."""

    role: Literal["user", "assistant"]
    content: str


class LLMProvider(ABC):
    @abstractmethod
    def chat(self, system: str, turns: list[ChatTurn]) -> str:
        """지난 대화를 포함해 다음 답변을 만든다. 마지막 턴은 사용자 질문이다."""

    def chat_stream(self, system: str, turns: list[ChatTurn]) -> Iterator[str]:
        """chat()과 같지만 답변을 만들어지는 대로 조각(토큰)으로 돌려준다. 지원하지 않으면 한 조각으로."""
        yield self.chat(system, turns)

    def chat_stream_parts(self, system: str, turns: list[ChatTurn], think: bool = True) -> Iterator[tuple[str, str]]:
        """chat_stream과 같지만 ('reasoning', 생각 조각) / ('answer', 답 조각)으로 나눠 돌려준다.

        think=True이고 모델에 생각 예산이 있으면 답 앞에 생각부터 한다. 지원하지 않으면 답 조각만.
        """
        for piece in self.chat_stream(system, turns):
            yield ("answer", piece)

    def chat_json(
        self, system: str, turns: list[ChatTurn], schema: dict, max_tokens: int | None = None, no_think: bool = False
    ) -> dict | None:
        """JSON 스키마에 맞는 답을 받는다 (에이전트의 도구 고르기, 칸 채우기). max_tokens를 비우면 짧은 답(192토큰).

        no_think: 생각하지 말고 바로 JSON을 쓰게 한다 (MedGemma 2는 서버에서 생각을 꺼도 몰래 생각해 한도를 다 쓰고 빈 답을 냄).

        지원하지 않거나 형식이 틀리면 None — 호출하는 쪽이 규칙 기반으로 대신 정한다.
        """
        return None

    def chat_json_think(
        self, system: str, turns: list[ChatTurn], schema: dict, think_budget: int, max_tokens: int | None = None
    ) -> dict | None:
        """chat_json과 같지만 JSON을 쓰기 전에 think_budget 토큰까지 생각하게 한다 (생각하는 모델만, 짧은 판단에 쓰는 것).
        생각하지 않는 모델이면 chat_json(no_think=True)와 같다."""
        return self.chat_json(system, turns, schema, max_tokens, no_think=True)

    def chat_json_plan(self, system: str, turns: list[ChatTurn], schema: dict, think_budget: int) -> dict | None:
        """질문 정리(증상 도구 C)용 JSON. 학습한 어댑터가 있으면 그것을 켜고 바로 쓰고, 없으면 chat_json_think와 같다."""
        return self.chat_json_think(system, turns, schema, think_budget)

    def chat_json_stream(
        self, system: str, turns: list[ChatTurn], schema: dict, max_tokens: int | None = None
    ) -> Iterator[str]:
        """chat_json과 같지만 JSON 글을 만들어지는 대로 조각으로 돌려준다 (AI 생각을 실시간으로 보여 줄 때).
        지원하지 않으면 chat_json 결과를 한 조각으로 (형식이 틀리면 빈 조각)."""
        result = self.chat_json(system, turns, schema, max_tokens)
        yield json.dumps(result, ensure_ascii=False) if result is not None else ""

    def chat_json_stream_parts(
        self, system: str, turns: list[ChatTurn], schema: dict, max_tokens: int | None = None
    ) -> Iterator[tuple[str, str]]:
        """chat_json_stream과 같지만 ('reasoning', 생각 조각) / ('answer', JSON 조각)으로 나눠 돌려준다 (항목별 정리의 칸 채우기).

        모델에 칸 채우기 생각 예산이 있으면 칸을 채우기 전에 생각부터 한다. 지원하지 않으면 JSON 조각만.
        """
        for piece in self.chat_json_stream(system, turns, schema, max_tokens):
            yield ("answer", piece)

    def generate(self, system: str, user: str) -> str:
        """대화 기록 없이 한 번 묻고 답을 받는다."""
        return self.chat(system, [ChatTurn("user", user)])

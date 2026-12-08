"""LLM 인터페이스. AI는 규칙 엔진의 판정 결과를 설명하는 문장만 만든다."""

from abc import ABC, abstractmethod


class LLMProvider(ABC):
    @abstractmethod
    def generate(self, system: str, user: str) -> str:
        """시스템 지시문과 사용자 입력으로 설명 문장을 만든다."""

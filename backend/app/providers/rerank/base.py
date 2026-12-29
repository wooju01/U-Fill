"""리랭커 인터페이스: 질문과 문서들을 받아 문서마다 0~1 점수 (높을수록 질문에 맞음)."""

from abc import ABC, abstractmethod


class Reranker(ABC):
    @abstractmethod
    def rerank(self, query: str, docs: list[str]) -> list[float]:
        """docs 순서대로 점수. 문서가 없으면 빈 목록."""

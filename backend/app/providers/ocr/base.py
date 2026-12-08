"""OCR 인터페이스."""

from abc import ABC, abstractmethod


class OCRProvider(ABC):
    @abstractmethod
    def extract_lines(self, image: bytes) -> list[str]:
        """이미지에서 글자를 줄 단위로 읽는다. 이미지는 저장하지 않는다."""

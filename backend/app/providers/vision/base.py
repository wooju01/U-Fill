"""알약 사진 읽기 인터페이스 (각인·모양·색·분할선·제형). 사진은 저장하지 않는다."""

from abc import ABC, abstractmethod

from app.schemas.pill import PillLook


class VisionProvider(ABC):
    @abstractmethod
    def read_pill(self, image: bytes) -> PillLook:
        """알약 사진 한 장에서 보이는 생김새를 읽는다. 못 읽은 값은 빈 글."""

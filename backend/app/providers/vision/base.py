"""알약 사진 읽기 인터페이스. 겉모습(모양·색·분할선·제형)과 각인을 따로 묻는다. 사진은 저장하지 않는다."""

from abc import ABC, abstractmethod

from app.schemas.pill import PillLook


class VisionProvider(ABC):
    @abstractmethod
    def read_look(self, image: bytes) -> tuple[PillLook, bool]:
        """(겉모습 — 각인 칸은 빈 글, 어두워서 밝기를 올려 읽었는지). 못 읽은 값은 빈 글."""

    @abstractmethod
    def read_imprint(self, image: bytes, turned: bool = False) -> str:
        """알약 각인 글자. 없거나 못 읽었으면 빈 글.
        turned: 화면이 알약 기울기만큼 세워 보낸 사진 — 글자가 거꾸로일 수 있다."""

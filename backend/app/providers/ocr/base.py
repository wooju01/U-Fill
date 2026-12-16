"""OCR 인터페이스."""

from abc import ABC, abstractmethod
from collections.abc import Callable
from dataclasses import dataclass

# 읽는 동안 진행 상황을 알리는 함수: ("read", None) 사진을 보내고 글자를 읽기 시작함, ("lines", 읽은 줄 수)
OcrProgress = Callable[[str, int | None], None]


@dataclass(frozen=True)
class OcrReading:
    """읽은 결과: 글자 줄 + (모델이 주면) 모델이 낸 글자 조각과 그 확신 점수(0~1).

    tokens를 이어 붙이면 모델이 낸 원래 답(HTML 등)이 된다. 점수를 못 주는 OCR이면 비어 있다.
    """

    lines: list[str]
    tokens: tuple[tuple[str, float], ...] = ()


class OCRProvider(ABC):
    @abstractmethod
    def extract_lines(self, image: bytes) -> list[str]:
        """이미지에서 글자를 줄 단위로 읽는다. 이미지는 저장하지 않는다."""

    def read(self, image: bytes, on_progress: OcrProgress | None = None) -> OcrReading:
        """글자 줄과 확신 점수를 함께 읽는다. 점수를 못 주는 OCR은 줄만 돌려준다.

        on_progress가 있으면 읽는 동안 진행 상황을 알린다 (한 번에 읽는 OCR은 시작과 끝 줄 수만).
        """
        if on_progress:
            on_progress("read", None)
        lines = self.extract_lines(image)
        if on_progress:
            on_progress("lines", len(lines))
        return OcrReading(lines=lines)

    def read_larger(self, image: bytes, on_start: Callable[[], None] | None = None) -> OcrReading | None:
        """사진을 더 크게 키워 다시 읽는다. 더 키울 수 없거나 지원하지 않는 OCR이면 None. 정말 읽기 시작할 때만 on_start를 부른다."""
        return None

"""PaddleOCR 연동 자리."""

from app.core.exceptions import NotImplementedYetError
from app.providers.ocr.base import OCRProvider


class PaddleOCRProvider(OCRProvider):
    def extract_lines(self, image: bytes) -> list[str]:
        # TODO: PaddleOCR(lang="korean")로 인식 후 줄 단위로 정리
        raise NotImplementedYetError("PaddleOCR 연동은 아직 구현되지 않았습니다. USE_MOCK=true로 실행하세요.")

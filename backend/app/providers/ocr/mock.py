from app.providers.ocr.base import OCRProvider


class MockOCR(OCRProvider):
    """어떤 사진이 와도 고정된 약 봉투 글자를 돌려주는 mock."""

    def extract_lines(self, image: bytes) -> list[str]:
        return [
            "예시약국 복약안내",
            "해열진통정 500mg (예시)  1일 3회",
            "항응고정 (예시)  1일 1회",
            # OCR이 글자를 잘못 읽은 예 ('소염진통정' → '소염진퉁정') — 채팅 사진 첨부의 '확인 필요' 시험용
            "소염진퉁정 (예시)  1일 2회",
            "식후 30분",
        ]

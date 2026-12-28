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


class MockEnvelopeOCR(OCRProvider):
    """약 봉투 사진 분석(F05)용 mock: 실제 봉투(복약안내) 모양의 글자를 돌려준다 (Surya 결과 형식, 칸은 ' | ')."""

    def extract_lines(self, image: bytes) -> list[str]:
        return [
            "조제약 복약안내 (다음내방일 : )",
            "환자정보 : 홍길동(예시)",
            "약품사진 | 약품명 | 복약안내(투약량/횟수/일수) | 주의사항",
            "해열진통정500mg (예시)",
            "백색의 원형 정제 | [해열진통제]",
            "해열, 진통제 | 1정씩3회3일분",
            "밀폐용기, 실온보관",
            "소화캡슐 (예시)",
            "흰색 분말이 충진된 경질캡슐제 | [소화제]",
            # OCR이 단위를 틀리게 읽은 예 ('1캡슐씩' → '1알술박') — 단위는 이름의 제형으로 채운다
            "소화 효소제 | 1알술박2회3일분",
            "기밀용기",
        ]

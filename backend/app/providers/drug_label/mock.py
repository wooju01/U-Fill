"""식약처 약 설명서 조회 mock. '감기약'을 물으면 예시 약 하나를 돌려준다 (실제 약 정보가 아니다)."""

from app.providers.drug_label.base import DrugLabel, DrugLabelProvider, LabelSection

MOCK_LABEL = DrugLabel(
    product_name="종합감기정 (예시)",
    company_name="예시제약",
    source="mock 식약처",
    url="https://example.com/mock-drug-label",
    sections=[
        LabelSection("효능", "감기 증상 완화에 쓰는 예시 약입니다."),
        LabelSection("부작용", "졸음, 입마름이 나타날 수 있다는 예시 문장입니다."),
        LabelSection("주의사항", "복용 중 운전을 피하라는 예시 문장입니다."),
    ],
)


class MockDrugLabel(DrugLabelProvider):
    def lookup(self, query: str, max_results: int = 3) -> list[DrugLabel]:
        return [MOCK_LABEL][:max_results] if "감기약" in query else []

"""식약처 약 설명서 조회 mock. '감기약'을 물으면 예시 약 하나를 돌려준다 (실제 약 정보가 아니다)."""

from collections.abc import Sequence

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


# 증상으로 약 찾기 mock (실제 약 정보가 아니다)
MOCK_SYMPTOM_LABELS = [
    DrugLabel(
        product_name="졸음방지정 (예시)",
        company_name="예시제약",
        source="mock 식약처",
        url="https://example.com/mock-drug-label/1",
        sections=[
            LabelSection("효능", "이 약은 졸음, 피로회복에 사용합니다."),
            LabelSection("주의사항", "음주 후에는 복용 전에 약사와 상의하라는 예시 문장입니다."),
        ],
    ),
    DrugLabel(
        product_name="두통진통정 (예시)",
        company_name="예시제약",
        source="mock 식약처",
        url="https://example.com/mock-drug-label/2",
        sections=[LabelSection("효능", "이 약은 두통, 치통, 생리통, 근육통, 관절통, 신경통, 발열에 사용합니다.")],
    ),
]


class MockDrugLabel(DrugLabelProvider):
    def lookup(self, query: str, max_results: int = 3, need: Sequence[str] = ()) -> list[DrugLabel]:
        # '종합감기정'으로도 찾는다 ('감기약'만 쓰면 증상으로 약 찾기로 가서 약 이름 질문을 시험할 수 없다)
        return [MOCK_LABEL][:max_results] if "감기약" in query or "종합감기정" in query else []

    def find_by_efficacy(self, term: str, max_results: int = 100) -> list[DrugLabel]:
        return [label for label in MOCK_SYMPTOM_LABELS if term in label.section("효능")][:max_results]

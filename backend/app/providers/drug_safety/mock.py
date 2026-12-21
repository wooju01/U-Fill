"""복용 주의 예시 자료 (MOCK_DRUG_DB=true, 테스트용). 실제 약 정보·기준이 아니다."""

from app.providers.drug_safety.base import DrugFact
from app.rules.intake_limits import Limit, Strength

_TABLET = ((1.0, "정"),)
_SYRUP = ((10.0, "mL"),)
_FACTS = [
    DrugFact("MOCK00001", "해열진통정 500mg (예시)", (Strength("아세트아미노펜", 500.0, _TABLET, "M1"),)),
    DrugFact(
        "MOCK00002",
        "종합감기시럽 (예시)",
        (Strength("아세트아미노펜", 320.0, _SYRUP, "M1"), Strength("클로르페니라민", 2.0, _SYRUP, "M2")),
    ),
    DrugFact("MOCK00003", "항응고정 (예시)", (Strength("와파린", 2.0, _TABLET, "M3"),)),
    DrugFact("MOCK00004", "소염진통정 (예시)", (Strength("아스피린", 500.0, _TABLET, "M4"),)),
    DrugFact("MOCK00005", "수면정 (예시)", (Strength("예시수면성분", 10.0, _TABLET, "M5"),), "향정"),
]


class MockDrugSafety:
    def find(self, insurance_code: str, item_code: str, name: str) -> DrugFact | None:
        return next((f for f in _FACTS if f.item_code == item_code or f.product_name == name), None)

    def limits(self) -> list[Limit]:
        return [
            Limit("아세트아미노펜", frozenset({"M1"}), parts=(("아세트아미노펜", 4000.0),)),
            Limit("예시수면성분", frozenset({"M5"}), days=28),
        ]

    def combo_taboos(self, item_code: str) -> list[dict]:
        if item_code == "MOCK00003":
            return [{"ingredient": "아스피린", "reason": "출혈 위험 (예시 데이터)", "products": []}]
        return []

    def efficacy_groups(self, item_code: str) -> list[str]:
        return ["해열진통제 (예시)"] if item_code in ("MOCK00001", "MOCK00002") else []

    def forget_failures(self) -> None:
        pass

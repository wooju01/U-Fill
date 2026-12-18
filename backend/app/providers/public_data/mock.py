"""공공데이터 mock. 모든 데이터는 예시이며 실제 약 정보가 아니다."""

from datetime import date
from difflib import SequenceMatcher

from app.providers.public_data.base import PublicDataClient
from app.rules.interaction_rules import InteractionRule
from app.schemas.drugs import DrugDetail, DrugKind, DrugSection
from app.schemas.foods import FoodCaution

_SRC = "mock"


def _sections(name: str) -> list[DrugSection]:
    """예시 항목 6개를 만든다."""
    return [
        DrugSection(section_type="효능", body=f"{name}의 효능 설명 자리입니다.", source=_SRC),
        DrugSection(section_type="사용법", body=f"{name}의 사용법 설명 자리입니다.", source=_SRC),
        DrugSection(section_type="주의사항", body=f"{name}의 주의사항 설명 자리입니다.", source=_SRC),
        DrugSection(section_type="상호작용", body=f"{name}의 상호작용 설명 자리입니다.", source=_SRC),
        DrugSection(section_type="부작용", body=f"{name}의 부작용 설명 자리입니다.", source=_SRC),
        DrugSection(section_type="보관법", body="실온(1~30℃)에 보관하는 예시 문장입니다.", source=_SRC),
    ]


def _drug(id_: int, kind: DrugKind, name: str, ingredients: list[str], group: str | None) -> DrugDetail:
    return DrugDetail(
        id=id_,
        kind=kind,
        product_name=name,
        company_name="예시제약",
        item_code=f"MOCK{id_:05d}",
        ingredients=ingredients,
        efficacy_group=group,
        sections=_sections(name),
        source=_SRC,
        updated_at=date(2026, 1, 1),
    )


MOCK_DRUGS: list[DrugDetail] = [
    _drug(1, "human", "해열진통정 500mg (예시)", ["아세트아미노펜"], "해열진통제"),
    _drug(2, "human", "종합감기시럽 (예시)", ["아세트아미노펜", "클로르페니라민"], "해열진통제"),
    _drug(3, "human", "항응고정 (예시)", ["와파린"], "항응고제"),
    _drug(4, "human", "소염진통정 (예시)", ["아스피린"], "소염진통제"),
    _drug(11, "animal", "반려견 구충정 (예시)", ["이버멕틴"], "구충제"),
    _drug(12, "animal", "반려묘 외부기생충 스팟온 (예시)", ["피프로닐"], "외부기생충약"),
    _drug(21, "supplement", "비타민C 1000 (예시)", ["비타민C"], "비타민"),
    _drug(22, "supplement", "오메가3 (예시)", ["EPA 및 DHA 함유 유지"], "오메가3"),
]

MOCK_FOOD_CAUTIONS: dict[int, list[FoodCaution]] = {
    1: [FoodCaution(food="술", caution="복용 중 음주는 간에 부담을 줄 수 있다는 예시 문장입니다.", source=_SRC)],
    3: [FoodCaution(food="비타민K가 많은 채소", caution="섭취량 변화가 약효에 영향을 줄 수 있다는 예시 문장입니다.", source=_SRC)],
    4: [FoodCaution(food="술", caution="위장 장애 위험이 커질 수 있다는 예시 문장입니다.", source=_SRC)],
}

MOCK_DUR_RULES: list[InteractionRule] = [
    InteractionRule("병용금기", "와파린", "아스피린", "출혈 위험이 커질 수 있는 조합입니다. (예시 데이터)", _SRC),
    InteractionRule("효능군중복", "해열진통제", "", "같은 효능군 약을 함께 먹으면 과량 복용 위험이 있습니다. (예시 데이터)", _SRC),
]


class MockPublicDataClient(PublicDataClient):
    def search_drugs(self, kind: DrugKind, query: str) -> list[DrugDetail]:
        q = query.strip()
        return [d for d in MOCK_DRUGS if d.kind == kind and (not q or q in d.product_name)]

    def get_drug(self, drug_id: int) -> DrugDetail | None:
        return next((d for d in MOCK_DRUGS if d.id == drug_id), None)

    def names_containing(self, kind: DrugKind, part: str, limit: int) -> list[str]:
        """제품명에 글자가 그대로 들어 있는 약 이름 (mock)."""
        return [d.product_name for d in MOCK_DRUGS if d.kind == kind and part and part in d.product_name][:limit]

    def names_starting(self, kind: DrugKind, prefix: str, limit: int) -> list[str]:
        """제품명이 이 글자로 시작하는 약 이름, 짧은 것부터 (mock)."""
        names = [d.product_name for d in MOCK_DRUGS if d.kind == kind and prefix and d.product_name.startswith(prefix)]
        return sorted(names, key=len)[:limit]

    def names_by_letters(self, kind: DrugKind, name: str, limit: int) -> list[str]:
        """자음·모음으로 쪼개 견줘 닮은 제품명 (mock)."""
        from app.repositories.drugs import closest_by_letters

        return closest_by_letters(name, [d.product_name for d in MOCK_DRUGS if d.kind == kind], limit)

    def ids_by_names(self, kind: DrugKind, names: list[str]) -> dict[str, int]:
        """약 이름 → 약 번호 (mock)."""
        from app.repositories.drugs import pick_ids

        return pick_ids(names, [(d.id, d.product_name) for d in MOCK_DRUGS if d.kind == kind])

    def similar_names(self, kind: DrugKind, name: str, limit: int) -> list[str]:
        """비슷한 제품명 (mock: 글자 비슷함 0.5 이상)."""
        scored = [
            (SequenceMatcher(None, name.strip(), d.product_name).ratio(), d.product_name)
            for d in MOCK_DRUGS
            if d.kind == kind
        ]
        return [n for score, n in sorted(scored, reverse=True) if score >= 0.5][:limit]

    def get_food_cautions(self, drug_id: int) -> list[FoodCaution]:
        return MOCK_FOOD_CAUTIONS.get(drug_id, [])

    def get_dur_rules(self) -> list[InteractionRule]:
        return list(MOCK_DUR_RULES)


# ─── 낱알식별 정보 mock (실제 약이 아닌 예시) ───
from app.providers.public_data.base import PillIdClient  # noqa: E402
from app.schemas.pill import PillIdentity  # noqa: E402

MOCK_PILLS = [
    PillIdentity(item_seq="900000001", item_name="해열진통정 500mg (예시)", entp_name="예시제약", print_front="EX", print_back="500",
                 drug_shape="장방형", color_front="하양", line_front="-", form_name="필름코팅정", chart="흰색의 장방형 필름코팅정"),
    PillIdentity(item_seq="900000002", item_name="소화캡슐 (예시)", entp_name="예시제약", print_front="SOHWA",
                 drug_shape="장방형", color_front="노랑", color_back="하양", form_name="경질캡슐", chart="상부 노랑, 하부 하양의 경질캡슐"),
    PillIdentity(item_seq="900000003", item_name="비타민연질캡슐 (예시)", entp_name="예시제약", print_front="VT",
                 drug_shape="타원형", color_front="주황", form_name="연질캡슐", chart="주황색의 타원형 연질캡슐"),
    PillIdentity(item_seq="900000004", item_name="무각인정 (예시)", entp_name="예시제약",
                 drug_shape="원형", color_front="하양", form_name="나정", chart="흰색의 원형 정제"),
]


class MockPillIdClient(PillIdClient):
    """예시 알약 4개를 한 페이지로 준다."""

    def fetch_page(self, page: int, rows: int = 500) -> tuple[int, list[PillIdentity]]:
        return len(MOCK_PILLS), (list(MOCK_PILLS) if page == 1 else [])

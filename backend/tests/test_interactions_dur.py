"""조합 경고(F08·F09)·복용 요약(F12)의 실제 판정: 우리 약 데이터 + 식약처 DUR (가짜 조회 함수로 확인)."""

from datetime import date, datetime

from app.rules.interaction_rules import MedItem, find_group_duplicates, find_taboo_hits
from app.schemas.drugs import DrugDetail
from app.schemas.medications import Medication
from app.services.interactions import NO_WARNING, DurLookups, check_interactions, judge
from app.services.summary import is_current


def _drug(id_: int, name: str, ingredients: list[str], code: str | None = "C", kind: str = "human") -> DrugDetail:
    return DrugDetail(
        id=id_, kind=kind, product_name=name, company_name=None, ingredients=ingredients,
        efficacy_group="약효분류(쓰지 않음)", item_code=code and f"{code}{id_}", sections=[],
        source="테스트", updated_at=date(2026, 1, 1),
    )


class _Drugs:
    def __init__(self, *drugs: DrugDetail) -> None:
        self.by_id = {d.id: d for d in drugs}

    def get_drug(self, drug_id: int) -> DrugDetail | None:
        return self.by_id.get(drug_id)


class _LLM:
    def generate(self, system: str, user: str) -> str:
        return f"설명: {user}"


WARFARIN = _drug(1, "와파린정", ["와파린나트륨"])
ITRA = _drug(2, "이트라정", ["이트라코나졸"])
TYLENOL = _drug(3, "타이레놀정500", ["아세트아미노펜"])
TYLENOL_ER = _drug(4, "타이레놀8시간이알서방정", ["아세트아미노펜"])
NO_CODE = _drug(5, "코드없는약", ["무엇"], code=None)
DOG = _drug(6, "반려견약", ["이버멕틴"], kind="animal")

TABOOS = {1: [{"ingredient": "이트라코나졸", "reason": "출혈 위험 증가", "products": ["스포라녹스"]}]}
GROUPS = {"C3": ["해열진통소염제"], "C4": ["해열진통소염제"]}


def _dur(fail: set[int] = frozenset()) -> DurLookups:
    def taboos(drug_id: int, code: str) -> list[dict]:
        if drug_id in fail:
            raise RuntimeError("DUR 오류")
        return TABOOS.get(drug_id, [])

    return DurLookups(taboos=taboos, efficacy=lambda code: GROUPS.get(code, []))


def test_taboo_hit_either_side_and_salt_names():
    items = [MedItem("이트라정", ("이트라코나졸",)), MedItem("와파린정", ("와파린나트륨",))]
    # 금기 목록이 두 번째 약에만 있어도 짝으로 찾는다 (염 이름은 포함 관계)
    hits = find_taboo_hits(items, [None, [{"ingredient": "이트라코나졸", "reason": "", "products": []}]])
    assert len(hits) == 1 and hits[0].item_a == "이트라정" and hits[0].ingredient_a == "이트라코나졸"
    assert find_taboo_hits(items, [None, None]) == []


def test_group_duplicates_need_two_drugs():
    items = [MedItem("A", ()), MedItem("B", ()), MedItem("C", ())]
    hits = find_group_duplicates(items, [["해열진통소염제"], ["해열진통소염제", "기타"], None])
    assert [(h.efficacy_group, h.item_names) for h in hits] == [("해열진통소염제", ("A", "B"))]


def test_judge_uses_dur_not_efficacy_class():
    j = judge(_Drugs(WARFARIN, ITRA, TYLENOL, TYLENOL_ER), _dur(), [1, 2, 3, 4])
    assert [(h.item_a, h.item_b) for h in j.contraindications] == [("와파린정", "이트라정")]
    assert j.contraindications[0].source == "식약처 DUR 병용금기"
    # 약효 분류(efficacy_group)가 같아도 DUR 효능군이 없는 약은 중복으로 보지 않는다
    assert [h.item_names for h in j.duplicates] == [("타이레놀정500", "타이레놀8시간이알서방정")]
    assert j.unchecked == []


def test_judge_reports_unchecked_drugs():
    j = judge(_Drugs(WARFARIN, ITRA, NO_CODE, DOG), _dur(fail={2}), [1, 2, 5, 6])
    # 조회 실패·품목기준코드 없음·동물용 약은 확인 못 한 약
    assert j.unchecked == ["이트라정", "코드없는약", "반려견약"]
    # 와파린 쪽 금기 목록으로는 여전히 찾는다
    assert len(j.contraindications) == 1


def test_judge_without_dur_settings_checks_nothing():
    j = judge(_Drugs(WARFARIN, ITRA), DurLookups(), [1, 2])
    assert j.contraindications == [] and j.unchecked == ["와파린정", "이트라정"]


def test_judge_missing_drug_in_summary_mode():
    j = judge(_Drugs(WARFARIN), _dur(), [1, 99], missing_ok=True)
    assert j.unchecked == ["약 번호 99"]


def test_check_interactions_explanation():
    res = check_interactions(_Drugs(WARFARIN, ITRA), _dur(), _LLM(), [1, 2])
    assert res.explanation.startswith("설명: 병용금기: 와파린정 + 이트라정")
    res = check_interactions(_Drugs(TYLENOL, NO_CODE), _dur(), _LLM(), [3, 5])
    assert res.explanation.startswith(NO_WARNING) and "코드없는약" in res.explanation
    assert res.unchecked == ["코드없는약"]


def _med(dispense_date: str = "", days_total: str = "") -> Medication:
    return Medication(id=1, profile_id="1", drug_name="약", dispense_date=dispense_date, days_total=days_total,
                      created_at=datetime(2026, 1, 1))


def test_is_current_only_within_days():
    today = date(2026, 12, 11)
    assert is_current(_med(), today)  # 직접 등록(조제일자 없음)
    assert is_current(_med("2026-12-05", "7"), today)  # 12/5~12/11
    assert not is_current(_med("20261204", "7"), today)  # 12/10에 끝남
    assert not is_current(_med("20230101", ""), today)  # 지난 처방
    assert not is_current(_med("날짜아님", "3"), today)


# ── 같은 성분 중복 ──


def test_base_ingredient_strips_salts_and_notes():
    from app.rules.interaction_rules import base_ingredient

    assert base_ingredient("리바록사반(미분화)") == "리바록사반"
    assert base_ingredient("나프록센나트륨") == "나프록센"
    assert base_ingredient("카페인무수물") == "카페인"
    assert base_ingredient("암로디핀베실산염") == "암로디핀"
    assert base_ingredient("나트륨") == "나트륨"  # 다 떼면 안 됨


def test_same_ingredient_finds_strengths_and_combination_products():
    from app.rules.interaction_rules import find_same_ingredients

    items = [
        MedItem("자렐토정10", ("리바록사반(미분화)",)),
        MedItem("자렐토정15", ("리바록사반",)),
        MedItem("게보린정", ("아세트아미노펜", "카페인무수물", "이소프로필안티피린")),
        MedItem("타이레놀정500", ("아세트아미노펜",)),
        MedItem("지르텍정", ("세티리진염산염",)),
        MedItem("씨잘정", ("레보세티리진염산염",)),  # 세티리진과 다른 성분
        MedItem("성분모름정", ()),
    ]
    hits = find_same_ingredients(items)
    assert [(h.ingredient, h.item_names) for h in hits] == [
        ("리바록사반", ("자렐토정10", "자렐토정15")),
        ("아세트아미노펜", ("게보린정", "타이레놀정500")),
    ]


def test_ingredients_from_name():
    from app.rules.interaction_rules import ingredients_from_name

    assert ingredients_from_name("자렐토정15밀리그램(리바록사반)") == ("리바록사반",)
    assert ingredients_from_name("게보린정(수출명:돌로린정)") == ()
    assert ingredients_from_name("엑스정(Rivaroxaban)") == ()


def test_judge_fills_missing_ingredients_from_dur_then_name():
    # 약 데이터에 성분이 비어 있으면 DUR 품목정보로, 그것도 없으면 제품명 괄호로 채운다
    xa10 = _drug(7, "자렐토정10밀리그램(리바록사반)", ["리바록사반(미분화)"])
    xa15 = _drug(8, "자렐토정15밀리그램(리바록사반)", [])  # DUR이 성분을 줌
    xa20 = _drug(9, "자렐토정20밀리그램(리바록사반)", [])  # DUR 실패 → 제품명 괄호
    asked: list[str] = []

    def ingredients(code: str) -> list[str]:
        asked.append(code)
        if code == "C9":
            raise RuntimeError("DUR 오류")
        return ["리바록사반(미분화)"]

    dur = DurLookups(taboos=lambda i, c: [], efficacy=lambda c: [], ingredients=ingredients)
    j = judge(_Drugs(xa10, xa15, xa20), dur, [7, 8, 9])
    assert sorted(asked) == ["C8", "C9"]  # 성분이 있는 약은 묻지 않는다
    assert [(h.ingredient, h.item_names) for h in j.same_ingredients] == [
        ("리바록사반", ("자렐토정10밀리그램(리바록사반)", "자렐토정15밀리그램(리바록사반)", "자렐토정20밀리그램(리바록사반)"))
    ]


def test_check_interactions_reports_same_ingredient():
    res = check_interactions(_Drugs(TYLENOL, TYLENOL_ER), _dur(), _LLM(), [3, 4])
    assert [(w.ingredient, w.drugs) for w in res.same_ingredients] == [("아세트아미노펜", ["타이레놀정500", "타이레놀8시간이알서방정"])]
    assert "같은 성분 중복(아세트아미노펜)" in res.explanation

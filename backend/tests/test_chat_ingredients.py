"""성분(2026-12-18): 허가정보·DUR에서 읽어 저장하고, 채팅 도구 자료에 '- 성분:' 줄로 넘긴다.
함께 찾은 다른 제품은 같은 약이 아니라고 분명히 적는다.

실측(E4B): 게보린정 성분 칸이 비어 '커피+게보린'에 카페인을, '타이레놀과 게보린 차이'에 성분 차이를 말하지 못함.
'같은 이름으로 찾은 다른 제품: 닥터베아제정'을 '닥터베아제정이라는 이름으로도 판매'로 말함.
"""

from datetime import date

from app.providers.drug_label.base import DrugLabel, LabelSection
from app.providers.drug_label.mfds import _dur_label, parse_permit, permit_ingredients
from app.providers.public_data.e_drug import FetchedDrug
from app.schemas.drugs import DrugDetail, DrugSection
from app.services.chat_tools.labels import OTHER_PRODUCTS, _label_result
from app.services.chat_tools.our_drugs import _our_drug_result
from app.services.drug_loader import label_to_fetched

_MATERIAL = (
    "총량 : 1정 중|성분명 : 아세트아미노펜|분량 : 300|단위 : 밀리그램|규격 : KP|성분정보 :|비고 :;"
    "총량 : |성분명 : 카페인무수물|분량 : 50|단위 : 밀리그램|규격 : KP|성분정보 :|비고 :"
)
_DOC = "<DOC><SECTION><ARTICLE title='1. 효능'><PARAGRAPH>두통</PARAGRAPH></ARTICLE></SECTION></DOC>"


def test_permit_ingredients_reads_material_name():
    assert permit_ingredients(_MATERIAL) == ("아세트아미노펜", "카페인무수물")
    assert permit_ingredients("") == () and permit_ingredients(None) == ()


def test_permit_label_and_saved_drug_carry_ingredients():
    data = {"body": {"items": [{"ITEM_NAME": "두통정", "ENTP_NAME": "가", "ITEM_SEQ": "1", "MATERIAL_NAME": _MATERIAL, "EE_DOC_DATA": _DOC}]}}
    label = parse_permit(data)[0]
    assert label.ingredients == ("아세트아미노펜", "카페인무수물")
    assert label_to_fetched(label).ingredients == ["아세트아미노펜", "카페인무수물"]


def test_dur_label_carries_ingredients():
    drug = FetchedDrug("2", "두통정", None, None, None, sections=[], ingredients=["아세트아미노펜"])
    assert _dur_label(drug).ingredients == ("아세트아미노펜",)


def test_label_result_has_ingredient_line_and_other_products_are_not_the_same_drug():
    first = DrugLabel("두통정", "가", "식약처 의약품 제품 허가정보", "u", [LabelSection("효능", "두통")], ingredients=("아세트아미노펜", "카페인무수물"))
    other = DrugLabel("닥터두통정", "나", "식약처 의약품 제품 허가정보", "u", [LabelSection("효능", "두통")])
    text = _label_result([first, other], "두통정 뭐야?").observation
    assert "- 성분: 아세트아미노펜, 카페인무수물" in text
    assert f"- {OTHER_PRODUCTS}: 닥터두통정" in text
    assert "같은 이름으로" not in text
    # e약은요처럼 성분이 없으면 줄을 넣지 않는다
    assert "성분:" not in _label_result([other], "닥터두통정 뭐야?").observation


def _drug(drug_id, name, ingredients=()):
    sections = [
        DrugSection(section_type=t, body=f"{name} {t}", source="식약처 e약은요")
        for t in ("효능", "사용법", "부작용", "주의사항")
    ]
    return DrugDetail(
        id=drug_id, kind="human", product_name=name, ingredients=list(ingredients),
        sections=sections, source="식약처 e약은요", updated_at=date(2026, 12, 18),
    )


def test_our_drug_result_has_ingredient_line_and_other_products_are_not_the_same_drug():
    text = _our_drug_result([_drug(1, "두통정", ["아세트아미노펜", "카페인무수물"]), _drug(2, "닥터두통정")], "두통정 뭐야?").observation
    assert "- 성분: 아세트아미노펜, 카페인무수물" in text
    assert f"- {OTHER_PRODUCTS}: 닥터두통정" in text
    assert "성분:" not in _our_drug_result([_drug(2, "닥터두통정")], "닥터두통정 뭐야?").observation

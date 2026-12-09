"""DUR 품목정보 파싱 (네트워크 없이)."""

from app.providers.public_data.dur import build_drug, detail_sentence, parse_class_name, parse_ingredients

ITEM = {
    "ITEM_SEQ": "195700013",
    "ITEM_NAME": "예시주사액 (예시)",
    "ENTP_NAME": "예시제약",
    "ETC_OTC_CODE": "전문의약품",
    "CLASS_NO": "[222]진해거담제",
    "MATERIAL_NAME": "에페드린염산염,,40,밀리그램,KP,/카페인,,10,밀리그램,KP,/에페드린염산염,,1,밀리그램,KP,",
    "STORAGE_METHOD": "차광한 밀봉용기, 실온(1～30℃)보관,",
    "VALID_TERM": "제조일로부터 36개월",
    "TYPE_NAME  ": "임부금기,첨가제주의",  # 실제 응답처럼 키 뒤에 공백
}


def test_parse_helpers():
    assert parse_ingredients(ITEM["MATERIAL_NAME"]) == ["에페드린염산염", "카페인"]
    assert parse_class_name("[222]진해거담제") == "진해거담제"
    assert parse_class_name("") is None


def test_detail_sentence():
    row = {"TYPE_NAME": "효능군중복", "INGR_NAME": "아세클로페낙", "EFFECT_NAME": "해열진통소염제",
           "SERS_NAME": "비스테로이드성 소염제", "PROHBT_CONTENT": None}
    s = detail_sentence(row)
    assert s.startswith("[효능군중복] 아세클로페낙 성분.") and "해열진통소염제" in s


def test_build_drug_sections():
    d = build_drug(ITEM, ["[임부금기] 에페드린 성분. 예시 내용"])
    assert d.ingredients == ["에페드린염산염", "카페인"] and d.efficacy_group == "진해거담제"
    assert d.etc_otc == "전문의약품"
    assert [s.section_type for s in d.sections] == ["효능", "주의사항", "보관법"]
    assert "진해거담제" in d.sections[0].body and "카페인" in d.sections[0].body
    assert d.sections[2].body == "차광한 밀봉용기, 실온(1～30℃)보관 제조일로부터 36개월"


def test_build_drug_without_details_uses_type_names():
    d = build_drug(ITEM, [])
    assert d.sections[1].body == "DUR 주의 유형: 임부금기, 첨가제주의."

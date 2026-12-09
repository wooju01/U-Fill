"""동물용 약 CSV 파싱 (DB 없이). 공공데이터 CSV처럼 cp949로 저장한 예시 파일을 쓴다."""

from app.providers.public_data.animal_csv import item_code, parse_csv, parse_ingredients

HEADER = "용도,허가번호,업종,품목명,성분명(국문),성분명(영문),허가일,업체명\n"
ROWS = [
    "동물용의약품,002-003,수입,예시펜젝트 20(예시),아목시실린+클라불란산,Amoxicillin+Clavulanic acid,1993-03-23,예시동물약품\n",
    "동물용의약품,002-003,제조,예시마이신(예시),바시트라신 아연,Zn-Bacitracin,1963-05-13,예시양행\n",
    "동물용의료기기,002-003,수입,예시초음파(예시),초음파영상진단장치,Ultrasound,2007-11-14,예시메디\n",
    "동물용의약외품,010-001,제조,예시소독제(예시),염화벤잘코늄,Benzalkonium chloride,2010-01-02,예시케어\n",
]


def test_parse_csv_cp949(tmp_path):
    path = tmp_path / "animal.csv"
    path.write_bytes((HEADER + "".join(ROWS)).encode("cp949"))
    drugs = parse_csv(path)

    # 의료기기는 빼고, 허가번호가 같아도 업종이 다르면 다른 약
    assert [d.item_code for d in drugs] == ["AN-P-I-002-003", "AN-P-M-002-003", "AN-Q-M-010-001"]
    first = drugs[0]
    assert first.product_name == "예시펜젝트 20(예시)"
    assert first.ingredients == ["아목시실린(Amoxicillin)", "클라불란산(Clavulanic acid)"]
    assert first.etc_otc == "동물용의약품"
    assert first.permit_status == "2023 허가 목록에 있음"
    assert first.updated_at.isoformat() == "1993-03-23"
    # 효능 문장은 만들지 않고 허가정보 항목 하나만
    assert [s.section_type for s in first.sections] == ["허가정보"]
    assert "성분: 아목시실린(Amoxicillin)" in first.sections[0].body


def test_helpers():
    assert parse_ingredients("기타영양공급약", "Mineral supplemental preparations") == [
        "기타영양공급약(Mineral supplemental preparations)"
    ]
    assert parse_ingredients("가+나", "A") == ["가", "나"]
    assert item_code({"용도": "동물용의약외품", "업종": "위탁제조판매", "허가번호": "001-001"}) == "AN-Q-C-001-001"


def test_animal_api_client(monkeypatch):
    from app.providers.public_data import animal_api

    old = animal_api.AnimalApiClient("https://api.example/api", "", "key", 5)
    assert old.url.endswith(animal_api.DEFAULT_PATH) and not old.is_latest
    new = animal_api.AnimalApiClient("https://api.example/api", "15112723/v1/uddi:x", "key", 5)
    assert new.is_latest

    # API 응답 행은 CSV와 같은 열 이름 → 같은 코드로 바뀐다. 의료기기는 뺀다
    rows = [
        {"용도": "동물용의약품", "허가번호": "002-003", "업종": "수입", "품목명": "예시펜젝트(예시)",
         "성분명(국문)": "아목시실린", "성분명(영문)": "Amoxicillin", "허가일": "1993-03-23", "업체명": "예시"},
        {"용도": "동물용의료기기", "허가번호": "002-003", "업종": "수입", "품목명": "예시기기(예시)",
         "성분명(국문)": "", "성분명(영문)": "", "허가일": None, "업체명": "예시"},
    ]
    monkeypatch.setattr(old, "fetch", lambda page, per_page, item_name: (rows, 2))
    assert [d.item_code for d in old.search_by_name("예시")] == ["AN-P-I-002-003"]

"""동물용 약: 농림축산검역본부 '동물용의약품등 품목 등록현황' CSV 읽기.

공공데이터포털에서 내려받은 CSV(cp949)를 FetchedDrug로 바꾼다.
열: 용도, 허가번호, 업종, 품목명, 성분명(국문), 성분명(영문), 허가일, 업체명
적응증·용법 정보는 없으므로 효능 문장은 만들지 않고 '허가정보' 항목 하나만 둔다.
"""

import csv
import io
from dataclasses import replace
from datetime import date
from pathlib import Path

from app.providers.public_data.e_drug import FetchedDrug
from app.schemas.drugs import DrugSection

SOURCE = "농림축산검역본부 동물용의약품 허가"

# 약으로 보는 용도 (동물용의료기기는 뺀다)
DRUG_USES = {"동물용의약품": "P", "동물용의약외품": "Q"}
# 업종 → 품목 코드에 쓰는 한 글자
BUSINESS_CODES = {"제조": "M", "수입": "I", "위탁제조판매": "C"}
# 허가 상태 (drugs.permit_status). 실제 취소 여부 자료는 없어서 '최신 허가 목록에 있는지'만 적는다
LISTED = "2023 허가 목록에 있음"
UNLISTED = "2023 허가 목록에 없음"


def read_rows(path: str | Path) -> list[dict[str, str]]:
    """CSV를 읽는다. 공공데이터 CSV는 보통 cp949, 혹시 UTF-8이면 그대로."""
    raw = Path(path).read_bytes()
    for enc in ("utf-8-sig", "cp949"):
        try:
            text = raw.decode(enc)
            break
        except UnicodeDecodeError:
            continue
    else:
        raise ValueError(f"CSV 인코딩을 알 수 없습니다: {path}")
    return [{k.strip(): (v or "").strip() for k, v in row.items()} for row in csv.DictReader(io.StringIO(text))]


def item_code(row: dict[str, str]) -> str:
    """DB에서 약을 구분하는 코드. 허가번호는 업종·용도마다 따로 매겨져서 셋을 합친다. 예: AN-P-I-002-003"""
    use = DRUG_USES[row["용도"]]
    biz = BUSINESS_CODES.get(row["업종"], "X")
    return f"AN-{use}-{biz}-{row['허가번호']}"


def parse_ingredients(korean: str, english: str) -> list[str]:
    """'아목시실린+클라불란산' + 'Amoxicillin+Clavulanic acid' → ['아목시실린(Amoxicillin)', ...]"""
    ko = [s.strip() for s in korean.split("+") if s.strip()]
    en = [s.strip() for s in english.split("+") if s.strip()]
    if len(ko) == len(en):
        return [k if k == e else f"{k}({e})" for k, e in zip(ko, en)]
    return ko or en


def _parse_date(value: str) -> date | None:
    try:
        return date.fromisoformat(value[:10])
    except ValueError:
        return None


def parse_row(row: dict[str, str]) -> FetchedDrug | None:
    """한 행 → FetchedDrug. 약이 아니거나(의료기기) 품목명이 없으면 None."""
    if row.get("용도") not in DRUG_USES or not row.get("품목명") or not row.get("허가번호"):
        return None
    ingredients = parse_ingredients(row.get("성분명(국문)", ""), row.get("성분명(영문)", ""))
    parts = [
        f"구분: {row['용도']}",
        f"성분: {', '.join(ingredients)}" if ingredients else None,
        f"업종: {row['업종']}" if row.get("업종") else None,
        f"허가번호: {row['허가번호']}",
        f"허가일: {row['허가일']}" if row.get("허가일") else None,
        f"업체: {row['업체명']}" if row.get("업체명") else None,
    ]
    body = ". ".join(p for p in parts if p) + "."
    return FetchedDrug(
        item_code=item_code(row),
        product_name=row["품목명"],
        company_name=row.get("업체명") or None,
        image_url=None,
        updated_at=_parse_date(row.get("허가일", "")),
        sections=[DrugSection(section_type="허가정보", body=body, source=SOURCE)],
        ingredients=ingredients,
        etc_otc=row["용도"],
    )


def parse_csv(path: str | Path, permit_status: str | None = LISTED) -> list[FetchedDrug]:
    """CSV 전체 → 약 목록. 같은 코드가 두 번 나오면 앞의 것을 쓴다. permit_status: 최신 허가 목록이면 LISTED."""
    seen: set[str] = set()
    drugs: list[FetchedDrug] = []
    for row in read_rows(path):
        d = parse_row(row)
        if d and d.item_code not in seen:
            seen.add(d.item_code)
            drugs.append(replace(d, permit_status=permit_status))
    return drugs

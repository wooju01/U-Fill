"""F01 개인 복약 목록 모델."""

import unicodedata
from datetime import datetime
from typing import Literal

from pydantic import BaseModel, Field, field_validator, model_validator

from app.schemas.common import ApiResponse

TimeSlot = Literal["아침", "점심", "저녁", "자기전"]


def _clean_dispense_date(v: str) -> str:
    """조제일자는 비우거나 YYYYMMDD 8자리 실제 날짜만 (타임라인 계산이 깨지지 않게)."""
    # 전각 숫자는 반각으로 돌린다 (그대로 두면 저장은 되고 타임라인 파싱은 실패한다)
    s = unicodedata.normalize("NFKC", v).strip()
    if not s:
        return s
    if len(s) != 8 or not s.isdigit():
        raise ValueError("조제일자는 YYYYMMDD 8자리 숫자로 입력하세요.")
    y, m, d = int(s[:4]), int(s[4:6]), int(s[6:8])
    try:
        datetime(y, m, d)
    except ValueError:
        raise ValueError("존재하지 않는 날짜입니다.")
    return s


def _clean_days_total(v: str) -> str:
    """총 투약일수는 비우거나 1~3650 사이 숫자만 (종료일 계산이 깨지지 않게)."""
    s = unicodedata.normalize("NFKC", v).strip()
    if not s:
        return s
    if not s.isdigit() or not 1 <= int(s) <= 3650:
        raise ValueError("총 투약일수는 1~3650 사이 숫자로 입력하세요.")
    return s


class MedicationCreate(BaseModel):
    # 카탈로그에서 고르면 drug_id, 이름만 직접 쓰면 product_name (둘 중 하나는 있어야 한다)
    drug_id: int | None = None
    product_name: str = Field(default="", max_length=300)
    time_slots: list[TimeSlot] = Field(min_length=1)
    memo: str | None = Field(default=None, max_length=200)
    dispense_date: str = Field(default="", max_length=20)
    days_total: str = Field(default="", max_length=20)

    @field_validator("dispense_date")
    @classmethod
    def _normalize_dispense_date(cls, v: str) -> str:
        return _clean_dispense_date(v)

    @field_validator("days_total")
    @classmethod
    def _normalize_days_total(cls, v: str) -> str:
        return _clean_days_total(v)

    @model_validator(mode="after")
    def _require_drug(self):
        name = unicodedata.normalize("NFKC", self.product_name).strip()
        if self.drug_id is None and not name:
            raise ValueError("약을 고르거나 이름을 직접 입력하세요.")
        self.product_name = name
        return self


class Medication(BaseModel):
    id: int
    profile_id: str
    # 가져온 약은 카탈로그에 없을 수 있어 비워 둔다 (조합경고·요약은 있는 것만 쓴다)
    drug_id: int | None = None
    drug_name: str = Field(max_length=300)
    # 가져온 약은 조제일자가 기준이라 시간대가 없을 수 있다
    time_slots: list[TimeSlot] = Field(default_factory=list)
    memo: str | None = Field(default=None, max_length=200)
    # 심평원 원본 11컬럼 (직접 등록은 비워 둔다)
    dispense_date: str = ""
    prescriber: str = ""
    dispenser: str = ""
    product_name: str = Field(default="", max_length=300)
    efficacy_class: str = ""
    ingredient_text: str = ""
    item_code: str = ""
    unit: str = ""
    dose_once: str = ""
    doses_daily: str = ""
    days_total: str = ""
    # 11컬럼 합친 값의 해시 (사용자별 중복 방지, 직접 등록은 없음)
    row_hash: str | None = None
    created_at: datetime


class MedicationListResponse(ApiResponse):
    profile_id: str
    items: list[Medication]


class MedicationResponse(ApiResponse):
    item: Medication


class MedicationImportRow(BaseModel):
    """가져오기 한 행. 제품명만 필수, 나머지는 빈 문자열 허용. 길이 상한은 DB 컬럼과 같다."""

    dispense_date: str = Field(default="", max_length=20)
    prescriber: str = Field(default="", max_length=200)
    dispenser: str = Field(default="", max_length=200)
    # 빈 제품명은 요청 전체를 막지 않고 skipped로 돌려준다
    product_name: str = Field(default="", max_length=300)
    efficacy_class: str = Field(default="", max_length=200)
    ingredient_text: str = Field(default="", max_length=500)
    item_code: str = Field(default="", max_length=50)
    unit: str = Field(default="", max_length=20)
    dose_once: str = Field(default="", max_length=50)
    doses_daily: str = Field(default="", max_length=20)
    days_total: str = Field(default="", max_length=20)

    @field_validator("days_total")
    @classmethod
    def _days_total_policy(cls, v: str) -> str:
        return _clean_days_total(v)


class MedicationImportRequest(BaseModel):
    rows: list[MedicationImportRow] = Field(min_length=1, max_length=500)


class MedicationImportResponse(ApiResponse):
    """가져오기 결과. skipped는 빈 제품명 행 번호, duplicates는 이미 있던 제품명."""

    items: list[Medication]
    skipped: list[int] = []
    duplicates: list[str] = []

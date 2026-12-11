"""F01 개인 복약 목록 모델."""

import unicodedata
from datetime import datetime
from typing import Literal

from pydantic import BaseModel, Field, field_validator, model_validator

from app.schemas.care_visits import CareVisit, CareVisitImportRow
from app.schemas.common import ApiResponse, clean_days_total, clean_dispense_date

TimeSlot = Literal["아침", "점심", "저녁", "자기전"]


# 예전 이름 호환 (검사 본문은 common에 있다)
def _clean_dispense_date(v: str) -> str:
    return clean_dispense_date(v)


def _clean_days_total(v: str) -> str:
    return clean_days_total(v)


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
    # 심평원 PDF 투약 행의 처방/조제 구분 (예: 외래·처방조제). 직접 등록·엑셀은 빈값
    origin: str = ""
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


class MedicationDeleteResponse(ApiResponse):
    deleted_id: int


class MedicationDateDeleteResponse(ApiResponse):
    """일자 단위 삭제 결과. 메모는 있으면 지우고 없으면 False."""

    deleted_meds: int
    deleted_visits: int
    deleted_memo: bool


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


class MedicationImportPdfRow(BaseModel):
    """심평원 내 진료정보 열람(PDF 처방조제정보) 1행. 엑셀 11컬럼과 달리 약효분류·약품코드·단위가 없다."""

    dispense_date: str = Field(default="", max_length=20)
    institution: str = Field(default="", max_length=200)
    origin: str = Field(default="", max_length=20)  # 처방/조제 구분 (예: 외래·처방조제)
    product_name: str = Field(default="", max_length=300)
    ingredient_text: str = Field(default="", max_length=500)
    dose_once: str = Field(default="", max_length=50)
    doses_daily: str = Field(default="", max_length=20)
    days_total: str = Field(default="", max_length=20)

    @field_validator("dispense_date")
    @classmethod
    def _dispense_date_policy(cls, v: str) -> str:
        # PDF는 대시형(YYYY-MM-DD)으로 오므로 숫자만 남기고 기존 검사를 탄다
        return _clean_dispense_date("".join(ch for ch in v if ch.isdigit()))

    @field_validator("days_total")
    @classmethod
    def _days_total_policy(cls, v: str) -> str:
        return _clean_days_total(v)


class MedicationImportPdfRequest(BaseModel):
    """PDF 가져오기. 투약 행과 진료 행을 함께 받는다."""

    doses: list[MedicationImportPdfRow] = Field(default_factory=list, max_length=500)
    visits: list[CareVisitImportRow] = Field(default_factory=list, max_length=500)
    # 민감정보 수집·이용 동의서 버전 (frontend 동의 체크박스). services.consents와 같은 값이어야 한다
    consent_version: str = Field(default="", max_length=20)

    @model_validator(mode="after")
    def _require_any_row(self):
        if not self.doses and not self.visits:
            raise ValueError("저장할 행이 없습니다.")
        if not self.consent_version.strip():
            raise ValueError("민감정보 수집·이용에 동의해야 저장할 수 있습니다.")
        return self


class MedicationImportPdfResponse(ApiResponse):
    """PDF 가져오기 결과. 투약·진료를 따로 보고한다."""

    dose_items: list[Medication] = []
    dose_skipped: list[int] = []
    dose_duplicates: list[str] = []
    visit_items: list[CareVisit] = []
    visit_skipped: list[int] = []
    visit_duplicates: list[str] = []

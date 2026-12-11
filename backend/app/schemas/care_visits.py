"""심평원 내 진료정보 열람(PDF 기본진료정보) 모델. 금액·일수는 화면 표시용 문자열로 둔다."""

from datetime import datetime

from pydantic import BaseModel, Field, field_validator

from app.schemas.common import ApiResponse, clean_dispense_date


class CareVisit(BaseModel):
    id: int
    profile_id: str
    visit_date: str = ""
    institution: str = Field(default="", max_length=200)
    department: str = Field(default="", max_length=100)
    visit_type: str = Field(default="", max_length=20)
    disease_code: str = Field(default="", max_length=50)
    disease_name: str = Field(default="", max_length=300)
    visit_days: str = Field(default="", max_length=20)
    total_cost: str = Field(default="", max_length=50)
    benefit_amount: str = Field(default="", max_length=50)
    self_cost: str = Field(default="", max_length=50)
    row_hash: str | None = None
    created_at: datetime


class CareVisitImportRow(BaseModel):
    """진료 1행. 날짜·기관·상병명만 있으면 받고 나머지는 빈 문자열 허용."""

    visit_date: str = Field(default="", max_length=20)
    institution: str = Field(default="", max_length=200)
    department: str = Field(default="", max_length=100)
    visit_type: str = Field(default="", max_length=20)
    disease_code: str = Field(default="", max_length=50)
    disease_name: str = Field(default="", max_length=300)
    visit_days: str = Field(default="", max_length=20)
    total_cost: str = Field(default="", max_length=50)
    benefit_amount: str = Field(default="", max_length=50)
    self_cost: str = Field(default="", max_length=50)

    @field_validator("visit_date")
    @classmethod
    def _visit_date_policy(cls, v: str) -> str:
        # PDF는 대시형(YYYY-MM-DD)으로 오므로 숫자만 남기고 기존 검사를 탄다
        return clean_dispense_date("".join(ch for ch in v if ch.isdigit()))


class CareVisitCreate(BaseModel):
    """진찰 1건 직접 등록. 날짜·기관·상병은 다 있어야 한다."""

    visit_date: str = Field(default="", max_length=20)
    institution: str = Field(default="", max_length=200)
    department: str = Field(default="", max_length=100)
    visit_type: str = Field(default="", max_length=20)
    disease_code: str = Field(default="", max_length=50)
    disease_name: str = Field(default="", max_length=300)
    visit_days: str = Field(default="", max_length=20)

    @field_validator("visit_date")
    @classmethod
    def _visit_date_policy(cls, v: str) -> str:
        digits = "".join(ch for ch in v if ch.isdigit())
        if not digits:
            raise ValueError("진찰일자를 입력하세요.")
        return clean_dispense_date(digits)


class CareVisitResponse(ApiResponse):
    item: CareVisit


class CareVisitDeleteResponse(ApiResponse):
    deleted_id: int


class CareVisitImportResponse(ApiResponse):
    """가져오기 결과. skipped는 빈 상병명·기관 행 번호, duplicates는 이미 있던 상병명."""

    items: list[CareVisit] = []
    skipped: list[int] = []
    duplicates: list[str] = []


class CareVisitListResponse(ApiResponse):
    profile_id: str
    items: list[CareVisit]

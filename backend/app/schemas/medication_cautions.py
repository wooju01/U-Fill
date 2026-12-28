"""내 정보 '복용 주의' 모델: 최근 한 달 동안 먹은 약에서 확인할 점."""

from datetime import date
from typing import Literal

from pydantic import BaseModel

from app.schemas.common import ApiResponse

# 하루 용량 초과 / 오래 복용 / 마약류 / 같은 성분 중복 / 병용금기 / 효능군 중복
CautionType = Literal["over_dose", "long_use", "narcotic", "same_ingredient", "taboo", "same_efficacy"]


class CautionCase(BaseModel):
    """해당하는 약과 날. 중복은 날마다 겹친 약이 달라 여러 개일 수 있다."""

    drugs: list[str]
    # 날짜 없는 직접 등록만 있으면 비어 있음
    first_date: date | None = None
    last_date: date | None = None


class Caution(BaseModel):
    type: CautionType
    title: str  # '하루 용량 · 아세트아미노펜'
    cases: list[CautionCase]
    message: str
    basis: str = ""  # 견준 값: '하루 4,500mg · 기준 4,000mg'
    source: str


class UncheckedDrug(BaseModel):
    name: str
    reason: str


class MedicationCautionsResponse(ApiResponse):
    first_date: date
    last_date: date
    med_count: int  # 이 기간에 먹은 약 수 (같은 제품은 하나)
    cautions: list[Caution]
    # 확인하지 못한 약과 이유 (경고가 없어도 이 약들은 확인 전)
    unchecked: list[UncheckedDrug] = []
    # 식약처 자료를 받는 중인 약 (화면이 잠시 뒤 다시 부른다)
    pending: list[str] = []
    # 식약처에 하루 용량·투여기간 기준이 없는 약 ('안전'하다는 뜻이 아님)
    no_limit: list[str] = []

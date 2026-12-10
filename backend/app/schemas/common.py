"""공통 응답 모델: 안내 문구와 표준 오류 형식."""

import unicodedata
from datetime import datetime
from typing import Any

from pydantic import BaseModel

# 모든 화면·API 응답에 들어가는 안내 문구
DISCLAIMER = (
    "이 정보는 의학적 조언이 아닌 일반 정보 제공 목적입니다. "
    "약의 복용·중단·변경은 반드시 의사 또는 약사와 상담하세요."
)


class ApiResponse(BaseModel):
    """모든 성공 응답의 부모 모델. disclaimer 필드를 항상 포함한다."""

    disclaimer: str = DISCLAIMER


class ErrorResponse(BaseModel):
    """표준 오류 응답."""

    code: str
    message: str
    status: int
    request_id: str
    details: Any = None


def clean_dispense_date(v: str) -> str:
    """조제일자·진료시작일은 비우거나 YYYYMMDD 8자리 실제 날짜만 (타임라인 계산이 깨지지 않게)."""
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


def clean_days_total(v: str) -> str:
    """총 투약일수는 비우거나 1~3650 사이 숫자만 (종료일 계산이 깨지지 않게)."""
    s = unicodedata.normalize("NFKC", v).strip()
    if not s:
        return s
    if not s.isdigit() or not 1 <= int(s) <= 3650:
        raise ValueError("총 투약일수는 1~3650 사이 숫자로 입력하세요.")
    return s

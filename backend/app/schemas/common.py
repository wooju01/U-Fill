"""공통 응답 모델: 안내 문구와 표준 오류 형식."""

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

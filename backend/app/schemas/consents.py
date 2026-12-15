"""민감정보 수집·이용 동의 기록 모델."""

from datetime import datetime

from pydantic import BaseModel, Field

from app.schemas.common import ApiResponse


class PrivacyConsent(BaseModel):
    id: int
    user_id: str
    consent_key: str = Field(default="", max_length=50)
    version: str = Field(default="", max_length=20)
    agreed_at: datetime
    created_at: datetime


class ConsentStatus(ApiResponse):
    """동의서 하나: 지금 버전·제목·전문과 이 사용자가 지금 버전에 동의했는지."""

    key: str
    version: str
    title: str
    text: str
    agreed: bool


class ConsentAgreeRequest(BaseModel):
    # 화면이 보여 준 동의서 버전. 그사이 동의서가 바뀌었으면 422
    version: str = Field(min_length=1, max_length=20)


class ConsentWithdrawResponse(ApiResponse):
    """동의 철회 결과. 동의 기록과 저장된 진료·투약 정보를 함께 지운다."""

    key: str
    agreed: bool = False
    deleted_medications: int = 0
    deleted_visits: int = 0

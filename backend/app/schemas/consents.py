"""민감정보 수집·이용 동의 기록 모델."""

from datetime import datetime

from pydantic import BaseModel, Field


class PrivacyConsent(BaseModel):
    id: int
    profile_id: str
    consent_key: str = Field(default="", max_length=50)
    version: str = Field(default="", max_length=20)
    agreed_at: datetime
    created_at: datetime

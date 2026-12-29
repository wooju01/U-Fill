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


class ConsentForm(BaseModel):
    """동의서 전문 한 버전. DB(consent_forms)가 출처이며 버전별로 행을 쌓는다."""

    key: str
    version: str = Field(default="", max_length=20)
    title: str = Field(default="", max_length=200)
    intro: str = Field(default="")  # 전문 위에 크게 띄우는 한 줄 요약
    text: str = Field(default="")  # 접어서 보여주는 본문 전문
    caution_key: str = Field(default="")  # 빨간 강조 주의점 제목
    caution_text: str = Field(default="")  # 빨간 강조 주의점 내용


class ConsentStatus(ApiResponse):
    """동의서 하나: 지금 버전·제목·요약·전문·주의점과 이 사용자가 지금 버전에 동의했는지."""

    key: str
    version: str
    title: str
    intro: str = ""
    text: str = ""
    caution_key: str = ""
    caution_text: str = ""
    agreed: bool


class ConsentAgreeRequest(BaseModel):
    # 화면이 보여 준 동의서 버전. 그사이 동의서가 바뀌었으면 422
    version: str = Field(min_length=1, max_length=20)


class ConsentWithdrawResponse(ApiResponse):
    """동의 철회 결과. 동의 기록과 저장된 진료·투약 정보, 채팅·알약·약봉투 검색에 올린 사진을 함께 지운다."""

    key: str
    agreed: bool = False
    deleted_medications: int = 0
    deleted_visits: int = 0
    deleted_chat_photos: int = 0
    deleted_analysis_photos: int = 0

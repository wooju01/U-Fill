"""F07 AI 채팅 모델. 대화 기록은 서버에 저장하지 않고 클라이언트가 매번 보낸다."""

from typing import Literal

from pydantic import BaseModel, Field, field_validator

from app.schemas.common import ApiResponse
from app.schemas.drugs import DrugKind, SectionType


class ChatMessage(BaseModel):
    role: Literal["user", "assistant"]
    content: str = Field(min_length=1, max_length=2000)


class ChatRequest(BaseModel):
    # 지난 대화 + 이번 질문 (마지막은 반드시 user)
    messages: list[ChatMessage] = Field(min_length=1, max_length=20)

    @field_validator("messages")
    @classmethod
    def last_is_user(cls, v: list[ChatMessage]) -> list[ChatMessage]:
        if v[-1].role != "user":
            raise ValueError("마지막 메시지는 사용자 질문이어야 합니다.")
        return v


class ChatSource(BaseModel):
    """답변 근거로 쓴 약 정보."""

    drug_id: int
    kind: DrugKind
    product_name: str
    section_type: SectionType
    source: str


class WebSource(BaseModel):
    """답변 근거로 쓴 웹 검색 결과 (확인되지 않은 정보)."""

    title: str
    url: str


class ChatResponse(ApiResponse):
    reply: str
    sources: list[ChatSource]
    # 우리 약 데이터에 근거가 없어 웹 검색으로 보충했을 때만 채워진다
    web_sources: list[WebSource] = []
    # 에이전트가 이번 답변에 쓴 도구 이름 (화면 표시용)
    tools_used: list[str] = []
    # true면 규칙이 응급 표현을 감지해 AI 대신 고정 안내를 돌려준 것
    emergency: bool

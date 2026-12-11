"""F07 AI 채팅 대화 기록 모델 (대화방·말). 다른 기기에서 로그인해도 같은 대화를 본다."""

from datetime import datetime
from typing import Any, Literal

from pydantic import BaseModel, Field, field_validator

from app.schemas.common import ApiResponse

ChatRole = Literal["user", "assistant"]
# pending: 서버가 답을 만드는 중 / done: 끝남 / error: 실패하거나 서버가 다시 켜져 중단됨
ChatStatus = Literal["pending", "done", "error"]

# 대화방 제목 최대 길이 (chat_conversations.title)
TITLE_MAX = 100


class Conversation(BaseModel):
    id: int
    user_id: int
    title: str
    created_at: datetime
    updated_at: datetime
    answering: bool = False  # 서버가 지금 이 대화방의 답을 만드는 중 (목록에 '답변 중' 표시)
    waiting: bool = False  # 다른 대화방의 답이 끝나기를 기다리는 중 (목록에 '답변 대기 중' 표시)


class StoredMessage(BaseModel):
    id: int
    conversation_id: int
    role: ChatRole
    content: str
    status: ChatStatus
    # 화면에 다시 그릴 것: 근거 카드·단계·이름 제안·응급 여부 (ChatResponse에서 reply를 뺀 나머지)
    extra: dict[str, Any] | None = None
    created_at: datetime


class ConversationList(ApiResponse):
    items: list[Conversation]


class ConversationDetail(ApiResponse):
    conversation: Conversation
    messages: list[StoredMessage]


class ConversationDeleted(ApiResponse):
    id: int


class ConversationRename(BaseModel):
    """대화 제목 바꾸기 (사용자가 직접 짓는 제목). 앞뒤 공백·줄바꿈은 정리하고, 비면 안 된다."""

    title: str = Field(max_length=TITLE_MAX * 2)

    @field_validator("title")
    @classmethod
    def clean_title(cls, v: str) -> str:
        title = " ".join(v.split())
        if not title:
            raise ValueError("제목을 입력해 주세요.")
        if len(title) > TITLE_MAX:
            raise ValueError(f"제목은 {TITLE_MAX}자까지 쓸 수 있어요.")
        return title


class ConversationRenamed(ApiResponse):
    conversation: Conversation

"""F07 AI 채팅 대화 기록 저장소: 인터페이스 + 메모리(mock) 구현 + SQL 구현.

답은 만드는 동안 pending으로 먼저 넣고, 끝나면 finish_message로 내용·근거를 채운다.
서버가 다시 켜지면 만들던 답은 이어 갈 수 없으므로 fail_pending으로 error로 바꾼다.
대화방은 사용자 것만 보이게, 모든 조회·삭제에 user_id를 함께 받는다.
채팅에 올린 사진(보기용으로 줄인 JPEG)은 사진을 보낸 사용자 말 하나에 한 장, 대화방을 지우면 함께 지워진다.
"""

import threading
from datetime import datetime, timezone
from typing import Any, Protocol

from sqlalchemy import delete, select, update
from sqlalchemy.orm import Session

from app.db.models import ChatConversation as DbConversation
from app.db.models import ChatPhoto as DbPhoto
from app.db.models import ChatMessage as DbMessage
from app.schemas.chat_history import TITLE_MAX, ChatRole, ChatStatus, Conversation, StoredMessage

# 대화 목록 최대 개수
LIST_LIMIT = 100
# 서버가 다시 켜져 끊긴 답에 넣는 안내
INTERRUPTED_REPLY = "답변을 만드는 중에 서버가 다시 시작돼 중단됐어요. 다시 물어봐 주세요."


def make_title(question: str) -> str:
    """첫 질문으로 대화방 제목을 만든다 (줄바꿈·연속 공백 정리, 길면 자름)."""
    title = " ".join(question.split())
    return title if len(title) <= TITLE_MAX else title[: TITLE_MAX - 1] + "…"


class ChatHistoryRepository(Protocol):
    def create_conversation(self, user_id: int, title: str) -> Conversation: ...
    def list_conversations(self, user_id: int, limit: int = LIST_LIMIT) -> list[Conversation]: ...
    def get_conversation(self, user_id: int, conversation_id: int) -> Conversation | None: ...
    def delete_conversation(self, user_id: int, conversation_id: int) -> bool: ...
    def delete_all_user(self, user_id: int) -> int: ...
    def rename_conversation(self, user_id: int, conversation_id: int, title: str) -> Conversation | None: ...
    def add_message(
        self, conversation_id: int, role: ChatRole, content: str, status: ChatStatus = "done",
        extra: dict[str, Any] | None = None,
    ) -> StoredMessage: ...
    def list_messages(self, conversation_id: int) -> list[StoredMessage]: ...
    def get_message(self, message_id: int) -> StoredMessage | None: ...
    def finish_message(self, message_id: int, content: str, status: ChatStatus, extra: dict[str, Any] | None) -> None: ...
    def fail_pending(self) -> int: ...
    def save_photo(self, message_id: int, data: bytes, mime: str = "image/jpeg") -> None: ...
    def get_photo(self, user_id: int, message_id: int) -> tuple[bytes, str] | None: ...
    def delete_user_photos(self, user_id: int) -> int: ...


def _now() -> datetime:
    return datetime.now(timezone.utc)


class InMemoryChatHistoryRepository:
    """mock 저장소. 서버를 재시작하면 초기화된다. 답을 만드는 백그라운드 작업과 요청이 함께 쓰므로 잠금을 건다."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._conversations: dict[int, Conversation] = {}
        self._messages: dict[int, StoredMessage] = {}
        # 사용자 말 번호 → (사진, 형식). 말이 지워지면 함께 버린다
        self._photos: dict[int, tuple[bytes, str]] = {}

    def create_conversation(self, user_id: int, title: str) -> Conversation:
        with self._lock:
            now = _now()
            conv = Conversation(
                id=max(self._conversations, default=0) + 1, user_id=user_id, title=make_title(title),
                created_at=now, updated_at=now,
            )
            self._conversations[conv.id] = conv
            return conv

    def list_conversations(self, user_id: int, limit: int = LIST_LIMIT) -> list[Conversation]:
        with self._lock:
            mine = [c for c in self._conversations.values() if c.user_id == user_id]
        return sorted(mine, key=lambda c: (c.updated_at, c.id), reverse=True)[:limit]

    def get_conversation(self, user_id: int, conversation_id: int) -> Conversation | None:
        conv = self._conversations.get(conversation_id)
        return conv if conv and conv.user_id == user_id else None

    def delete_conversation(self, user_id: int, conversation_id: int) -> bool:
        with self._lock:
            conv = self._conversations.get(conversation_id)
            if not conv or conv.user_id != user_id:
                return False
            del self._conversations[conversation_id]
            for mid in [m.id for m in self._messages.values() if m.conversation_id == conversation_id]:
                del self._messages[mid]
                self._photos.pop(mid, None)
            return True

    def delete_all_user(self, user_id: int) -> int:
        with self._lock:
            gone = {c.id for c in self._conversations.values() if c.user_id == user_id}
            for cid in gone:
                del self._conversations[cid]
            for mid in [m.id for m in self._messages.values() if m.conversation_id in gone]:
                del self._messages[mid]
                self._photos.pop(mid, None)
            return len(gone)

    def rename_conversation(self, user_id: int, conversation_id: int, title: str) -> Conversation | None:
        # 이름만 바꾼 것은 새 대화가 아니라서 목록 순서(updated_at)는 그대로 둔다
        with self._lock:
            conv = self._conversations.get(conversation_id)
            if not conv or conv.user_id != user_id:
                return None
            conv = conv.model_copy(update={"title": title})
            self._conversations[conversation_id] = conv
            return conv

    def add_message(
        self, conversation_id: int, role: ChatRole, content: str, status: ChatStatus = "done",
        extra: dict[str, Any] | None = None,
    ) -> StoredMessage:
        with self._lock:
            now = _now()
            msg = StoredMessage(
                id=max(self._messages, default=0) + 1, conversation_id=conversation_id, role=role,
                content=content, status=status, extra=extra, created_at=now,
            )
            self._messages[msg.id] = msg
            conv = self._conversations.get(conversation_id)
            if conv:
                self._conversations[conversation_id] = conv.model_copy(update={"updated_at": now})
            return msg

    def list_messages(self, conversation_id: int) -> list[StoredMessage]:
        with self._lock:
            return sorted((m for m in self._messages.values() if m.conversation_id == conversation_id), key=lambda m: m.id)

    def get_message(self, message_id: int) -> StoredMessage | None:
        return self._messages.get(message_id)

    def finish_message(self, message_id: int, content: str, status: ChatStatus, extra: dict[str, Any] | None) -> None:
        with self._lock:
            msg = self._messages.get(message_id)
            if msg:  # 그 사이 대화방을 지웠으면 아무것도 하지 않는다
                self._messages[message_id] = msg.model_copy(update={"content": content, "status": status, "extra": extra})

    def fail_pending(self) -> int:
        with self._lock:
            pending = [m for m in self._messages.values() if m.status == "pending"]
            for m in pending:
                self._messages[m.id] = m.model_copy(update={"content": INTERRUPTED_REPLY, "status": "error"})
            return len(pending)

    def save_photo(self, message_id: int, data: bytes, mime: str = "image/jpeg") -> None:
        with self._lock:
            if message_id in self._messages:
                self._photos[message_id] = (data, mime)

    def get_photo(self, user_id: int, message_id: int) -> tuple[bytes, str] | None:
        msg = self._messages.get(message_id)
        if msg is None or self.get_conversation(user_id, msg.conversation_id) is None:
            return None
        return self._photos.get(message_id)

    def delete_user_photos(self, user_id: int) -> int:
        with self._lock:
            mine = {c.id for c in self._conversations.values() if c.user_id == user_id}
            gone = [mid for mid in self._photos if self._messages[mid].conversation_id in mine]
            for mid in gone:
                del self._photos[mid]
            return len(gone)


def _conversation(row: DbConversation) -> Conversation:
    return Conversation(id=row.id, user_id=row.user_id, title=row.title, created_at=row.created_at, updated_at=row.updated_at)


def _message(row: DbMessage) -> StoredMessage:
    return StoredMessage(
        id=row.id, conversation_id=row.conversation_id, role=row.role, content=row.content or "",
        status=row.status, extra=row.extra, created_at=row.created_at,
    )


class SqlChatHistoryRepository:
    """chat_conversations · chat_messages 테이블 저장소. 쓰기마다 커밋한다 (백그라운드 작업이 따로 세션을 연다)."""

    def __init__(self, session: Session) -> None:
        self.session = session

    def create_conversation(self, user_id: int, title: str) -> Conversation:
        row = DbConversation(user_id=user_id, title=make_title(title))
        self.session.add(row)
        self.session.commit()
        self.session.refresh(row)
        return _conversation(row)

    def list_conversations(self, user_id: int, limit: int = LIST_LIMIT) -> list[Conversation]:
        rows = self.session.scalars(
            select(DbConversation)
            .where(DbConversation.user_id == user_id)
            .order_by(DbConversation.updated_at.desc(), DbConversation.id.desc())
            .limit(limit)
        )
        return [_conversation(r) for r in rows]

    def get_conversation(self, user_id: int, conversation_id: int) -> Conversation | None:
        row = self.session.get(DbConversation, conversation_id)
        return _conversation(row) if row and row.user_id == user_id else None

    def delete_conversation(self, user_id: int, conversation_id: int) -> bool:
        # 말은 FK ON DELETE CASCADE로 함께 지워진다
        result = self.session.execute(
            delete(DbConversation).where(DbConversation.id == conversation_id, DbConversation.user_id == user_id)
        )
        self.session.commit()
        return result.rowcount > 0

    def delete_all_user(self, user_id: int) -> int:
        # 말은 FK ON DELETE CASCADE로 함께 지워진다
        result = self.session.execute(
            delete(DbConversation).where(DbConversation.user_id == user_id)
        )
        self.session.commit()
        return result.rowcount or 0

    def rename_conversation(self, user_id: int, conversation_id: int, title: str) -> Conversation | None:
        # 이름만 바꾼 것은 새 대화가 아니라서 목록 순서(updated_at)는 그대로 둔다
        row = self.session.scalar(
            select(DbConversation).where(DbConversation.id == conversation_id, DbConversation.user_id == user_id)
        )
        if row is None:
            return None
        row.title = title
        self.session.commit()
        return _conversation(row)

    def add_message(
        self, conversation_id: int, role: ChatRole, content: str, status: ChatStatus = "done",
        extra: dict[str, Any] | None = None,
    ) -> StoredMessage:
        row = DbMessage(conversation_id=conversation_id, role=role, content=content, status=status, extra=extra)
        self.session.add(row)
        self.session.execute(
            update(DbConversation).where(DbConversation.id == conversation_id).values(updated_at=_now())
        )
        self.session.commit()
        self.session.refresh(row)
        return _message(row)

    def list_messages(self, conversation_id: int) -> list[StoredMessage]:
        rows = self.session.scalars(
            select(DbMessage).where(DbMessage.conversation_id == conversation_id).order_by(DbMessage.id)
        )
        return [_message(r) for r in rows]

    def get_message(self, message_id: int) -> StoredMessage | None:
        row = self.session.get(DbMessage, message_id)
        return _message(row) if row else None

    def finish_message(self, message_id: int, content: str, status: ChatStatus, extra: dict[str, Any] | None) -> None:
        # 그 사이 대화방을 지웠으면 바뀌는 행이 없다
        self.session.execute(
            update(DbMessage).where(DbMessage.id == message_id).values(content=content, status=status, extra=extra)
        )
        self.session.commit()

    def fail_pending(self) -> int:
        result = self.session.execute(
            update(DbMessage).where(DbMessage.status == "pending").values(content=INTERRUPTED_REPLY, status="error")
        )
        self.session.commit()
        return result.rowcount

    def save_photo(self, message_id: int, data: bytes, mime: str = "image/jpeg") -> None:
        self.session.add(DbPhoto(message_id=message_id, data=data, mime=mime))
        self.session.commit()

    def get_photo(self, user_id: int, message_id: int) -> tuple[bytes, str] | None:
        # 사진을 보낸 말이 이 사용자의 대화방에 있을 때만 (남의 사진은 없는 것처럼)
        row = self.session.execute(
            select(DbPhoto.data, DbPhoto.mime)
            .join(DbMessage, DbMessage.id == DbPhoto.message_id)
            .join(DbConversation, DbConversation.id == DbMessage.conversation_id)
            .where(DbPhoto.message_id == message_id, DbConversation.user_id == user_id)
        ).first()
        return (row.data, row.mime) if row else None

    def delete_user_photos(self, user_id: int) -> int:
        # 동의 철회: 대화는 남기고 사진만 지운다 (대화방·회원 삭제는 FK CASCADE로 사진도 함께 지워진다)
        mine = (
            select(DbMessage.id)
            .join(DbConversation, DbConversation.id == DbMessage.conversation_id)
            .where(DbConversation.user_id == user_id)
        )
        result = self.session.execute(delete(DbPhoto).where(DbPhoto.message_id.in_(mine)))
        self.session.commit()
        return result.rowcount or 0

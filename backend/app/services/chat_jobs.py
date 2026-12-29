"""F07 AI 채팅 답변 작업: 연결과 상관없이 서버가 답을 끝까지 만들고 대화 기록(DB)에 저장한다.

흐름
1. 질문이 오면 사용자 질문과 빈 답(pending)을 대화 기록에 먼저 넣는다 (start_answer)
2. 백그라운드 스레드가 chat_events를 끝까지 돌리며 진행 상황을 작업 버퍼에 쌓는다 (run_answer)
3. 끝나면 최종 답·근거를 대화 기록에 채운다 (done / error)
4. 화면(WebSocket)은 버퍼를 읽어 실시간으로 보여 준다. 새로고침 뒤에는 받은 곳부터 다시 읽는다 (ChatJob.wait_from)

연결이 끊겨도 2~3은 계속된다. 서버가 다시 켜지면 만들던 답은 이어 갈 수 없어 시작할 때 error로 바꾼다 (fail_pending).
작업은 서버 메모리에만 있으므로 서버 프로세스가 하나일 때만 이어받을 수 있다 (여럿이면 Redis 같은 공유 저장소 필요).
FastAPI·DB에 의존하지 않는다 — 저장소·답변 함수는 인자로 받는다.
"""

import logging
import threading
import time
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from dataclasses import dataclass, field
from typing import Any

from app.core.exceptions import AppError
from app.repositories.chat_history import ChatHistoryRepository
from app.schemas.chat import ChatEvent, ChatMessage
from app.schemas.chat_history import Conversation, StoredMessage

logger = logging.getLogger(__name__)

# AI에게 넘기는 대화 기록 최대 개수 (ChatRequest.messages 상한과 같음)
HISTORY_LIMIT = 20
# 끝난 작업을 메모리에 두는 시간(초). 그 뒤 이어받기는 대화 기록(DB)의 최종 답으로 한다
FINISHED_TTL_SECONDS = 600
# 답이 끝난 뒤 임베딩이 다른 답변이 끝나기를 기다리는 최대 시간(초). 넘으면 그냥 임베딩한다
IDLE_WAIT_SECONDS = 600
# 다른 답을 만드는 중이라 차례를 기다릴 때 보여 주는 말
WAITING_TURN = "다른 질문의 답을 만드는 중이라 차례를 기다리고 있어요"
# 답을 만드는 중 실패했을 때 대화 기록에 남기는 말
FAILED_REPLY = "답변을 만드는 중에 오류가 났어요. 다시 물어봐 주세요."


@dataclass
class ChatJob:
    """답 하나를 만드는 작업. 진행 상황(ChatEvent를 JSON으로 바꾼 것)을 차례로 쌓는다."""

    message_id: int  # 대화 기록의 답(assistant) 번호 — 작업 번호로 쓴다
    user_id: int
    conversation_id: int
    model: str = ""  # 답한 채팅 모델 (대화 기록에 함께 남겨 그 대화를 열면 화면이 이 모델을 고른다)
    events: list[dict[str, Any]] = field(default_factory=list)
    done: bool = False
    waiting: bool = False  # 다른 답이 끝나기를 기다리는 중 (목록에 '답변 대기 중')
    finished_at: float | None = None
    _cond: threading.Condition = field(default_factory=threading.Condition, repr=False)

    def push(self, event: dict[str, Any]) -> None:
        with self._cond:
            self.events.append(event)
            self._cond.notify_all()

    def finish(self) -> None:
        with self._cond:
            self.done, self.finished_at = True, time.monotonic()
            self._cond.notify_all()

    def wait_from(self, index: int, timeout: float = 15.0) -> tuple[list[dict[str, Any]], bool]:
        """index번째부터 쌓인 진행 상황과 끝났는지. 새 것이 없고 안 끝났으면 timeout까지 기다린다."""
        with self._cond:
            if index >= len(self.events) and not self.done:
                self._cond.wait(timeout)
            return self.events[index:], self.done


class ChatJobs:
    """지금 서버에서 돌고 있는(또는 막 끝난) 답변 작업들. 사용자는 자기 작업만 이어받는다."""

    def __init__(self, finished_ttl: float = FINISHED_TTL_SECONDS) -> None:
        self._jobs: dict[int, ChatJob] = {}
        self._lock = threading.Lock()
        self._ttl = finished_ttl
        # 답은 서버 전체에서 한 번에 하나씩 만든다: llama 서버는 모델을 하나만 올려 두는데, 두 답이 겹치면
        # 질문 임베딩(bge-m3)과 답(MedGemma)을 번갈아 올리느라 둘 다 시간 초과로 실패했음
        self._turn = threading.Lock()
        # 사진을 분석하는 중인 대화방 (끝날 때까지 그 방에서는 새 질문·사진을 받지 않음, 다른 방은 그대로)
        self._photos: set[int] = set()

    def photo_started(self, conversation_id: int) -> None:
        with self._lock:
            self._photos.add(conversation_id)

    def photo_finished(self, conversation_id: int) -> None:
        with self._lock:
            self._photos.discard(conversation_id)

    def photo_in(self, conversation_id: int) -> bool:
        """이 대화방에서 사진을 분석하는 중인지."""
        with self._lock:
            return conversation_id in self._photos

    @contextmanager
    def turn(self, job: ChatJob) -> Iterator[None]:
        """이 작업의 차례가 올 때까지 기다린다. 기다려야 하면 화면에 기다린다는 진행 상황을 먼저 보낸다."""
        if not self._turn.acquire(blocking=False):
            job.waiting = True
            job.push(_event_json(ChatEvent(type="status", message=WAITING_TURN)))
            self._turn.acquire()
            job.waiting = False
        try:
            yield
        finally:
            self._turn.release()

    def add(self, job: ChatJob) -> None:
        with self._lock:
            self._cleanup()
            self._jobs[job.message_id] = job

    def get(self, message_id: int, user_id: int) -> ChatJob | None:
        with self._lock:
            self._cleanup()
            job = self._jobs.get(message_id)
        return job if job and job.user_id == user_id else None

    def running_in(self, conversation_id: int) -> ChatJob | None:
        """이 대화방에서 아직 끝나지 않은 작업 (한 대화방에서는 한 번에 하나만 답한다)."""
        with self._lock:
            return next((j for j in self._jobs.values() if j.conversation_id == conversation_id and not j.done), None)

    def wait_idle(self, timeout: float = IDLE_WAIT_SECONDS, poll: float = 1.0) -> bool:
        """돌고 있는 답변 작업이 없을 때까지 기다린다. 시간 안에 비면 True.

        답이 끝난 뒤의 임베딩(설명서 저장)이 씀: llama 서버는 모델을 하나만 올려 두므로, 답변 중에 임베딩을 하면
        채팅·임베딩 모델을 번갈아 올리느라 답변이 시간 초과로 실패한다.
        """
        deadline = time.monotonic() + timeout
        while True:
            with self._lock:
                busy = any(not j.done for j in self._jobs.values())
            if not busy:
                return True
            if time.monotonic() >= deadline:
                return False
            time.sleep(poll)

    def _cleanup(self) -> None:
        now = time.monotonic()
        for mid in [m for m, j in self._jobs.items() if j.done and j.finished_at and now - j.finished_at > self._ttl]:
            del self._jobs[mid]


def history_messages(history: ChatHistoryRepository, conversation_id: int) -> list[ChatMessage]:
    """AI에게 넘길 대화 기록: 답까지 끝난 질문·답 짝 + 마지막에 지금 답을 만드는 질문. 최근 HISTORY_LIMIT개.

    화면이 보내지 않고 서버가 DB에서 읽는다. 사용자·AI 말이 번갈아 와야 한다: MedGemma(Gemma) 대화 양식은
    'Conversation roles must alternate'로 거절한다 (실측: 답이 실패한 질문만 남겨 질문이 연달아 오자,
    그 대화방에서는 무엇을 물어도 400 오류). 그래서 답이 실패·중단된 질문은 질문까지 뺀다.
    """
    messages = history.list_messages(conversation_id)
    turns: list[ChatMessage] = []
    for i, m in enumerate(messages):
        answer = messages[i + 1] if i + 1 < len(messages) and messages[i + 1].role == "assistant" else None
        modal = envelope_modal_summary(answer) if m.role == "user" and answer is not None else None
        if modal:
            # 채팅의 약 봉투 모달에서 남긴 카드: 찾은 약 목록을 AI도 보게 한 짝으로 넣는다 (사용자 결정 (다), 2026-12-28)
            sent = PILL_PHOTO_SENT if (answer.extra or {}).get("photo_card", {}).get("source") == "pill_modal" else ENVELOPE_PHOTO_SENT
            turns += [ChatMessage(role="user", content=(m.content.strip() or sent)[:2000]), ChatMessage(role="assistant", content=modal[:2000])]
            continue
        if m.role != "user" or not m.content.strip():
            continue
        if answer is not None and answer.status == "done" and answer.content.strip():
            turns += [ChatMessage(role="user", content=m.content[:2000]), ChatMessage(role="assistant", content=answer.content[:2000])]
        elif i == len(messages) - 2 and answer is not None and answer.status == "pending" and not (answer.extra or {}).get("photo_card"):
            # 지금 답을 만드는 질문 (맨 끝). 사진 '분석 중' 카드는 답이 아니라서 뺀다
            turns.append(ChatMessage(role="user", content=m.content[:2000]))
    turns = turns[-HISTORY_LIMIT:]
    # 자르고 나서 AI 답으로 시작하면 뺀다 (사용자 말로 시작해야 번갈아 온다)
    return turns[1:] if turns and turns[0].role == "assistant" else turns


ENVELOPE_PHOTO_SENT = "(약 봉투 사진을 올렸어요)"
PILL_PHOTO_SENT = "(알약 사진을 올렸어요)"


def envelope_modal_summary(message: StoredMessage) -> str | None:
    """약 봉투 모달(source 'envelope_modal')·알약 모달('pill_modal')에서 남긴 카드면 AI에게 넘길 한 줄: '사진에서 찾은 약: A (1회 1정 · 하루 3번 · 3일), B'.

    예전 채팅 사진 카드는 확인 안 된 글자(잘못 읽은 이름)도 담고 있어 넘기지 않는다 (이름이 약 데이터에서 확인된 모달 카드만).
    """
    card = (message.extra or {}).get("photo_card") if message.status == "done" else None
    if not card or card.get("source") not in ("envelope_modal", "pill_modal") or not card.get("drugs"):
        return None
    if card["source"] == "pill_modal":
        # 알약 모달(2026-12-29): 사진으로 찾은 후보 중 사용자가 고른 약 — 확정이 아니라는 것도 AI에게 알린다
        d = card["drugs"][0]
        mark = f" (식약처 각인 {d['imprint']})" if d.get("imprint") else ""
        return f"알약 사진으로 찾은 후보 중 사용자가 고른 약{mark}: {d['name']} — 사진으로 찾은 것이라 같은 약인지는 약사 확인이 필요해요."
    items = []
    for d in card["drugs"]:
        how = [
            f"1회 {d['amount']}{d.get('unit') or ''}" if d.get("amount") else "",
            f"하루 {d['times_per_day']}번" if d.get("times_per_day") else "",
            f"{d['days']}일" if d.get("days") else "",
            d.get("timing") or "",
        ]
        how = " · ".join(h for h in how if h)
        items.append(f"{d['name']} ({how})" if how else d["name"])
    date = card.get("dispense_date")
    when = f" (조제일자 {date[:4]}-{date[4:6]}-{date[6:]})" if date else ""
    return f"사진에서 찾은 약{when}: " + ", ".join(items)


@dataclass(frozen=True)
class StartedAnswer:
    conversation: Conversation
    question: StoredMessage
    answer: StoredMessage  # pending


def start_answer(
    history: ChatHistoryRepository,
    jobs: ChatJobs,
    user_id: int,
    conversation_id: int | None,
    question: str,
    model: str = "",
) -> StartedAnswer:
    """질문과 빈 답(pending)을 대화 기록에 넣는다. 대화방이 없으면 첫 질문으로 만든다.

    model: 답할 채팅 모델 — 답의 extra에 남긴다 (대화마다 마지막으로 쓴 모델을 화면이 다시 고른다).

    남의 대화방이거나 없는 대화방이면 404, 이 대화방에서 아직 답을 만드는 중이면 409.
    """
    if conversation_id is None:
        conversation = history.create_conversation(user_id, question)
    else:
        found = history.get_conversation(user_id, conversation_id)
        if found is None:
            raise AppError("NOT_FOUND", "대화를 찾을 수 없어요.", 404)
        if jobs.running_in(found.id):
            raise AppError("CHAT_BUSY", "이 대화에서 아직 답변을 만드는 중이에요. 끝난 뒤에 다시 물어봐 주세요.", 409)
        if jobs.photo_in(found.id):
            raise AppError("CHAT_BUSY", PHOTO_BUSY, 409)
        conversation = found
    asked = history.add_message(conversation.id, "user", question)
    answer = history.add_message(conversation.id, "assistant", "", status="pending", extra=_model_extra(model))
    return StartedAnswer(conversation, asked, answer)


PHOTO_TITLE = "사진으로 약 찾기"
PHOTO_BUSY = "이 대화에서 사진을 분석하는 중이에요. 끝난 뒤에 다시 물어봐 주세요."


def _empty_card(question: str) -> dict[str, Any]:
    return {"drugs": [], "dispense_date": None, "question": question.strip(), "used": False, "added": False}


def start_photo_card(
    history: ChatHistoryRepository,
    jobs: ChatJobs,
    user_id: int,
    conversation_id: int | None,
    question: str,
    photo: bytes | None = None,
) -> StartedAnswer:
    """사진을 받자마자 대화 기록에 먼저 남긴다 — 분석(1~3분) 중에 다른 곳에 갔다 와도 그 대화에 사진과 '분석 중' 카드가 보이게.

    사용자 말은 사진 표시(extra.photo)와 함께 적은 글자, 답 자리는 '분석 중' 카드(status pending, extra.photo_card.analyzing).
    사진은 보기용으로 줄인 것(photo)만 사용자 말에 붙여 남기고(extra.photo_stored),
    원본과 읽은 글자 전체는 저장하지 않는다 (건강정보 동의서 2026-12-16 버전의 저장 항목과 같음).
    분석이 끝나면 finish_photo_card / fail_photo_card로 카드를 채운다. 그때까지 이 방에서는 새 질문·사진을 받지 않는다(409).
    서버가 분석 중에 다시 켜지면 '분석 중' 카드는 fail_pending이 error로 바꾼다.
    카드는 답 글자가 비어 있어 AI에게 넘기는 대화 기록(history_messages)에는 들어가지 않는다.
    대화방이 없으면 만든다(제목은 적은 글자, 없으면 '사진으로 약 찾기'). 남의 대화방은 404, 답·분석 중이면 409
    (질문과 답 사이에 끼면 AI에게 넘기는 기록이 어긋난다).
    """
    if conversation_id is None:
        conversation = history.create_conversation(user_id, question.strip() or PHOTO_TITLE)
    else:
        found = history.get_conversation(user_id, conversation_id)
        if found is None:
            raise AppError("NOT_FOUND", "대화를 찾을 수 없어요.", 404)
        if jobs.running_in(found.id):
            raise AppError("CHAT_BUSY", "이 대화에서 아직 답변을 만드는 중이에요. 끝난 뒤에 다시 올려 주세요.", 409)
        if jobs.photo_in(found.id):
            raise AppError("CHAT_BUSY", PHOTO_BUSY, 409)
        conversation = found
    jobs.photo_started(conversation.id)
    try:
        asked = history.add_message(conversation.id, "user", question.strip(), extra={"photo": True, "photo_stored": photo is not None})
        if photo is not None:
            history.save_photo(asked.id, photo)
        shown = history.add_message(
            conversation.id, "assistant", "", status="pending", extra={"photo_card": {**_empty_card(question), "analyzing": True}}
        )
    except Exception:
        jobs.photo_finished(conversation.id)
        raise
    return StartedAnswer(conversation, asked, shown)


def finish_photo_card(history: ChatHistoryRepository, jobs: ChatJobs, started: StartedAnswer, card: dict[str, Any]) -> None:
    """분석 결과(찾은 약 이름·확인 상태·제안·복용방법·조제일자)로 '분석 중' 카드를 채운다."""
    try:
        history.finish_message(started.answer.id, "", "done", {"photo_card": {**card, "used": False, "added": False}})
    finally:
        jobs.photo_finished(started.conversation.id)


def fail_photo_card(history: ChatHistoryRepository, jobs: ChatJobs, started: StartedAnswer, message: str) -> None:
    """분석이 실패하면 카드를 실패로 바꾼다 (다른 곳에 갔다 와도 왜 카드가 없는지 보이게)."""
    try:
        card = {**_empty_card(started.question.content), "failed": message}
        history.finish_message(started.answer.id, "", "error", {"photo_card": card})
    finally:
        jobs.photo_finished(started.conversation.id)


def save_photo_card(
    history: ChatHistoryRepository,
    jobs: ChatJobs,
    user_id: int,
    conversation_id: int | None,
    question: str,
    card: dict[str, Any],
    photo: bytes | None = None,
) -> StartedAnswer:
    """분석이 이미 끝난 카드를 한 번에 남긴다 (start_photo_card + finish_photo_card)."""
    started = start_photo_card(history, jobs, user_id, conversation_id, question, photo)
    finish_photo_card(history, jobs, started, card)
    return started


def mark_photo_card(
    history: ChatHistoryRepository, user_id: int, message_id: int, used: bool | None, added: bool | None
) -> dict[str, Any]:
    """카드에서 '이 약들로 질문하기'(used)·'내 정보에 추가'(added)를 했는지 남긴다 (다시 열어도 같은 버튼 상태)."""
    msg = history.get_message(message_id)
    card = (msg.extra or {}).get("photo_card") if msg else None
    if msg is None or card is None or history.get_conversation(user_id, msg.conversation_id) is None:
        raise AppError("NOT_FOUND", "사진 카드를 찾을 수 없어요.", 404)
    card = {**card, **({"used": used} if used is not None else {}), **({"added": added} if added is not None else {})}
    history.finish_message(msg.id, msg.content, msg.status, {**(msg.extra or {}), "photo_card": card})
    return card


def _model_extra(model: str) -> dict[str, Any] | None:
    return {"model": model} if model else None


def _event_json(event: ChatEvent) -> dict[str, Any]:
    return event.model_dump(mode="json", exclude_none=True)


def run_answer(job: ChatJob, events: Iterator[ChatEvent], history: ChatHistoryRepository) -> None:
    """답을 끝까지 만들며 진행 상황을 job에 쌓고, 끝나면 대화 기록에 최종 답을 채운다 (백그라운드 스레드에서).

    화면 연결과 상관없이 끝까지 돈다. 오류가 나도 대화 기록의 답을 error로 바꿔 pending으로 남지 않게 한다.
    """
    steps: list[dict[str, Any]] = []  # 오류로 끊기면 그때까지의 단계를 답과 함께 저장한다
    try:
        for event in events:
            job.push(_event_json(event))
            if event.step is not None and event.type == "tool":
                steps.append({**event.step.model_dump(mode="json"), "failed": True})  # 끝나기 전에 끊기면 실패
            elif event.step is not None and event.type == "tool_done" and steps:
                steps[-1] = event.step.model_dump(mode="json")
            if event.type == "done" and event.response is not None:
                response = event.response
                extra = response.model_dump(mode="json", exclude={"reply", "disclaimer"}) | (_model_extra(job.model) or {})
                history.finish_message(job.message_id, response.reply, "done", extra)
    except AppError as exc:
        logger.warning("채팅 답변 실패 (message_id=%s) %s: %s", job.message_id, exc.code, exc.message)
        _fail(job, history, exc.message, exc.code, exc.status, steps)
    except Exception:
        logger.exception("채팅 답변 작업 실패 (message_id=%s)", job.message_id)
        _fail(job, history, FAILED_REPLY, "INTERNAL_ERROR", 500, steps)
    finally:
        job.finish()


def _fail(
    job: ChatJob, history: ChatHistoryRepository, message: str, code: str, status: int, steps: list[dict[str, Any]]
) -> None:
    job.push({"type": "error", "message": message, "error": {"code": code, "message": message, "status": status}})
    # 그때까지의 도구 호출도 남긴다 — 다시 열어도 어디까지 찾았고 어느 호출이 끊겼는지 보이게
    extra = ({"steps": steps} if steps else {}) | (_model_extra(job.model) or {})
    try:
        history.finish_message(job.message_id, message, "error", extra or None)
    except Exception:
        logger.exception("채팅 답변 실패 기록 저장 실패 (message_id=%s)", job.message_id)


def start_in_background(
    jobs: ChatJobs, job: ChatJob, work: Callable[[ChatJob], None], name: str = "chat-answer"
) -> threading.Thread:
    """작업을 등록하고 백그라운드 스레드로 돌린다. 요청·연결이 끝나도 스레드는 끝까지 돈다."""
    jobs.add(job)
    thread = threading.Thread(target=work, args=(job,), name=f"{name}-{job.message_id}", daemon=True)
    thread.start()
    return thread

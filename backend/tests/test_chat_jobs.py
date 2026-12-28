"""F07 답변 작업: 연결과 상관없이 끝까지 답을 만들고 대화 기록에 저장한다 (DB 없이, 메모리 저장소)."""

import threading

import pytest

from app.core.exceptions import AppError
from app.repositories.chat_history import InMemoryChatHistoryRepository
from app.schemas.chat import AgentStep, ChatEvent, ChatResponse
from app.services.chat_jobs import (
    FAILED_REPLY,
    ChatJob,
    ChatJobs,
    history_messages,
    run_answer,
    start_answer,
)


def _events(reply="해열진통제예요."):
    yield ChatEvent(type="status", message="찾는 중")
    yield ChatEvent(type="done", message="완료", response=ChatResponse(reply=reply, sources=[], emergency=False))


def test_start_answer_saves_question_and_pending_answer():
    history, jobs = InMemoryChatHistoryRepository(), ChatJobs()
    started = start_answer(history, jobs, 1, None, "타이레놀 뭐야?")
    assert started.conversation.title == "타이레놀 뭐야?"
    assert [(m.role, m.status) for m in history.list_messages(started.conversation.id)] == [
        ("user", "done"), ("assistant", "pending"),
    ]


def test_start_answer_rejects_others_or_busy_conversation():
    history, jobs = InMemoryChatHistoryRepository(), ChatJobs()
    started = start_answer(history, jobs, 1, None, "q")
    # 남의 대화방
    with pytest.raises(AppError) as err:
        start_answer(history, jobs, 2, started.conversation.id, "q")
    assert err.value.status == 404
    # 이 대화방에서 아직 답을 만드는 중
    jobs.add(ChatJob(message_id=started.answer.id, user_id=1, conversation_id=started.conversation.id))
    with pytest.raises(AppError) as err:
        start_answer(history, jobs, 1, started.conversation.id, "또 질문")
    assert err.value.status == 409


def test_run_answer_saves_blocks_with_chat_id_and_seq():
    # 블록(chat_id + seq 1, 2, 3...)은 extra에 그대로 저장돼 다시 열어도 순서대로 조립된다
    from app.schemas.chat import ChatBlock

    history, jobs = InMemoryChatHistoryRepository(), ChatJobs()
    started = start_answer(history, jobs, 1, None, "타이레놀 뭐야?")
    job = ChatJob(message_id=started.answer.id, user_id=1, conversation_id=started.conversation.id)
    step = AgentStep(thought="", tool="우리 약 정보 검색", query="타이레놀", found=True)

    def events():
        yield ChatEvent(type="tool", message="찾는 중", step=step)
        yield ChatEvent(type="tool_done", message="찾음", step=step)
        yield ChatEvent(type="delta", message="", text="해열진통제예요.")
        yield ChatEvent(
            type="done",
            message="완료",
            response=ChatResponse(
                reply="해열진통제예요.",
                sources=[],
                emergency=False,
                chat_id="c" * 32,
                blocks=[
                    ChatBlock(kind="tool", chat_id="c" * 32, seq=1, step=step),
                    ChatBlock(kind="answer", chat_id="c" * 32, seq=2, text="해열진통제예요."),
                ],
            ),
        )

    run_answer(job, events(), history)
    saved = history.get_message(started.answer.id)
    assert [(b["kind"], b["seq"]) for b in saved.extra["blocks"]] == [("tool", 1), ("answer", 2)]
    assert saved.extra["chat_id"] == "c" * 32
    assert all(b["chat_id"] == saved.extra["chat_id"] for b in saved.extra["blocks"])


def test_run_answer_buffers_events_and_saves_final_answer():
    history, jobs = InMemoryChatHistoryRepository(), ChatJobs()
    started = start_answer(history, jobs, 1, None, "타이레놀 뭐야?")
    job = ChatJob(message_id=started.answer.id, user_id=1, conversation_id=started.conversation.id)

    run_answer(job, _events(), history)

    assert job.done and [e["type"] for e in job.events] == ["status", "done"]
    saved = history.get_message(started.answer.id)
    assert (saved.status, saved.content) == ("done", "해열진통제예요.")
    # 화면에 다시 그릴 근거 등은 extra에 (답 글자는 content에만)
    assert "reply" not in saved.extra and saved.extra["emergency"] is False


def test_run_answer_marks_error_instead_of_leaving_pending():
    history, jobs = InMemoryChatHistoryRepository(), ChatJobs()
    started = start_answer(history, jobs, 1, None, "q")
    job = ChatJob(message_id=started.answer.id, user_id=1, conversation_id=started.conversation.id)

    def broken():
        yield ChatEvent(type="status", message="찾는 중")
        raise RuntimeError("모델 서버 꺼짐")

    run_answer(job, broken(), history)

    assert job.done and job.events[-1]["type"] == "error"
    saved = history.get_message(started.answer.id)
    assert (saved.status, saved.content) == ("error", FAILED_REPLY)


def test_run_answer_saves_steps_and_marks_interrupted_call_failed():
    # 결과 없음(found=False)과 오류로 끊긴 호출(failed=True)을 나눠 저장한다 — 다시 열어도 같은 표시
    history, jobs = InMemoryChatHistoryRepository(), ChatJobs()
    started = start_answer(history, jobs, 1, None, "q")
    job = ChatJob(message_id=started.answer.id, user_id=1, conversation_id=started.conversation.id)
    empty = AgentStep(thought="", tool="우리 약 정보 검색", query="보드카", found=False)
    cut = AgentStep(thought="", tool="식약처 약 설명서", query="보드카", found=False)

    def broken():
        yield ChatEvent(type="tool", message="찾는 중", step=empty)
        yield ChatEvent(type="tool_done", message="결과 없음", step=empty)
        yield ChatEvent(type="tool", message="찾는 중", step=cut)
        raise RuntimeError("모델 서버 꺼짐")

    run_answer(job, broken(), history)

    steps = history.get_message(started.answer.id).extra["steps"]
    assert [(s["tool"], s["found"], s["failed"]) for s in steps] == [
        ("우리 약 정보 검색", False, False), ("식약처 약 설명서", False, True),
    ]


def test_reader_can_resume_from_where_it_left_off():
    # 새로고침: 처음 연결이 2개를 받고 끊긴 뒤, 다시 연결해 3번째부터 받는다
    job = ChatJob(message_id=1, user_id=1, conversation_id=1)
    for i in range(3):
        job.push({"type": "status", "message": str(i)})
    first, done = job.wait_from(0, timeout=0)
    assert len(first) == 3 and not done

    # 다른 스레드가 나머지를 쌓고 끝낸다. 기다리던 쪽은 새 것이 오면 깨어난다
    def finish():
        job.push({"type": "done", "message": "완료"})
        job.finish()

    threading.Timer(0.05, finish).start()
    rest, done = job.wait_from(2, timeout=2)
    assert [e["message"] for e in rest] == ["2"]
    rest, done = job.wait_from(3, timeout=2)
    assert [e["type"] for e in rest] == ["done"] and done


def test_jobs_only_for_owner_and_finished_jobs_expire():
    jobs = ChatJobs(finished_ttl=0)
    job = ChatJob(message_id=7, user_id=1, conversation_id=3)
    jobs.add(job)
    assert jobs.get(7, 2) is None  # 남의 작업은 이어받지 못한다
    assert jobs.get(7, 1) is job and jobs.running_in(3) is job
    job.finish()
    assert jobs.running_in(3) is None
    assert jobs.get(7, 1) is None  # 끝난 작업은 보관 시간이 지나면 지운다 (그 뒤는 대화 기록에서 읽는다)


def test_history_messages_skips_pending_and_failed():
    # 답이 실패한 질문은 질문까지 뺀다: 사용자 말이 연달아 오면 MedGemma 대화 양식이 400으로 거절한다
    # (실측: 자낙스 답이 한 번 실패한 뒤 그 대화방에서는 '타이레놀'까지 모두 'AI 서버가 오류를 돌려줬습니다')
    history = InMemoryChatHistoryRepository()
    conv = history.create_conversation(1, "q")
    history.add_message(conv.id, "user", "타이레놀 뭐야?")
    history.add_message(conv.id, "assistant", "해열진통제예요.")
    history.add_message(conv.id, "user", "부작용은?")
    history.add_message(conv.id, "assistant", "중단됨", status="error")
    history.add_message(conv.id, "user", "자낙스")
    history.add_message(conv.id, "assistant", "AI 서버가 오류를 돌려줬습니다.", status="error")
    history.add_message(conv.id, "user", "부작용은?")
    history.add_message(conv.id, "assistant", "", status="pending")
    turns = history_messages(history, conv.id)
    assert [(m.role, m.content) for m in turns] == [
        ("user", "타이레놀 뭐야?"), ("assistant", "해열진통제예요."), ("user", "부작용은?"),
    ]
    assert all(a.role != b.role for a, b in zip(turns, turns[1:]))


def test_history_messages_starts_with_user_after_cut():
    from app.services.chat_jobs import HISTORY_LIMIT

    history = InMemoryChatHistoryRepository()
    conv = history.create_conversation(1, "q")
    for i in range(HISTORY_LIMIT):
        history.add_message(conv.id, "user", f"질문{i}")
        history.add_message(conv.id, "assistant", f"답{i}")
    history.add_message(conv.id, "user", "마지막")
    history.add_message(conv.id, "assistant", "", status="pending")
    turns = history_messages(history, conv.id)
    assert turns[0].role == "user" and turns[-1].content == "마지막"
    assert len(turns) <= HISTORY_LIMIT and all(a.role != b.role for a, b in zip(turns, turns[1:]))


def test_answerer_finishes_in_background_with_mock_providers():
    # 실제 조립(라우터의 ChatAnswerer)이 mock 프로바이더·메모리 저장소로 끝까지 돌아 대화 기록에 답을 남긴다
    from app.core.config import get_settings
    from app.dependencies import open_chat_answer_db
    from app.prompts import prompts_for
    from app.prompts.loader import model_defaults
    from app.providers import factory
    from app.routers.chat import ChatAnswerer

    settings = get_settings()
    jobs = ChatJobs()
    answerer = ChatAnswerer(
        factory.make_embedding(settings), factory.make_llm(settings), prompts_for(model_defaults()[0]),
        factory.make_web_search(settings), factory.make_drug_label(settings),
        lambda: open_chat_answer_db(settings), jobs, settings,
    )
    job = answerer.start(1, None, "해열진통정 부작용 알려줘", [])

    events, done = [], False
    while not done:
        new, done = job.wait_from(len(events), timeout=10)
        events += new
    assert events[-1]["type"] == "done"

    with open_chat_answer_db(settings) as db:
        saved = db.history.get_message(job.message_id)
        assert saved.status == "done" and saved.content == events[-1]["response"]["reply"]


def test_wait_idle_waits_until_answers_finish():
    # 답이 끝난 뒤의 설명서 임베딩은 돌고 있는 답변이 끝나기를 기다린다 (llama 서버 모델 교체로 답변 시간 초과 방지)
    jobs = ChatJobs()
    job = ChatJob(message_id=1, user_id=1, conversation_id=1)
    jobs.add(job)
    assert jobs.wait_idle(timeout=0.05, poll=0.01) is False
    threading.Timer(0.05, job.finish).start()
    assert jobs.wait_idle(timeout=2, poll=0.01) is True


def test_embed_labels_waits_before_each_drug():
    from types import SimpleNamespace

    from app.services import drug_loader

    calls = []

    class Repo:
        def save_drug(self, *a):
            calls.append("save")

        def commit(self):
            pass

    drug = SimpleNamespace(product_name="(예시)정", sections=[])
    drug_loader.embed_labels([(drug, "s"), (drug, "s")], None, Repo(), before_each=lambda: calls.append("wait"))
    assert calls == ["wait", "save", "wait", "save"]


def test_answers_take_turns():
    # 답은 한 번에 하나씩: 두 번째 작업은 첫 작업이 끝날 때까지 기다리고, 기다린다는 진행 상황을 먼저 보낸다
    from app.services.chat_jobs import WAITING_TURN

    jobs = ChatJobs()
    first = ChatJob(message_id=1, user_id=1, conversation_id=1)
    second = ChatJob(message_id=2, user_id=1, conversation_id=2)
    order = []
    release = threading.Event()

    def run_first():
        with jobs.turn(first):
            order.append("first start")
            release.wait(2)
            order.append("first end")

    def run_second():
        with jobs.turn(second):
            order.append("second start")

    t1 = threading.Thread(target=run_first)
    t1.start()
    while not order:
        pass
    t2 = threading.Thread(target=run_second)
    t2.start()
    for _ in range(200):
        if second.events:
            break
        threading.Event().wait(0.01)
    assert second.events[0]["message"] == WAITING_TURN and order == ["first start"]
    # 기다리는 작업은 목록에 '답변 대기 중'으로 보인다
    assert second.waiting is True and first.waiting is False
    release.set()
    t1.join(2)
    t2.join(2)
    assert order == ["first start", "first end", "second start"]
    assert second.waiting is False
    assert first.events == []  # 바로 차례가 온 작업은 기다림 안내가 없다

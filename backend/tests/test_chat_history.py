"""F07 대화 기록 저장소 (메모리 구현). SQL 구현은 같은 인터페이스를 실제 DB로 맞춘다."""

from app.repositories.chat_history import INTERRUPTED_REPLY, TITLE_MAX, InMemoryChatHistoryRepository, make_title


def test_conversation_belongs_to_user_and_lists_recent_first():
    repo = InMemoryChatHistoryRepository()
    first = repo.create_conversation(1, "타이레놀 뭐야?")
    second = repo.create_conversation(1, "와파린 부작용")
    repo.create_conversation(2, "남의 대화")

    # 말을 더하면 그 대화방이 맨 위로
    repo.add_message(first.id, "user", "부작용은?")
    assert [c.id for c in repo.list_conversations(1)] == [first.id, second.id]
    # 다른 사람의 대화방은 보이지도, 지워지지도 않는다
    assert repo.get_conversation(2, first.id) is None
    assert repo.delete_conversation(2, first.id) is False
    assert repo.get_conversation(1, first.id) is not None


def test_rename_keeps_order_and_owner():
    repo = InMemoryChatHistoryRepository()
    first = repo.create_conversation(1, "타이레놀 뭐야?")
    second = repo.create_conversation(1, "와파린 부작용")
    repo.add_message(second.id, "user", "부작용은?")
    before = [c.id for c in repo.list_conversations(1)]

    renamed = repo.rename_conversation(1, first.id, "두통약 정리")
    assert renamed is not None and renamed.title == "두통약 정리"
    assert repo.get_conversation(1, first.id).title == "두통약 정리"
    # 이름만 바꾼 것은 목록 순서를 바꾸지 않는다
    assert [c.id for c in repo.list_conversations(1)] == before
    # 다른 사람의 대화방은 바꿀 수 없다
    assert repo.rename_conversation(2, first.id, "남의 것") is None
    assert repo.get_conversation(1, first.id).title == "두통약 정리"


def test_pending_answer_is_finished_later():
    repo = InMemoryChatHistoryRepository()
    conv = repo.create_conversation(1, "타이레놀 뭐야?")
    repo.add_message(conv.id, "user", "타이레놀 뭐야?")
    answer = repo.add_message(conv.id, "assistant", "", status="pending")

    repo.finish_message(answer.id, "해열진통제예요.", "done", {"sources": []})

    messages = repo.list_messages(conv.id)
    assert [(m.role, m.status) for m in messages] == [("user", "done"), ("assistant", "done")]
    assert messages[1].content == "해열진통제예요." and messages[1].extra == {"sources": []}


def test_delete_removes_messages_and_late_finish_is_ignored():
    repo = InMemoryChatHistoryRepository()
    conv = repo.create_conversation(1, "q")
    answer = repo.add_message(conv.id, "assistant", "", status="pending")
    assert repo.delete_conversation(1, conv.id) is True
    assert repo.list_messages(conv.id) == []
    # 답을 만드는 중에 대화방을 지웠으면 끝난 답은 버린다
    repo.finish_message(answer.id, "늦은 답", "done", None)
    assert repo.get_message(answer.id) is None


def test_fail_pending_marks_interrupted_answers():
    # 서버가 다시 켜지면 만들던 답은 이어 갈 수 없다
    repo = InMemoryChatHistoryRepository()
    conv = repo.create_conversation(1, "q")
    answer = repo.add_message(conv.id, "assistant", "", status="pending")
    assert repo.fail_pending() == 1
    stored = repo.get_message(answer.id)
    assert (stored.status, stored.content) == ("error", INTERRUPTED_REPLY)


def test_make_title_cleans_and_cuts():
    assert make_title("타이레놀\n  뭐야?") == "타이레놀 뭐야?"
    long_title = make_title("가" * 300)
    assert len(long_title) == TITLE_MAX and long_title.endswith("…")

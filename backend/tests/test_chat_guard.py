"""채팅 안전 규칙 테스트 (순수 함수)."""

from app.rules.chat_guard import check_message, ungrounded_numbers


def test_emergency_detected():
    assert check_message("약을 한꺼번에 많이 먹었어요").emergency
    assert not check_message("와파린 먹을 때 조심할 거 있어?").emergency


def test_numbers_must_come_from_context():
    context = "해열진통정 500mg / 사용법: 1회 1정"
    assert ungrounded_numbers("1회 1정 드세요. 500mg입니다.", context) == ()
    assert ungrounded_numbers("1일 3회, 12세 이상", context) == ("3", "12")
    assert ungrounded_numbers("1,000mg", "1000mg") == ()

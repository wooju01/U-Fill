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


def test_overconfident_claim():
    from app.rules.chat_guard import has_overconfident_claim

    assert has_overconfident_claim("함께 복용하는 것은 괜찮습니다.")
    assert has_overconfident_claim("같이 드셔도 안전해요.")
    assert not has_overconfident_claim("등록된 정보에서는 확인된 경고가 없어요.")


def test_ungrounded_numbers_same_value_different_format():
    from app.rules.chat_guard import ungrounded_numbers

    context = "아세트아미노펜 300.0mg, 1,000mL"
    assert ungrounded_numbers("아세트아미노펜 300mg, 1000mL", context) == ()
    assert ungrounded_numbers("하루 3번", context) == ("3",)


def test_claims_no_side_effects():
    from app.rules.chat_guard import claims_no_side_effects

    assert claims_no_side_effects("등록된 정보에서는 확인된 부작용이 없습니다.")
    assert claims_no_side_effects("이 약은 부작용이 없어요.")
    assert not claims_no_side_effects("두통에 쓰는 해열진통제예요.")
    # "자료에 부작용 내용이 없다"는 올바른 표현이라 그대로 둔다
    assert not claims_no_side_effects("찾은 자료에는 부작용 내용이 없습니다.")

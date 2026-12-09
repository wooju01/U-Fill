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


def test_flatten_markdown_joins_list_into_sentences():
    from app.rules.chat_guard import flatten_markdown

    reply = "주의할 점은 다음과 같습니다:\n\n*   **출혈** 위험이 있어요.\n*   다른 약과 상호작용할 수 있어요.\n1. 상담하세요."
    assert flatten_markdown(reply) == "주의할 점은 다음과 같습니다. 출혈 위험이 있어요. 다른 약과 상호작용할 수 있어요. 상담하세요."


def test_flatten_markdown_keeps_plain_reply():
    from app.rules.chat_guard import flatten_markdown

    assert flatten_markdown("부작용은 구역이에요.\n\n상담하세요.") == "부작용은 구역이에요.\n\n상담하세요."
    # 하이픈이 들어간 낱말(스티븐스-존슨)은 목록이 아니다
    assert flatten_markdown("스티븐스-존슨증후군이 있어요.") == "스티븐스-존슨증후군이 있어요."


def test_soften_endings_turns_formal_into_friendly():
    from app.rules.chat_guard import soften_endings

    formal = "출혈 위험이 있습니다. 해열제입니다. 약입니다. 상의하십시오. 주의해야 합니다. 사용됩니다!"
    assert soften_endings(formal) == "출혈 위험이 있어요. 해열제예요. 약이에요. 상의하세요. 주의해야 해요. 사용돼요!"
    # 불규칙한 어미와 문장 중간은 그대로
    assert soften_endings("사람마다 다릅니다. 있습니다만") == "사람마다 다릅니다. 있습니다만"


def test_no_info_claim_about_food_gets_topic_note():
    from app.rules.chat_guard import claims_no_side_effects, no_info_note

    reply = "판콜이랑 먹을 때 주의해야 할 음식은 없어요."
    assert claims_no_side_effects(reply)
    assert "주의할 음식 내용이 없었다는 뜻이지, 주의할 음식이 없다는 뜻은 아니에요" in no_info_note(reply)
    assert "부작용 내용이 없었다는 뜻이지, 부작용이 없다는 뜻은 아니에요" in no_info_note("부작용이 없어요.")
    assert not claims_no_side_effects("찾은 자료에는 음식 내용이 없어요.")


def test_drop_overconfident_removes_only_the_claim_sentence():
    from app.rules.chat_guard import drop_overconfident

    reply = "타이레놀이랑 콜라 같이 먹어도 괜찮아요.\n알코올과 함께 복용하면 안 돼요. 상담하세요."
    assert drop_overconfident(reply) == ("알코올과 함께 복용하면 안 돼요. 상담하세요.", True)
    assert drop_overconfident("같이 드셔도 돼요.") == ("", True)
    assert drop_overconfident("상담하세요.") == ("상담하세요.", False)


def test_dose_advice_is_detected_but_quotes_are_not():
    from app.rules.chat_guard import is_dose_advice

    assert is_dose_advice("성인은 1일 2회, 식후에 복용하는 것을 권장해요.")
    assert is_dose_advice("한 번에 2정씩 드세요.")
    assert not is_dose_advice("설명서에는 1일 2회로 적혀 있어요.")
    assert not is_dose_advice("아세트아미노펜 300mg이 들어 있어요.")

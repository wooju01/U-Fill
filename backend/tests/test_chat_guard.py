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
    # 상담·확인하라는 조언의 '안전합니다'는 단정이 아니다 (실측 E4B: 출혈 경고 문장이 통째로 빠짐)
    assert not has_overconfident_claim("반드시 의사 또는 약사와 상담하여 확인하시는 것이 안전합니다.")
    assert not has_overconfident_claim("약사에게 물어보는 게 더 안전해요.")
    assert has_overconfident_claim("같이 먹는 것이 안전해요.")


def test_ungrounded_numbers_same_value_different_format():
    from app.rules.chat_guard import ungrounded_numbers

    context = "아세트아미노펜 300.0mg, 1,000mL"
    assert ungrounded_numbers("아세트아미노펜 300mg, 1000mL", context) == ()
    assert ungrounded_numbers("하루 3번", context) == ("3",)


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


def test_paragraphize_splits_by_topic_and_length():
    from app.rules.chat_guard import paragraphize

    reply = (
        "이 약은 기관지천식에 사용돼요. 쇼크가 나타날 수 있어요. 백혈구감소 같은 부작용도 있어요. "
        "간기능장애 부작용도 있어요. 간질성 폐렴 부작용도 있어요. "
        "유당 불내성 환자는 복용하면 안 돼요. 걱정되면 의사·약사와 상의하세요."
    )
    assert paragraphize(reply).split("\n\n") == [
        "이 약은 기관지천식에 사용돼요.",
        "쇼크가 나타날 수 있어요. 백혈구감소 같은 부작용도 있어요. 간기능장애 부작용도 있어요.",
        "간질성 폐렴 부작용도 있어요.",
        "유당 불내성 환자는 복용하면 안 돼요.",
        "걱정되면 의사·약사와 상의하세요.",
    ]


def test_paragraphize_keeps_short_reply():
    from app.rules.chat_guard import paragraphize

    assert paragraphize("안녕하세요. 무엇을 도와드릴까요?") == "안녕하세요. 무엇을 도와드릴까요?"


def test_to_patient_voice_rewrites_clinician_sentences():
    from app.rules.chat_guard import to_patient_voice

    # 허가정보에서 실제로 나온 문장들
    assert (
        to_patient_voice("유당을 함유하고 있으므로 갈락토오스 불내성 환자에게는 투여하면 안 돼요.")
        == "유당을 함유하고 있으므로 갈락토오스 불내성 분은 이 약을 복용하면 안 돼요."
    )
    assert (
        to_patient_voice("황색5호에 과민하거나 알레르기 병력이 있는 환자에게는 신중히 투여해야 해요.")
        == "황색5호에 과민하거나 알레르기 병력이 있는 분은 복용 전에 의사나 약사에게 꼭 알리세요."
    )
    assert (
        to_patient_voice("이미 일어나고 있는 천식발작을 경감시키는 약물이 아니므로, 충분히 설명해야 해요.")
        == "이미 일어나고 있는 천식발작을 경감시키는 약물이 아니에요."
    )
    assert to_patient_voice("쇼크 증상이 나타날 수 있으므로 주의깊게 관찰해야 해요.") == "쇼크 증상이 나타날 수 있어요."
    assert (
        to_patient_voice("발진 등의 증상이 나타나면 투여를 중지하고 적절한 처치를 해야 해요.")
        == "발진 등의 증상이 나타나면 바로 의사나 약사에게 알리세요."
    )
    # 바꿀 수 없는 의사용 문장은 뺀다
    assert to_patient_voice("대발작이 일어난 경우에는 스테로이드제를 투여할 필요가 있어요.") is None
    assert to_patient_voice("스테로이드를 감량하는 경우에는 충분한 관리하에 천천히 해야 해요.") is None
    # 환자용 문장은 그대로
    assert to_patient_voice("두통이 나타날 수 있어요.") == "두통이 나타날 수 있어요."


def test_summarize_picks_one_sentence_per_topic():
    from app.rules.chat_guard import summarize

    reply = (
        "이 약은 기관지천식에 사용돼요.\n\n"
        "쇼크, 백혈구감소, 혈소판감소, 간기능장애, 간질성 폐렴 등의 부작용이 나타날 수 있어요. 두통 부작용도 있어요.\n\n"
        "유당 불내성, Lapp 결핍증, 흡수장애, 신장애 분은 이 약을 복용하면 안 돼요.\n\n"
        "알레르기가 있는 분은 복용 전에 의사나 약사에게 꼭 알리세요."
    )
    # 주제마다 문단을 나눈다
    assert summarize(reply) == (
        "이 약은 기관지천식에 사용돼요.\n\n쇼크, 백혈구감소, 혈소판감소 등의 부작용이 나타날 수 있어요.\n\n"
        "유당 불내성, Lapp 결핍증, 흡수장애, 신장애 분은 이 약을 복용하면 안 돼요.\n\n"
        "알레르기가 있는 분은 복용 전에 의사나 약사에게 꼭 알리세요."
    )


def test_shorten_list_without_deung():
    from app.rules.chat_guard import _shorten_list

    assert (
        _shorten_list("탁센은 류마티양 관절염, 골관절염, 강직성 척추염, 건염, 발치후 동통에 사용되는 약이에요.")
        == "탁센은 류마티양 관절염, 골관절염, 강직성 척추염 등에 사용되는 약이에요."
    )


def test_to_patient_voice_explain_need():
    from app.rules.chat_guard import to_patient_voice

    assert (
        to_patient_voice("이미 일어나고 있는 천식발작을 경감시키는 약물이 아니므로, 이것을 환자에게 충분히 설명할 필요가 있어요.")
        == "이미 일어나고 있는 천식발작을 경감시키는 약물이 아니에요."
    )


def test_emergency_detects_severe_allergy_and_bleeding():
    for text in [
        "타이레놀 먹고 숨쉬기 힘들어",
        "약 먹고 입술이 부었어요",
        "목이 조이는 느낌이에요",
        "온몸에 두드러기가 났어",
        "와파린 먹는데 피를 토했어",
        "검은 변이 나와요",
        "약 먹고 가슴이 아파요",
        "어지러워서 쓰러질 것 같아",
        # 멈추지 않는 출혈 (실측: 약 검색으로 넘어가 '찾지 못했어요'로 끝남)
        "피가 안멈춰 어떻게?",
        "코피가 계속 안 멈춰요",
        "지혈이 안 돼",
        "출혈이 멈추지 않아요",
        # (2026-12-22, 팀원 dev-agent 패턴) 분량어가 있는 과다복용·자해·뇌졸중 징후·멈추지 않는 코피
        "타이레놀 한 통 다 먹었어",
        "수면제 30알 먹었어",
        "과다복용한 것 같아",
        "아이가 경련을 해요",
        "자해하고 싶어",
        "말이 어눌해지고 팔다리에 힘이 빠져",
        "코피가 한 시간째 안 멈춰",
        # (2026-12-28) 깨워도 안 깨는 의식 저하
        "엄마가 수면제 먹고 깨워도 안 일어나",
        "깨워도 일어나지 않아요",
        "할머니가 불러도 대답이 없어",
        "흔들어도 반응이 없어",
        "아이가 열이 나서 깨워도 계속 처져 있어",
    ]:
        assert check_message(text).emergency, text
    # 정보를 묻는 말·가벼운 증상은 응급이 아니다
    for text in [
        "타이레놀 부작용에 호흡곤란 있어?",
        "탁센 먹고 속쓰림 있으면 어떻게 해?",
        "타이레놀 먹고 두드러기 났는데 어떻게 해야 돼?",
        "목감기에 먹는 약 알려줘",
        "와파린 먹으면 피가 잘 안 멈춰?",
        "와파린 출혈 부작용 있어?",
        "약 다 먹었어요",
        "한 번에 몇 알까지 먹어도 돼요?",
        "경련 부작용 있어?",
        "과다 복용하면 어떻게 돼?",
        # 시간 말만 있거나, 약 먹고 못 일어나는지 묻는 말은 규칙으로 잡지 않는다 (AI 질문 정리가 문맥으로 가름)
        "내 친구가 몇 시간째 게임하는 중이야",
        "아침에 일어나기가 너무 힘들어",
        "술 마시고 늦잠 자서 못 일어났어",
        "수면제 먹으면 다음 날 잘 못 일어나?",
        "수면제 먹고 아침에 못 일어나면 어떡해?",
    ]:
        assert not check_message(text).emergency, text


def test_mentions_name_catches_corrected_typo():
    from app.rules.chat_guard import mentions_name

    assert mentions_name("소염진통정은 염증을 줄여요.", "소염진퉁정")
    assert mentions_name("해열진통정 500mg은 해열 효과가 있어요.", "해열진통정 500mg")
    assert not mentions_name("항응고정은 혈액 응고를 막아요.", "소염진퉁정")


def test_soften_endings_fixes_banmal():
    from app.rules.chat_guard import soften_endings

    assert soften_endings("타이레놀은 아세트아미노펜 성분의 약이야.") == "타이레놀은 아세트아미노펜 성분의 약이에요."
    assert soften_endings("탁센은 진통제야. 부작용이 있어.") == "탁센은 진통제예요. 부작용이 있어요."
    assert soften_endings("의사와 상담해.\n그러면 돼") == "의사와 상담해요.\n그러면 돼요"
    # 이미 해요체이거나 '~해야'는 그대로
    assert soften_endings("상담해야 해요. 먹어도 돼요.") == "상담해야 해요. 먹어도 돼요."
    assert soften_endings("의사와 상의해야.") == "의사와 상의해야."


def test_soften_endings_keeps_questions():
    from app.rules.chat_guard import soften_endings

    assert soften_endings("술은 마셔도 돼?") == "술은 마셔도 돼?"


# ---------- 약을 통째로 물은 답변: 항목별 정리 ----------

_FRANE = (
    "[식약처 의약품 제품 허가정보] 프라네어캡슐(프란루카스트수화물) (에스케이케미칼(주))\n"
    "- 효능: 1. 기관지천식\n2. 알레르기비염\n"
    "- 사용법: 성인 : 1회 112.5 mg을 1일 2회 아침, 저녁 식후 경구투여한다.\n"
    "- 부작용: 1) 쇼크 : 쇼크 또는 아나필락시스모양 증상이 나타날 수 있으므로 주의깊게 관찰한다.\n"
    "3) 간장 : 황달 등을 동반하는 간기능장애가 나타날 수 있으므로 …\n"
    "6) 과민반응 : 때때로 발진, 두드러기, 드물게 가려움 …\n"
    "7) 정신신경계 : 진전, 때때로 두통, 졸음, 어지러움이 나타날 수 있다.\n"
    "- 주의사항: 1. 다음 환자에는 투여하지 말 것.\n1) 이 약 또는 이 약의 구성성분에 과민반응 환자\n"
    "2) 이 약은 유당을 함유하고 있으므로, 갈락토오스 불내성 …\n"
    "4. 일반적 주의\n1) 이 약은 기관지확장제, 스테로이드제 등과는 달리 이미 일어나고 있는 천식발작을 경감시키는 약물이 아니므로 …\n"
    "- 상호작용: 2) CYP3A4를 저해하는 약물(이트라코나졸, 에리트로마이신 등)과 병용투여시 이 약의 혈중농도가 상승할 가능성이 있다."
)


def _frane_fields(**changes):
    fields = {
        "efficacy": ["기관지천식", "알레르기비염"],
        "usage": "성인 1회 112.5mg, 1일 2회 아침·저녁 식후",
        "avoid": ["이 약 성분에 과민반응이 있는 사람", "갈락토오스 불내성이 있는 사람"],
        "caution": [],
        "common_side_effects": ["발진", "두드러기", "두통", "졸음"],
        "serious_side_effects": ["쇼크", "간기능장애"],
        "key_points": ["이미 일어나고 있는 천식발작을 멈추는 약이 아니에요"],
        "interactions": ["이트라코나졸, 에리트로마이신과 같이 먹으면 이 약의 혈중농도가 오를 수 있어요"],
        "special": [],
    }
    fields.update(changes)
    return fields


def test_fixed_replies_use_haeyo():
    # 우리 고정 문구도 AI 답과 같은 해요체 (질문 세트에서 '찾지 못했습니다'가 걸림)
    from app.rules import chat_guard

    for name in ("NO_SOURCE_REPLY", "WEB_NUMBER_REPLY", "UNGROUNDED_REPLY", "SUGGEST_REPLY"):
        assert "습니다" not in getattr(chat_guard, name), name


_E_DRUG = (
    "[식약처 e약은요] 타이레놀정500밀리그람 (한국존슨앤드존슨)\n"
    "- 효능: 감기로 인한 발열 및 동통(통증), 두통, 신경통, 근육통, 월경통에 사용합니다.\n"
    "- 주의사항: 매일 세 잔 이상 정기적 음주자가 이 약 또는 다른 해열진통제를 복용할 때는 의사 또는 약사와 상의하세요. "
    "이 약에 과민증 환자는 복용하지 마세요.\n"
    "- 부작용: 쇽 증상(호흡곤란, 온몸이 붉어짐, 혈관부기, 두드러기 등), 천식발작, 혈소판감소, 과립구감소, 구역, 구토가 나타날 수 있습니다."
)


def test_ensure_warnings_keeps_reply_that_mentions_warning():
    from app.rules.chat_guard import ensure_warnings, interaction_warning

    warning = ((("와파린",), ("아스피린",)), interaction_warning(("와파린", "아스피린"), "출혈 위험이 커질 수 있습니다.", "병용금기"))
    said = "와파린과 아스피린을 함께 먹으면 출혈 위험이 커질 수 있어요."
    assert ensure_warnings(said, [warning]) == said
    assert ensure_warnings("의사와 상담하세요.", [warning]).startswith("와파린과 아스피린은 함께 먹으면 안 되는 조합(병용금기)")
    assert "출혈 위험이 커질 수 있어요." in warning[1]  # 규칙 설명도 해요체로


def test_vet_voice_for_animal_answers():
    # 동물용 약 답변은 상담 대상을 수의사로 (사용자 요청)
    from app.rules.chat_guard import to_vet_voice

    assert to_vet_voice("자세한 건 의사나 약사와 상담하세요.") == "자세한 건 수의사와 상담하세요."
    assert to_vet_voice("복용량은 의사·약사 안내를 따르세요.") == "복용량은 수의사 안내를 따르세요."
    assert to_vet_voice("정확한 내용은 의사 또는 약사와 상담하세요.") == "정확한 내용은 수의사와 상담하세요."
    assert to_vet_voice("처방한 의사에게 바로 연락하세요.") == "처방한 수의사에게 바로 연락하세요."
    # 이미 수의사거나 다른 낱말이면 그대로
    assert to_vet_voice("수의사와 상담하세요.") == "수의사와 상담하세요."
    assert to_vet_voice("의사용 문장") == "의사용 문장"


def test_soften_plain_da_endings():
    from app.rules.chat_guard import soften_endings

    assert soften_endings("확인된 경고가 없다.") == "확인된 경고가 없어요."
    assert soften_endings("함께 먹으면 안 된다.") == "함께 먹으면 안 돼요."
    assert soften_endings("부작용이 있다고 해요.") == "부작용이 있다고 해요."


def test_drops_safe_to_combine_claims():
    # 실측(엘리퀴스): '다른 약과 함께 먹어도 되는 약은 …(예, 딜티아젬, …)은 농도를 더 적게 높일 것으로 기대돼요.'
    from app.rules.chat_guard import drop_overconfident

    reply, dropped = drop_overconfident(
        "강력한 저해제와 함께 복용하면 안 돼요. 다른 약과 함께 먹어도 되는 약은 딜티아젬 등이에요."
    )
    assert dropped and "먹어도 되는" not in reply and "복용하면 안 돼요" in reply


def test_soften_endings_more_formal_endings():
    # 실측: '술을 마시고 머리가 아플 때 먹는 약은 다음과 같습니다.'
    from app.rules.chat_guard import soften_endings

    assert soften_endings("약은 다음과 같습니다.") == "약은 다음과 같아요."
    assert soften_endings("확인했습니다. 알려 드립니다.") == "확인했어요. 알려 드려요."


def test_label_voice_endings_become_haeyo():
    # 실측: AI가 허가정보를 그대로 옮겨 '…입증되었다.', '…병용하지 않는다.', '…영향을 미친다.'
    from app.rules.chat_guard import soften_endings

    assert soften_endings("효과는 입증되었다. 병용하지 않는다. 운전에 영향을 미친다.") == (
        "효과는 입증되었어요. 병용하지 않아요. 운전에 영향을 미쳐요."
    )
    assert soften_endings("주의가 필요하다. 이 약은 수면제이다. 혈중농도를 높인다.") == (
        "주의가 필요해요. 이 약은 수면제예요. 혈중농도를 높여요."
    )
    # 묻는 말은 그대로
    assert soften_endings("같이 먹어도 되었다?") == "같이 먹어도 되었다?"


def test_answer_prompt_tells_ai_missing_food_first():
    # 실측: '우유랑 졸피뎀 같이 먹으면 안 돼?'에 자료가 알코올 주의뿐이라 AI가 우유 이야기 없이 설명서 원문을 옮김
    from app.prompts import PROMPTS

    MEDGEMMA = PROMPTS["medgemma"]

    plain = MEDGEMMA.answer("자료", "2~4문장의")
    assert "[참고]" not in plain


# ---------- 나열 검사: 근거에 없는 항목만 떼기 (실측: 와파린) ----------
_WARFARIN = (
    "[식약처 의약품 제품 허가정보] 제일와파린정(와파린나트륨) (제일약품(주))\n"
    "- 부작용: 3. 이상반응 1) 혈액계\n(1) 조직 또는 기관으로부터의 치명적이거나 치명적이지 않은 출혈 : 과량투여에 의한 출혈, "
    "위장관 및 요도관 출혈이 나타날 수 있다.\n(3) 백혈구감소증이 나타날 수 있다.\n"
    "2) 전신 : 드물게 과민/알레르기 반응, 통증, 부종, 무력증, 발열, 두통, 피로, 졸음, 권태감이 나타날 수 있다.\n"
    "5) 간 및 담도계 : 드물게 간효소의 상승, 간염, 황달, 담즙정체성 간손상이 나타날 수 있다.\n"
)


def test_shock_shown_as_shock():
    from app.rules.chat_guard import plain_shock

    # '쇽'은 쇼크인지 속쓰림인지 헷갈린다 (사용자 지적)
    assert plain_shock("드물게 쇽, 아나필락시스양 증상이 나타날 수 있어요.") == "드물게 쇼크, 아나필락시스양 증상이 나타날 수 있어요."


def test_overconfident_allows_together_claims():
    """'함께 먹을 수 있어요·일반적으로 안전하지만'도 단정 (실측: LFM3 2B 와파린+아스피린). 묻는 말·부정은 그대로."""
    from app.rules.chat_guard import has_overconfident_claim

    assert has_overconfident_claim("와파린은 아스피린과 함께 먹을 수 있어요.")
    assert has_overconfident_claim("같이 복용 가능해요.")
    assert has_overconfident_claim("와파린은 일반적으로 안전하지만, 주의가 필요해요.")
    assert has_overconfident_claim("같이 먹어도 되지만 조심하세요.")
    assert not has_overconfident_claim("같이 먹을 수 있는지 약사에게 확인하세요.")
    assert not has_overconfident_claim("임부에게는 안전하지 않아요.")
    assert not has_overconfident_claim("소아에 대한 안전성은 확립되어 있지 않아요.")
    assert not has_overconfident_claim("이 약은 식사와 관계없이 먹을 수 있어요.")
    assert not has_overconfident_claim("함께 복용하면 출혈이 늘 수 있어요.")


def test_drop_sentences_removes_dangling_join():
    """문장을 빼면 다음 문장 맨 앞의 '다만·하지만'도 뗀다 (실측: LFM3 '…함께 먹을 수 있어요. 다만, 알칼리제제나…')."""
    from app.rules.chat_guard import drop_overconfident

    reply = "와파린은 아스피린과 함께 먹을 수 있어요. 다만, 알코올과 먹으면 위장관 손상이 생길 수 있어요."
    assert drop_overconfident(reply) == ("알코올과 먹으면 위장관 손상이 생길 수 있어요.", True)
    # 빠진 문장이 없으면 이음말은 그대로
    assert drop_overconfident("출혈이 생길 수 있어요. 다만, 드물어요.")[0] == "출혈이 생길 수 있어요. 다만, 드물어요."


def test_oral_administration_becomes_patient_words():
    """'경구투여'는 '복용'으로 바꿔 문장을 살린다 (실측 LFM3: 졸피뎀 먹는 때를 말한 문장이 '투여' 때문에 빠짐)."""
    from app.rules.chat_guard import to_patient_voice

    assert to_patient_voice("취침 바로 직전에 경구투여해야 효과가 빨라요.") == "취침 바로 직전에 복용해야 효과가 빨라요."


def test_fact_echo():
    """도구 사실 줄('[오늘] …', '[질문 분류: …]')을 옮겨 적은 문장은 답으로 보내지 않는다 (실측 chat-1250)."""
    from app.rules.chat_guard import is_fact_echo

    assert is_fact_echo("[오늘] 2026년 12월 29일 (20261229)")
    assert is_fact_echo("[질문 분류: 음식·생활] 약이 아니라 음식·음료·생활 습관이 괜찮은지 묻는 질문이라")
    assert not is_fact_echo("[타이레놀정] 해열진통제예요.")


def test_stream_skips_copied_fact_lines():
    """AI가 사실 줄을 옮겨 적으면 그 줄(같은 줄의 뒷문장까지)은 화면에 보내지 않는다."""
    from app.providers.llm.base import LLMProvider
    from app.services.chat.reply import _stream_reply

    class _Echo(LLMProvider):
        def chat(self, system, turns):
            return ""

        def chat_json(self, system, turns, schema, max_tokens=None):
            return {}

        def chat_stream(self, system, turns):
            yield "[오늘] 2026년 12월 29일 (20261229)\n"
            yield "[질문 분류: 음식·생활] 약 자료는 찾지 않았음. 일반 건강 지식으로 바로 답하면 됨.\n"
            yield "녹차의 탄닌은 철분 흡수를 방해할 수 있어요.\n"

    stream = _stream_reply(_Echo(), "", [], "", check_numbers=False)
    try:
        while True:
            next(stream)
    except StopIteration as end:
        text, blocked, _ = end.value
    assert not blocked
    assert text == "녹차의 탄닌은 철분 흡수를 방해할 수 있어요."


def test_cut_fact_echo_in_joined_answer():
    """약마다 쓰는 증상 답의 끝맺음에 옮겨 적은 사실 표시는 거기서부터 버린다 (실측 2026-12-30)."""
    from app.rules.chat_guard import cut_fact_echo

    text = "목이 쓰릴 때는 가글을 하세요. 궁금하면 문의해 주세요. [앞 답에서 보여 준 약: 에스코판정, 싸이베린정]"
    assert cut_fact_echo(text) == "목이 쓰릴 때는 가글을 하세요. 궁금하면 문의해 주세요."
    assert cut_fact_echo("[질문 분류: 음식·생활] 약이 아니라 …") == ""
    assert cut_fact_echo("괄호 [참고] 는 그대로 둬요.") == "괄호 [참고] 는 그대로 둬요."


def test_compact_per_drug_symptom_answer():
    """AI에게 넘기는 대화 기록에서 약마다 쓴 증상 답의 약 줄·주의사항 칸은 약 이름 한 줄로 (실측 2026-12-30)."""
    from app.rules.chat_guard import compact_code_lists

    text = (
        "속이 쓰리시군요.\n\n- **에스코판정** — 속쓰림에 먹는 약이에요.\n- **싸이베린정** — 위통에 먹는 약이에요.\n\n"
        "**주의사항 및 부작용**\n- **에스코판정** — 7세 이하는 먹지 마세요.\n\n물을 자주 드세요.\n\n"
        "**근거** 우리 약 데이터에서 효능 글이 '속쓰림'과 잘 맞는 약이에요: **에스코판정**, **싸이베린정**. 효능 원문은 근거 카드를 누르면 볼 수 있어요."
    )
    assert compact_code_lists(text) == "속이 쓰리시군요.\n\n물을 자주 드세요.\n\n[앞 답에서 보여 준 약: 에스코판정, 싸이베린정]"


# ---------- (2026-12-31) 항목별 정리를 다시 씀: 칸 검사 ----------


def test_no_self_stop_for_prescription_drugs():
    from app.rules.chat_guard import RX_STOP, no_self_stop

    assert (
        no_self_stop("두드러기 증상이 나타났다면 즉시 와파린 복용을 중단하고 의사 또는 약사와 상담하세요.")
        == f"두드러기 증상이 나타났다면 {RX_STOP}"
    )
    assert no_self_stop("와파린을 끊으세요.") == RX_STOP
    assert no_self_stop("출혈이 나타날 수 있어요.") == "출혈이 나타날 수 있어요."


def test_compose_overview_makes_labeled_lines():
    from app.rules.chat_guard import SUMMARY_CONSULT, compose_overview

    reply = compose_overview(_frane_fields(), _FRANE, title="프라네어캡슐 정리")
    assert reply.startswith("프라네어캡슐 정리\n\n- **효능**: 기관지천식, 알레르기비염에 쓰는 약이에요.\n- **용법**: 설명서에는 ")
    assert "- **먹으면 안 되는 사람**: 이 약 성분에 과민반응이 있는 사람, 갈락토오스 불내성이 있는 사람" in reply
    assert "- **흔한 부작용**: 발진, 두드러기, 두통, 졸음 등" in reply
    assert "- **드물지만 심한 부작용**: 쇼크, 간기능장애 등. 이런 증상이 나타나면" in reply
    assert "- **꼭 알아 둘 것**: 이미 일어나고 있는 천식발작을 멈추는 약이 아니에요." in reply
    assert "- **같이 먹을 때 주의**: 이트라코나졸" in reply
    assert reply.endswith(SUMMARY_CONSULT)
    # 묶음 사이는 빈 줄
    assert reply.count("\n\n") == 5


def test_compose_overview_drops_ungrounded_items():
    from app.rules.chat_guard import compose_overview

    reply = compose_overview(
        _frane_fields(
            # 근거에 없는 증상·사람·숫자는 뺀다
            common_side_effects=["발진", "변비"],
            serious_side_effects=["심근경색"],
            avoid=["간 질환이 있는 사람"],
            usage="성인 1회 2정, 1일 3회",
            key_points=["안전한 약이라 괜찮아요"],
        ),
        _FRANE,
    )
    assert "- **흔한 부작용**: 발진 등" in reply and "변비" not in reply
    assert "심한 부작용" not in reply and "먹으면 안 되는 사람" not in reply
    assert "용법" not in reply and "꼭 알아 둘 것" not in reply


def test_compose_overview_needs_two_lines():
    from app.rules.chat_guard import compose_overview

    # 확인된 줄이 하나뿐이면 None (글로 답하는 방식으로 돌아간다)
    # 상호작용 항목이 있으면 AI가 비워도 설명서 괄호 속 약 이름으로 한 줄을 만들므로, 상호작용이 없는 설명서로 본다
    no_interaction = _FRANE.split("\n- 상호작용")[0]
    assert compose_overview({"efficacy": ["기관지천식"]}, no_interaction) is None
    assert compose_overview(None, _FRANE) is None


def test_compose_overview_cleans_copied_label_fragments():
    # 실측: AI가 설명서 문장을 칸에 그대로 잘라 넣은 경우
    from app.rules.chat_guard import compose_overview

    context = _FRANE.replace(
        "2) 이 약은 유당을 함유하고 있으므로, 갈락토오스 불내성 …\n",
        "2) 이 약은 유당을 함유하고 있으므로, 갈락토오스 불내성 …\n"
        "2. 다음 환자에는 신중히 투여할 것 이 약은 황색5호(Sunset Yellow FCF)를 함유하고 있으므로 이 성분에 과민한 환자\n"
        "7. 소아에 대한 투여 저체중출생아, 신생아, 영아 또는 소아에 대한 안전성은 확립되어 있지 않다(사용경험이 많지 않다.).\n",
    )
    reply = compose_overview(
        _frane_fields(
            usage="성인 : 프란루카스트수화물로서 1회 112.5 mg을 1일 2회 아침, 저녁 식후 경구투여한다. 증상에 따라 적절히 증감한다",
            avoid=["이 약은 유당을 함유하고 있으므로, 갈락토오스 불내성 환자", "황색5호 (Yellow 5)"],
            caution=["황색5호 (Yellow 5)"],
            common_side_effects=["이상반응", "발진"],
            key_points=[
                "이미 시작된 발작을 멈추는 약이 아니에요",
                "대발작이 일어난 경우는 기관지확장제 또는 스테로이드제를",  # 칸 길이에 걸려 잘린 조각
            ],
            interactions=["CYP3A4를 저해하는 약물", "CYP3A4에 의해 대사되어"],  # 문장이 아닌 조각
            special=["저체중출생아, 신생아, 영아 또는 소아에 대한 안전성은 확립되어 있지 않다(사용경험이 많지 않다.)"],
        ),
        context,
    )
    # 용법은 첫 문장에서 성분명·'경구투여한다'를 뺀다
    assert '- **용법**: 설명서에는 "성인 1회 112.5 mg을 1일 2회 아침, 저녁 식후"라고' in reply
    # 앞 이유·괄호 영어·'환자'를 다듬고, '신중히 투여' 쪽 황색5호는 먹으면 안 되는 사람에 넣지 않는다
    assert "- **먹으면 안 되는 사람**: 갈락토오스 불내성이 있는 사람\n" in reply
    assert "- **조심할 사람**: 황색5호" in reply and "Yellow" not in reply
    assert "- **흔한 부작용**: 발진 등" in reply
    # 끝맺지 못한 조각은 빼고, '~않다'는 해요체로
    assert "- **꼭 알아 둘 것**: 이미 시작된 발작을 멈추는 약이 아니에요.\n" in reply
    assert "안전성은 확립되어 있지 않아요." in reply and "사용경험" not in reply
    # 상호작용 조각뿐이면 설명서 괄호 속 약 이름으로 안내한다
    assert "- **같이 먹을 때 주의**: 설명서에 이트라코나졸, 에리트로마이신 등과 함께 쓸 때 주의하라고 적혀 있어요." in reply


def test_compose_overview_splits_cut_terms():
    # 실측: 설명서 글을 칸 길이까지 잘라 넣음 ('…신경통, 근', '쇽 증상(호흡곤란, 온몸이', '혈액계 : 백혈구감소', 'ALT의 상')
    from app.rules.chat_guard import compose_overview

    reply = compose_overview(
        {
            "efficacy": ["감기로 인한 발열 및 동통(통증), 두통, 신경통, 근"],
            "common_side_effects": ["쇽 증상(호흡곤란, 온몸이", "구역", "구토"],
            "serious_side_effects": ["천식발작", "혈소판감소"],
        },
        _E_DRUG,
        consult=False,
    )
    assert "- **효능**: 감기로 인한 발열 및 동통, 두통, 신경통, 근육통에 쓰는 약이에요." in reply  # 잘린 '근'은 설명서에서 이어 붙임
    # 심한 증상(쇽)은 흔한 부작용에 넣지 않고, 조사로 끝난 조각('온몸이')도 뺀다
    assert "- **흔한 부작용**: 구역, 구토 등" in reply

    reply = compose_overview(
        _frane_fields(
            common_side_effects=["쇼크", "혈액계 : 백혈구감소", "발진"],
            serious_side_effects=["쇼크", "간장 : 황달, AST, ALT의 상"],
        ),
        _FRANE,
    )
    assert "- **흔한 부작용**: 발진 등" in reply
    assert "- **드물지만 심한 부작용**: 쇼크, 황달 등." in reply


def test_compose_overview_e_drug_people_by_sentence():
    # e약은요에는 '투여하지 말 것' 같은 구분 제목이 없어 문장으로 가른다
    # (실측: '상의하세요' 문장의 음주자를 먹으면 안 되는 사람에 넣고, '…복용할'·'위장출혈을 일으킬 수 있음'을 사람 칸에 넣음)
    from app.rules.chat_guard import compose_overview

    reply = compose_overview(
        {
            "efficacy": ["두통"],
            "avoid": ["매일 세 잔 이상 정기적 음주자", "이 약에 과민증 환자"],
            "caution": ["매일 세 잔 이상 정기적 음주자가 이 약 또는 다른 해열진통제를 복용할", "위장출혈을 일으킬 수 있음", "매일 세 잔 이상 정기적 음주자"],
        },
        _E_DRUG,
        consult=False,
    )
    assert "- **먹으면 안 되는 사람**: 이 약에 과민증이 있는 사람\n" in reply
    assert "- **조심할 사람**: 매일 세 잔 이상 정기적 음주자" in reply
    assert "복용할" not in reply and "위장출혈" not in reply


def test_compose_overview_ignores_symptoms_inside_parentheses():
    # 실측: '쇽 증상(호흡곤란, 혈압강하, 느린 맥, 식은땀, 부기)'을 쉼표로 먼저 나눠 '느린 맥, 식은땀'이 흔한 부작용으로 나옴
    from app.rules.chat_guard import compose_overview

    reply = compose_overview(
        {"efficacy": ["두통"], "common_side_effects": ["쇽 증상(호흡곤란, 혈압강하, 느린 맥, 식은땀, 부기)", "구토"]},
        _E_DRUG + " 혈압강하, 느린 맥, 식은땀, 부기",
        consult=False,
    )
    assert "- **흔한 부작용**: 구토 등" in reply and "식은땀" not in reply


def test_overview_drops_cut_off_pieces():
    # 실측(와파린·타이레놀 항목별 정리): 칸 길이에서 잘린 조각이 그대로 보였다
    from app.rules.chat_guard import _person, _person_pieces, _terms, _usage

    # 닫히지 않은 괄호는 그 앞에서 자른다
    assert [_person(p) for p in _person_pieces("활동적인 궤양형성 또는 명백한 출혈과 관련되는 출혈경향 환자 (출혈의 위")] == [
        "활동적인 궤양형성 또는 명백한 출혈과 관련되는 출혈경향이 있는 사람"
    ]
    # 목록을 한 칸에 넣고 잘렸으면 마지막 조각('이러한')을 뺀다
    assert _person_pieces("감정불안, 고령자, 허약자, 활동성 결핵, 중증 당뇨병, 위장관궤양 질환, 이러한") == [
        "감정불안", "고령자", "허약자", "활동성 결핵", "중증 당뇨병", "위장관궤양 질환",
    ]
    # 이어지는 말로 끝난 낱말 조각은 뺀다
    context = "조직또는기관으로부터의치명적이거나중대한출혈,피부괴사"
    fields = {"serious_side_effects": ["조직 또는 기관으로부터의 치명적이거나", "피부괴사"]}
    assert _terms(fields, "serious_side_effects", context) == ["피부괴사"]
    # 용법: '복용'을 빼면 '…직접'으로 끝나는 경우는 남기고, 끝맺지 못한 괄호 덧말은 뺀다
    assert _usage("성인은 1회 1~2포씩 1일 3~4회 물 없이 혀 위에 놓고 직접 복용").endswith("직접 복용")
    assert _usage("성인 : 1회 112.5 mg을 1일 2회 아침, 저녁 식후 경구투여한다.") == "성인 1회 112.5 mg을 1일 2회 아침, 저녁 식후"
    assert _usage("1일 2~5 mg, 1일 2~10 mg (개인별로 차이가 있으나)") == "1일 2~5 mg, 1일 2~10 mg"
    # 칸 길이(70자)를 다 채운 용법은 마지막 복용량(과 바로 뒤 괄호)까지만
    cut = "만 12세 이상 소아 및 성인은 1회 1~2포씩 1일 3~4회(4-6시간 마다) 필요 시 물 없이 혀 위에 올려 놓고 녹여서 복"
    assert len(cut) >= 69 and _usage(cut) == "만 12세 이상 소아 및 성인은 1회 1~2포씩 1일 3~4회(4-6시간 마다)"


def test_overview_completes_cut_fields_from_label():
    # JSON 스키마의 칸 길이(maxLength)가 낱말 중간에서 끊는다 → 설명서 원문에서 이어 붙인다 (실측: 자렐토)
    from app.rules.chat_guard.overview import _overview_line
    from app.rules.chat_guard import _plain

    context = (
        "- 효능: 1. 비판막성 심방세동 환자에서 뇌졸중 및 전신 색전증의 위험 감소\n"
        "2. 하지의 주요 정형외과 수술(슬관절 또는 고관절 치환술)을 받은 성인 환자의 정맥혈전색전증 예방\n"
        "- 사용법: 이 약 10 mg은 식사와 관계없이 투여하며, 15 mg 및 20 mg은 식사와 함께 투여한다.\n"
        "- 부작용: 4) 국외 시판후 조사 다음 이상반응들이 보고되었다. 소아: 출혈 후 빈혈, 두통\n"
        "- 주의사항: 2. 다음 환자에는 투여하지 말 것.\n"
        "1) 이 약의 주성분 또는 구성성분에 과민반응이 있는 환자\n"
        "2) 임상적으로 유의한 출혈 환자(예, 두개내 출혈, 위장관 출혈)\n"
        "- 상호작용: 강력한 CYP3A4 억제제인 아졸계 항진균제(예, 케토코나졸, 이트라코나졸)의 병용투여를 피한다."
    )
    plain = _plain(context)
    fields = {
        # 30자에서 끊김 ('…색전증의 위'), 괄호 덧말 뒤가 끊김
        "efficacy": ["비판막성 심방세동 환자에서 뇌졸중 및 전신 색전증의 위", "하지의 주요 정형외과 수술(슬관절 또는 고관절 치환술)"],
        "usage": "이 약 10 mg은 식사와 관계없이 투여하며, 15 mg 및 20 mg은 식사와 함께 투여한다.",
        "avoid": ["이 약의 주성분 또는 구성성분에 과민반응이 있는 환자", "임상적으로 유의한 출혈 환자(예, 두개내 출혈, 위장관 출혈)"],
        # 설명서 구성 말은 부작용이 아니다
        "common_side_effects": ["국외 시판후 조사 다음 이상", "소아", "출혈 후 빈혈", "두통"],
        "interactions": [],
    }
    assert _overview_line("efficacy", fields, context, plain, False) == (
        "비판막성 심방세동 환자에서 뇌졸중 및 전신 색전증의 위험 감소, "
        "하지의 주요 정형외과 수술을 받은 성인 환자의 정맥혈전색전증 예방에 쓰는 약이에요."
    )
    # '…함께 투여한다'에서 '투여'만 빼면 '…함께'로 끝나 잘린 것처럼 보인다
    assert '식사와 함께 복용"' in _overview_line("usage", fields, context, plain, False)
    # '있는 환자' → '있는 사람' ('있는이 있는 사람'이 아니게), 괄호가 붙은 '환자'도 바꾸고 괄호 속 쉼표에서 나누지 않는다
    assert _overview_line("avoid", fields, context, plain, False) == (
        "이 약의 주성분 또는 구성성분에 과민반응이 있는 사람, 임상적으로 유의한 출혈이 있는 사람(예, 두개내 출혈, 위장관 출혈)"
    )
    assert _overview_line("common_side_effects", fields, context, plain, False) == "출혈 후 빈혈, 두통 등"
    # 설명서 괄호 속 '(예, 케토코나졸, …)'의 '예'는 약 이름이 아니다
    assert _overview_line("interactions", fields, context, plain, False).startswith("설명서에 케토코나졸, 이트라코나졸 등과")


def test_overview_joins_items_split_mid_word():
    """AI가 설명서 글을 낱말 중간에서 끊고 다음 항목에 이어 쓰면 다시 붙인다. 원문에서 쉼표로 나뉜 항목은 그대로 (실측 E4B 클래신정, 2026-12-16)."""
    from app.rules.chat_guard.overview_cells import _join_split_items

    context = (
        "효능: 유효균종 황색포도구균, 스트렙토콕쿠스 피오게네스(그룹 A-베타용혈성), 리스테리아\n"
        "투여하지 말 것: 마크로라이드계 항생물질에 과민반응의 병력이 있는 환자\n"
        "부작용: 발진, 가려움, 복부팽감, 구역"
    )
    assert _join_split_items(["황색포도구균, 스트렙토콕쿠스 피", "오게네스(그룹 A-베타용혈성), 리스테리아"], context) == [
        "황색포도구균, 스트렙토콕쿠스 피오게네스(그룹 A-베타용혈성), 리스테리아"
    ]
    # 원문에 띄어쓰기가 있던 자리는 띄어서 붙인다
    assert _join_split_items(["항생물질에 과민반응의", "병력이 있는 환자"], context) == ["항생물질에 과민반응의 병력이 있는 환자"]
    assert _join_split_items(["발진, 복부팽", "감, 구역"], context) == ["발진, 복부팽감, 구역"]
    # 쉼표로 끝났거나 원문에서 이어지지 않는 항목은 붙이지 않는다
    assert _join_split_items(["발진,", "가려움"], context) == ["발진,", "가려움"]
    assert _join_split_items(["발진", "가려움"], context) == ["발진", "가려움"]


def test_compose_overview_uses_given_cell_limits():
    """항목별 정리가 실제로 건 칸 글자 수 제한(limits)으로 잘림을 본다: 예전 값(흔한 부작용 15자)이면 잘렸다고 보던 칸도 40자 제한이면 온전하다."""
    from app.rules.chat_guard import compose_overview

    context = (
        "[식약처 e약은요] 예시정 (예시)\n"
        "- 효능: 두통, 치통, 생리통에 사용합니다.\n"
        "- 부작용: 발진, 가려움, 구역, 구토, 설사, 복통이 나타날 수 있습니다."
    )
    fields = {"efficacy": ["두통, 치통, 생리통"], "common_side_effects": ["발진, 가려움, 구역, 구토"]}
    reply = compose_overview(fields, context, consult=False, limits={"common_side_effects": 40})
    assert "- **흔한 부작용**: 발진, 가려움, 구역, 구토 등" in reply


def test_overview_schema_limits_match_rules():
    """칸 글자 수 제한은 칸마다 넉넉하게 걸고(2026-12-16), 규칙도 같은 값으로 잘림을 본다."""
    from app.services.chat.overview import OVERVIEW_MAX, _OVERVIEW_SCHEMA

    props = _OVERVIEW_SCHEMA["properties"]
    for key, size in OVERVIEW_MAX.items():
        field = props[key]
        assert (field.get("items") or field)["maxLength"] == size, key
    assert OVERVIEW_MAX["common_side_effects"] == 40 and OVERVIEW_MAX["efficacy"] == 60

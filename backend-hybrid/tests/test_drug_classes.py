"""약 분류 사전·병용 질문 안전망 테스트 (순수 함수)."""

from app.rules.drug_classes import asked_drugs, ensure_interaction_caution

# 아스피린 설명서: 와파린 대신 '항응고제'로 적혀 있다 (실측 문장)
ASPIRIN = (
    "[식약처 e약은요] 아스피린프로텍트정100밀리그람 (바이엘코리아)\n"
    "- 효능: 혈전 생성 억제\n"
    "- 상호작용: 비스테로이드성 소염진통제는 이 약과 병용 투여 시 출혈이 증가되거나 신기능이 감소될 수 있으므로 함께 사용하지 않습니다.\n"
    "항응고제, 혈전용해제, 다른 혈소판응집억제제, 지혈제를 복용하는 사람은 의사와 상의하십시오."
)
QUESTION = "와파린이랑 아스피린 같이 먹어도 돼?"


def test_asked_drugs_in_order():
    assert [n for n, _ in asked_drugs(QUESTION)][:2] == ["와파린", "아스피린"]


def test_caution_added_when_reply_misses_the_other_drug():
    """AI 답에 와파린 이야기가 없으면 설명서의 '항응고제' 대목을 원문으로 앞에 붙인다 (실측: LFM3 단정 문장이 빠진 뒤)."""
    reply, added = ensure_interaction_caution("알코올과 먹으면 위장관 손상이 생길 수 있어요.", QUESTION, ASPIRIN)
    assert added
    assert reply.startswith("아스피린프로텍트정100밀리그람 설명서의 같이 먹을 때 주의에 '")
    assert "항응고제" in reply and "와파린은 항응고제예요." in reply
    assert "상의하세요" in reply and reply.endswith("위장관 손상이 생길 수 있어요.")
    # 그 대목에 '출혈'이 없으면 출혈 이야기는 지어 붙이지 않는다
    assert "출혈이 늘" not in reply
    # 아스피린 자신의 설명서의 '다른 혈소판응집억제제'를 아스피린 안내로 붙이지 않는다
    assert reply.count("설명서의 같이 먹을 때 주의") == 1


def test_no_caution_when_reply_covers_it_or_not_interaction():
    assert not ensure_interaction_caution("와파린과 아스피린은 같이 먹으면 출혈 위험이 커져요.", QUESTION, ASPIRIN)[1]
    assert not ensure_interaction_caution("아스피린은 혈전을 막아요.", "아스피린 뭐야?", ASPIRIN)[1]
    # 사전에 없는 약이면 그대로
    assert not ensure_interaction_caution("x", "타이레놀이랑 아스피린 같이 먹어도 돼?", ASPIRIN)[1]

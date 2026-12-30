"""약마다 쓰는 증상 답(services/chat/symptom_answer)의 정리 규칙."""

from app.services.chat.symptom_answer import _without_drug_lines


def test_closing_drops_repeated_drug_lines():
    # (2026-12-30) 끝맺음 칸에 약 목록을 또 쓰면 뺀다 — 카드를 못 본 채 작용을 지어냈음
    names = ["에스코판정", "파모콤푸츄정", "싸이베린정(디시클로민)"]
    closing = (
        "목을 헹구세요. 궁금하면 문의해 주세요.\n\n- **에스코판정** — 위장 장애에 사용됩니다.\n"
        "- **파모콤푸츄정** — 위장 운동을 돕고\n싸이베린정 — 위산 억제"
    )
    assert _without_drug_lines(closing, names) == "목을 헹구세요. 궁금하면 문의해 주세요."
    # 약 이름으로 시작하는 보통 문장은 남긴다
    assert _without_drug_lines("에스코판정 같은 약은 약사와 상의하세요.", names) == "에스코판정 같은 약은 약사와 상의하세요."


def test_closing_drops_bracketed_drug_names():
    # (2026-12-30) 대화 기록의 '[앞 답에서 보여 준 약: …]'을 흉내 낸 '[약, 약, 약]' 줄도 뺀다 (보통 괄호 줄은 남김)
    names = ["에스코판정", "파모콤푸츄정", "싸이베린정"]
    assert _without_drug_lines("병원에 가 보세요. \n[에스코판정, 파모콤푸츄정, 싸이베린정]", names) == "병원에 가 보세요."
    assert _without_drug_lines("병원에 가 보세요.\n[참고] 물을 드세요.", names) == "병원에 가 보세요.\n[참고] 물을 드세요."

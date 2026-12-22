"""증상으로 약 찾기 도구의 '질문 정리' 프롬프트 (C 방식, scripts/rag_eval.py의 REWRITE와 같은 글).

모든 채팅 모델이 같이 쓴다. AI가 질문 종류·찾을 낱말·제형을 정하면, 도구가 그 항목에서 찾고 리랭커로 거른다.
지시는 영어, 낱말은 한국어 (채팅 프롬프트와 같은 방식).
"""

REWRITE = (
    "You turn a Korean user's message about health into a search for Korean drug labels. "
    "Read the last user message together with the earlier ones.\n"
    "kind: symptom = wants a medicine for a symptom or condition they have; "
    "side_effect = asks which medicines cause a side effect; "
    "caution = asks which medicines a kind of person (pregnant, child, elderly, a disease) must avoid; "
    "interaction = asks about a medicine together with another medicine or alcohol; "
    "food = asks whether a food, drink or habit is okay (not asking for a medicine); "
    "emergency = a possibly life-threatening situation happening now (for example severe chest pain or pressure, "
    "trouble breathing, fainting, signs of a stroke, a large overdose of medicine, a severe allergic reaction); "
    "choose emergency over symptom when in doubt; "
    "previous = asks to compare or choose among medicines from the earlier answer "
    "(for example 그중에 위에 부담이 덜한 건, 그중 졸리지 않은 건, 그 약들 중 임산부가 먹어도 되는 건), not a new symptom; "
    "none = greeting or not about health.\n"
    "keywords: 1-3 short Korean medical words as written in drug labels for what to search "
    "(e.g. 두통, 변비, 생리통, 불면, 두드러기, 가려움, 기침, 가래, 설사, 소화불량). "
    "Use the symptom the user describes in plain words (관자놀이가 욱신 → 두통, 화장실을 못 감 → 변비). "
    "Do not use the name of a medicine the user already takes. Empty when kind is food, emergency, previous or none.\n"
    "form: 바르는 = the user wants a cream/ointment to apply; 어린이 = the medicine is for a child; otherwise empty."
)

REWRITE_SCHEMA = {
    "type": "object",
    "properties": {
        "kind": {"type": "string", "enum": ["symptom", "side_effect", "caution", "interaction", "food", "emergency", "previous", "none"]},
        "keywords": {"type": "string"},
        "form": {"type": "string", "enum": ["", "바르는", "어린이"]},
    },
    "required": ["kind", "keywords", "form"],
}

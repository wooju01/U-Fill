"""알약 사진 읽기(Qwen2.5-VL 3B) 프롬프트 (표준 라이브러리만 쓴다).

prompts/common.py와 같은 규칙: 지시는 영어, 예시 답은 넣지 않는다 (예시를 넣으면 작은 모델이 예시 값을 베낌 — 채팅 실측).
고르는 값은 영어로 두고 코드가 식약처 한국어 이름으로 바꾼다(rules/pill_match.EN_*, 사용자 결정 2026-12-18).
실측(알약 3장): 한국어 값이면 3장 다 '정제'·동그란 약에 '오각형', 영어 값이면 제형·모양·색이 맞음.
각인은 제형·모양·색 뒤에 묻는다 — 맨 앞에 묻고 '모르면 비워라'를 붙였더니 3장 다 빈칸(실측), 이 순서면 MODC·TON을 읽음.
출력 모양은 JSON 스키마로 강제한다.
"""

from app.rules.pill_match import EN_COLORS, EN_FORMS, EN_LINES, EN_SHAPES

PILL_LOOK = (
    "Look at the pill in this photo. Describe only what you can actually see. Answer in JSON with keys: "
    '"form" (tablet / hard capsule / soft capsule), "shape", "colors", '
    '"imprint" (letters or numbers printed or engraved on the pill, copied exactly character by character, '
    "Korean if Korean; empty string if none or unreadable), "
    '"score_line".'
)


def pill_look_schema() -> dict:
    """출력 JSON 스키마. 키 순서가 곧 모델이 쓰는 순서라 각인을 뒤에 둔다."""
    return {
        "type": "object",
        "properties": {
            "form": {"type": "string", "enum": list(EN_FORMS)},
            "shape": {"type": "string", "enum": list(EN_SHAPES)},
            "colors": {"type": "array", "items": {"type": "string", "enum": list(EN_COLORS)}, "maxItems": 2},
            "imprint": {"type": "string", "maxLength": 40},
            "score_line": {"type": "string", "enum": list(EN_LINES)},
        },
        "required": ["form", "shape", "colors", "imprint", "score_line"],
    }

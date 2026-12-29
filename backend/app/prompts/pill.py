"""알약 사진 읽기 프롬프트 (표준 라이브러리만 쓴다). 두 지시 모두 Qwen3.5-4B에 따로 묻는다 (사용자 결정 2026-12-24, 12-23에는 MedGemma 2 E4B).

① 겉모습(모양·색·제형·분할선) — `PILL_LOOK`
   분할선 칸에는 무엇이 분할선인지 설명을 붙였다(사용자 결정 2026-12-28). 실측(자나팜정 뒷면 원본 1장): 칸 이름만 주면
   또렷한 분할선을 '없음'으로 읽고(원형으로 자름·타원형으로 세움 둘 다), 설명을 붙이면 세 가지 자르기 모두 '있음'.
   분할선 없는 알약에 '있음'을 지어내는지는 아직 재지 않았다
② 각인 — `PILL_IMPRINT` (답의 다른 칸은 버리고 각인만 쓴다)

prompts/common.py와 같은 규칙: 지시는 영어, 예시 답은 넣지 않는다.
실측(알약 19조각, 2026-12-21): 한국어 겉모습 지시는 예시 '"하양, 노랑"처럼'을 베껴 노란 알약에 '하양, 노랑'을 답해 색 12/19,
같은 내용의 영어 지시(예시 없음, '포장·반사광 말고 알약 자체의 색')는 색 18/19.
고르는 값은 영어로 두고 코드가 식약처 한국어 이름으로 바꾼다(rules/pill_match.EN_*). 못 읽으면 빈 글("").
각인은 예전(한 모델이 다 읽던 때) 지시를 그대로 쓴다(2026-12-22~23엔 olmOCR-2 7B에 줬음) — JSON 강제(2-A)·형식 완화(2-B, '추측하지 마' 줄 포함)와 견줘
결과가 같거나 흐린 각인을 하나 더 읽었다(오로친 'OS', 실측). 대신 한 장에 약 3초 더 걸린다. 출력 모양은 JSON 스키마로 강제한다.
각인 칸에는 '알약 자체의 글자만, 포장·은박에 찍힌 글자는 무시'를 붙였다(2026-12-22). 실측: 기울어진 캡슐을 네모로 고르면 귀퉁이에
은박 제조번호 '25007'이 들어가 각인을 '250'으로 읽어 엉뚱한 캡슐이 80점대, 정답(MXD)은 1,494위. 붙인 뒤 20조각에서 엉뚱한 글자 1→0,
대신 흐린 각인을 빈칸으로 둔 것 2번(MXD·오로친 'OS'). 작은 사진을 키워 보내기는 없는 글자를 지어내(3번, 'QXW') 넣지 않았다.
같은 지시로 Qwen3.5-4B에 세운 31조각을 물으니 각인 22조각 중 16개 정답(olmOCR이 못 읽던 F7·RM·OST 포함), 각인 없는 7조각은 모두 빈칸.
같은 지시로 MedGemma 2 E4B에 물어도 각인은 같은 점수(16·일부 1·틀림 5, 빈칸 7/7), 겉모습은 색 22/31로 Qwen(30/31)보다 틀림.
"""

from app.rules.pill_match import EN_COLORS, EN_FORMS, EN_LINES, EN_SHAPES

PILL_LOOK = (
    "This photo shows one pill, cropped. Describe only its appearance, not any letters or numbers on it. "
    'Answer in JSON with keys: "form" (tablet / hard capsule / soft capsule), "shape", '
    '"colors" (the color of the pill itself, not the package or reflections), '
    '"score_line" (a straight groove pressed across the pill, a break line: "single" if one line crosses it, '
    '"cross" if two lines cross, "none" only if the surface has no groove). '
    "Use an empty string if you cannot tell."
)

PILL_IMPRINT = (
    "Look at the pill in this photo. Describe only what you can actually see. Answer in JSON with keys: "
    '"form" (tablet / hard capsule / soft capsule), "shape", "colors", '
    '"imprint" (letters or numbers printed or engraved on the pill, copied exactly character by character, '
    "Korean if Korean; only text on the pill itself, ignore any text printed on the package or foil around it; "
    "empty string if none or unreadable), "
    '"score_line".'
)


def _choice(values) -> dict:
    """정해진 값 중 하나, 모르면 빈 글."""
    return {"type": "string", "enum": [*values, ""]}


def pill_look_schema() -> dict:
    """① 겉모습 출력 JSON 스키마. 각인 칸은 없다 (Qwen이 읽은 각인은 쓰지 않음 — 지어낸 적이 있음, 실측)."""
    return {
        "type": "object",
        "properties": {
            "form": _choice(EN_FORMS),
            "shape": _choice(EN_SHAPES),
            "colors": {"type": "array", "items": {"type": "string", "enum": list(EN_COLORS)}, "maxItems": 2},
            "score_line": _choice(EN_LINES),
        },
        "required": ["form", "shape", "colors", "score_line"],
    }


def pill_imprint_schema() -> dict:
    """② 각인 출력 JSON 스키마. 시험한 모양 그대로 둔다 (키 순서가 곧 쓰는 순서라 각인을 뒤에)."""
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

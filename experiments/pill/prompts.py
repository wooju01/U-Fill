"""비교할 프롬프트. cur는 시험 때의 앱 것(영어, 지금은 각인용 PILL_IMPRINT), p1·a·b는 사용자가 쓴 한국어 것, p1en은 지금 앱의 겉모습용."""
from app.prompts.pill import PILL_IMPRINT as PILL_LOOK, pill_imprint_schema as pill_look_schema
from app.rules.pill_match import COLORS, EN_COLORS, EN_FORMS, EN_LINES, EN_SHAPES, FORMS, LINES, SHAPES

P1 = f"""이 사진은 알약 한 알을 잘라낸 사진이야.
알약의 겉모습만 보고 다음 JSON 형식으로만 답해. 다른 말은 쓰지 마.
{{"shape": "", "color": "", "form": "", "split_line": ""}}
- shape: {", ".join(SHAPES)} 중 하나
- color: {", ".join(COLORS)} 중 하나 (두 가지 색이면 "하양, 노랑"처럼 쉼표로)
- form: 정제, 경질캡슐, 연질캡슐 중 하나
- split_line: 없음, "-", "+" 중 하나
- 확실하지 않은 항목은 ""로 비워 둬.
- 알약 표면의 글자나 숫자는 답하지 마."""
A = """이 사진은 알약 한 알을 잘라낸 사진이야.
알약 표면에 새겨지거나 인쇄된 글자, 숫자, 기호만 읽어서 다음 JSON 형식으로만 답해. 다른 말은 쓰지 마.
{"imprint": ""}
- 보이는 그대로 적고, 글자 사이 띄어쓰기도 그대로 둬.
- 확실히 읽히지 않는 글자는 추측하지 마.
- 각인이 없으면 ""로 비워 둬."""
B = """이 사진은 알약 한 알을 잘라낸 사진이야.
알약 표면에 새겨지거나 인쇄된 글자, 숫자, 기호를 보이는 그대로 적어 줘.
글자만 적거나 {"imprint": ""} 형식으로 답해도 돼.
각인이 없으면 아무것도 적지 마."""
# B2: B에 빠졌던 "추측하지 마" 한 줄을 더한 것 (사용자 요청)
B2 = """이 사진은 알약 한 알을 잘라낸 사진이야.
알약 표면에 새겨지거나 인쇄된 글자, 숫자, 기호를 보이는 그대로 적어 줘.
확실히 읽히지 않는 글자는 추측하지 마.
글자만 적거나 {"imprint": ""} 형식으로 답해도 돼.
각인이 없으면 아무것도 적지 마."""
P1EN = ('This photo shows one pill, cropped. Describe only its appearance, not any letters or numbers on it. Answer in JSON with keys: '
        '"form" (tablet / hard capsule / soft capsule), "shape", "colors" (the color of the pill itself, not the package or reflections), "score_line". '
        'Use an empty string if you cannot tell.')

def _obj(props):
    return {"type": "object", "properties": props, "required": list(props)}
def _en(x): return {"type": "string", "enum": [*x, ""]}
SCHEMAS = {
    "cur": pill_look_schema(),
    # 색은 두 가지까지라 글자 규칙(pattern)으로 묶는다
    "p1": _obj({"shape": _en(SHAPES), "color": {"type": "string", "pattern": f"^(({'|'.join(COLORS)})(, ({'|'.join(COLORS)}))?)?$"}, "form": _en(FORMS), "split_line": _en(LINES)}),
    "p1en": _obj({"form": _en(EN_FORMS), "shape": _en(EN_SHAPES), "colors": {"type": "array", "items": {"type": "string", "enum": list(EN_COLORS)}, "maxItems": 2}, "score_line": _en(EN_LINES)}),
    "a": _obj({"imprint": {"type": "string", "maxLength": 40}}),
    "b": None,
    "b2": None,
}
TEXTS = {"cur": PILL_LOOK, "p1": P1, "p1en": P1EN, "a": A, "b": B, "b2": B2}

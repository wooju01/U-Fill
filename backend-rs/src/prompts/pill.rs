//! 알약 사진 읽기(Qwen2.5-VL 3B) 프롬프트 (파이썬 `backend/app/prompts/pill.py`를 옮김).
//!
//! `common.rs`와 같은 규칙: 지시는 영어, 예시 답은 넣지 않는다.
//! 고르는 값은 영어로 두고 코드가 식약처 한국어 이름으로 바꾼다 — 값 목록은
//! `backend/app/rules/pill_match.py`의 `EN_*`와 같다.

use serde_json::{Value, json};

/// 사진 속 알약을 눈으로만 보고 JSON으로 적게 하는 지시 (한 글자도 바꾸지 않음).
pub const PILL_LOOK: &str = "Look at the pill in this photo. Describe only what you can actually see. Answer in JSON with keys: \"form\" (tablet / hard capsule / soft capsule), \"shape\", \"colors\", \"imprint\" (letters or numbers printed or engraved on the pill, copied exactly character by character, Korean if Korean; empty string if none or unreadable), \"score_line\".";

/// 모델이 고를 제형 영어값 (`EN_FORMS`와 같다).
pub const EN_FORMS: &[&str] = &["tablet", "hard capsule", "soft capsule"];
/// 모델이 고를 모양 영어값 (`EN_SHAPES`와 같다).
pub const EN_SHAPES: &[&str] = &[
    "round",
    "oval",
    "oblong",
    "semicircle",
    "triangle",
    "square",
    "diamond",
    "pentagon",
    "hexagon",
    "octagon",
    "other",
];
/// 모델이 고를 색 영어값 (`EN_COLORS`와 같다).
pub const EN_COLORS: &[&str] = &[
    "white",
    "yellow",
    "orange",
    "pink",
    "red",
    "brown",
    "light green",
    "green",
    "teal",
    "blue",
    "navy",
    "magenta",
    "purple",
    "gray",
    "black",
    "transparent",
];
/// 모델이 고를 분할선 영어값 (`EN_LINES`와 같다).
pub const EN_LINES: &[&str] = &["none", "single", "cross"];

/// 출력 JSON 스키마. 키 순서가 곧 모델이 쓰는 순서라 각인을 뒤에 둔다.
pub fn pill_look_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "form": {"type": "string", "enum": EN_FORMS},
            "shape": {"type": "string", "enum": EN_SHAPES},
            "colors": {"type": "array", "items": {"type": "string", "enum": EN_COLORS}, "maxItems": 2},
            "imprint": {"type": "string", "maxLength": 40},
            "score_line": {"type": "string", "enum": EN_LINES},
        },
        "required": ["form", "shape", "colors", "imprint", "score_line"],
    })
}

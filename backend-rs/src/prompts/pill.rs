//! 알약 사진 읽기(Qwen3.5-4B 겉모습·각인) 프롬프트 (파이썬 `backend/app/prompts/pill.py`를 옮김).
//!
//! `common.rs`와 같은 규칙: 지시는 영어, 예시 답은 넣지 않는다.
//! 고르는 값은 영어로 두고 코드가 식약처 한국어 이름으로 바꾼다 — 값 목록은
//! `backend/app/rules/pill_match.py`의 `EN_*`와 같다.
//! 두 지시 모두 Qwen3.5-4B에 따로 묻는다 (사용자 결정 2026-12-24).

use serde_json::{Value, json};

/// ① 겉모습 지시 (한 글자도 바꾸지 않음).
pub const PILL_LOOK: &str = "This photo shows one pill, cropped. Describe only its appearance, not any letters or numbers on it. Answer in JSON with keys: \"form\" (tablet / hard capsule / soft capsule), \"shape\", \"colors\" (the color of the pill itself, not the package or reflections), \"score_line\" (a straight groove pressed across the pill, a break line: \"single\" if one line crosses it, \"cross\" if two lines cross, \"none\" only if the surface has no groove). Use an empty string if you cannot tell.";

/// ② 각인 지시 (한 글자도 바꾸지 않음). 답의 다른 칸은 버리고 각인만 쓴다.
pub const PILL_IMPRINT: &str = "Look at the pill in this photo. Describe only what you can actually see. Answer in JSON with keys: \"form\" (tablet / hard capsule / soft capsule), \"shape\", \"colors\", \"imprint\" (letters or numbers printed or engraved on the pill, copied exactly character by character, Korean if Korean; only text on the pill itself, ignore any text printed on the package or foil around it; empty string if none or unreadable), \"score_line\".";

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
/// 예전 1단계 겉모습 응답이 쓰는 자리라 각인 칸을 둔다 (묶음 시험이 고정).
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

/// ② 각인 출력 JSON 스키마. 시험한 모양 그대로 둔다 (키 순서가 곧 쓰는 순서라 각인을 뒤에).
pub fn pill_imprint_schema() -> Value {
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

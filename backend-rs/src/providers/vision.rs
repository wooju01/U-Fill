//! Qwen2.5-VL 3B (llama.cpp 라우터, OpenAI 호환 API)로 알약 사진의
//! 각인·모양·색·분할선·제형을 읽는다.
//!
//! Python `providers/vision/qwen.py`의 Rust 대응이다.
//! 모델은 약 이름을 직접 물으면 지어내서, 보이는 생김새만 JSON으로 받고
//! (값은 영어로 고르게 하고 식약처 한국어 이름으로 바꿈) 약 이름은
//! 식약처 낱알식별 정보에서 코드가 찾는다. 출력 모양은 JSON 스키마로 강제한다.
//! 사진은 저장하지도, 로그에 남기지도 않는다.

use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::{config::Settings, errors::AppError, providers::http, schemas::pill::PillLook};

/// 사진 긴 쪽 (실측 시험과 같은 크기). Python `LONG_SIDE`와 같음.
pub const LONG_SIDE: u32 = 1024;
/// 알약 사진 읽기 최대 토큰 수. Python `MAX_TOKENS`와 같음.
pub const MAX_TOKENS: u32 = 200;

/// 알약 사진 읽기 지시문. Python `PILL_LOOK`과 한 글자도 다르지 않게 둔다
/// (작은 모델은 예시·번역투에 약해 영어 원문을 그대로 쓴다).
pub const PILL_LOOK: &str = "Look at the pill in this photo. Describe only what you can actually see. Answer in JSON with keys: \"form\" (tablet / hard capsule / soft capsule), \"shape\", \"colors\", \"imprint\" (letters or numbers printed or engraved on the pill, copied exactly character by character, Korean if Korean; empty string if none or unreadable), \"score_line\".";

/// 출력 JSON 스키마. 키 순서가 곧 모델이 쓰는 순서라 각인을 뒤에 둔다.
/// Python `pill_look_schema()`와 같음.
pub fn pill_look_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "form": {"type": "string", "enum": ["tablet", "hard capsule", "soft capsule"]},
            "shape": {"type": "string", "enum": ["round", "oval", "oblong", "semicircle", "triangle", "square", "diamond", "pentagon", "hexagon", "octagon", "other"]},
            "colors": {"type": "array", "items": {"type": "string", "enum": ["white", "yellow", "orange", "pink", "red", "brown", "light green", "green", "teal", "blue", "navy", "magenta", "purple", "gray", "black", "transparent"]}, "maxItems": 2},
            "imprint": {"type": "string", "maxLength": 40},
            "score_line": {"type": "string", "enum": ["none", "single", "cross"]},
        },
        "required": ["form", "shape", "colors", "imprint", "score_line"],
    })
}

/// 영어 모양 값 → 식약처 모양 이름. Python `EN_SHAPES`와 같음.
pub const EN_SHAPES: [(&str, &str); 11] = [
    ("round", "원형"),
    ("oval", "타원형"),
    ("oblong", "장방형"),
    ("semicircle", "반원형"),
    ("triangle", "삼각형"),
    ("square", "사각형"),
    ("diamond", "마름모형"),
    ("pentagon", "오각형"),
    ("hexagon", "육각형"),
    ("octagon", "팔각형"),
    ("other", "기타"),
];

/// 영어 색 값 → 식약처 색 이름. Python `EN_COLORS`와 같음.
pub const EN_COLORS: [(&str, &str); 16] = [
    ("white", "하양"),
    ("yellow", "노랑"),
    ("orange", "주황"),
    ("pink", "분홍"),
    ("red", "빨강"),
    ("brown", "갈색"),
    ("light green", "연두"),
    ("green", "초록"),
    ("teal", "청록"),
    ("blue", "파랑"),
    ("navy", "남색"),
    ("magenta", "자주"),
    ("purple", "보라"),
    ("gray", "회색"),
    ("black", "검정"),
    ("transparent", "투명"),
];

/// 영어 제형 값 → 식약처 제형 이름. Python `EN_FORMS`와 같음.
pub const EN_FORMS: [(&str, &str); 3] = [
    ("tablet", "정제"),
    ("hard capsule", "경질캡슐"),
    ("soft capsule", "연질캡슐"),
];

/// 영어 분할선 값 → 식약처 분할선 값. Python `EN_LINES`와 같음.
pub const EN_LINES: [(&str, &str); 3] = [("none", "없음"), ("single", "-"), ("cross", "+")];

fn pick(table: &[(&str, &str)], value: Option<&Value>) -> String {
    let Some(text) = value.and_then(Value::as_str) else {
        return String::new();
    };
    table
        .iter()
        .find(|(en, _)| *en == text)
        .map(|(_, ko)| ko.to_string())
        .unwrap_or_default()
}

/// 모델 답(영어 값 JSON) → PillLook(식약처 한국어 이름). 정해진 값 밖의 글은 버린다.
/// Python `to_look`과 같음.
pub fn to_look(data: &Value) -> PillLook {
    let colors: Vec<String> = data
        .get("colors")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|c| c.as_str())
                .filter_map(|c| {
                    EN_COLORS
                        .iter()
                        .find(|(en, _)| *en == c)
                        .map(|(_, ko)| ko.to_string())
                })
                .collect()
        })
        .unwrap_or_default();
    // 순서 유지 중복 제거, 최대 2개.
    let mut seen = std::collections::HashSet::new();
    let colors: Vec<String> = colors
        .into_iter()
        .filter(|c| seen.insert(c.clone()))
        .take(2)
        .collect();
    let imprint = data
        .get("imprint")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(40)
        .collect::<String>();
    PillLook {
        imprint,
        shape: pick(&EN_SHAPES, data.get("shape")),
        color: colors.join(", "),
        line: pick(&EN_LINES, data.get("score_line")),
        form: pick(&EN_FORMS, data.get("form")),
    }
}

/// Qwen2.5-VL 실물. Python `QwenVision`과 같음.
///
/// 사진 크기 맞추기(Python `prepare_image`: 긴 쪽 1024px JPEG·회전 정보 반영)는
/// 이미지 상자가 의존성에 없어 빠졌다 — 원본 바이트를 그대로 보낸다.
/// mock-only로 남긴 부분이다 (CPU에서 한 장 약 90초 걸리던 실측 조건과 다를 수 있음).
pub struct QwenVision {
    /// VISION_BASE_URL. 끝의 `/`는 뗀다.
    pub base_url: String,
    /// models.jsonc의 qwen-vl 묶음 이름.
    pub model: String,
    pub timeout_secs: f64,
}

impl QwenVision {
    pub fn new(base_url: &str, model: &str, timeout_secs: f64) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            model: model.to_string(),
            timeout_secs,
        }
    }

    fn url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    fn payload(&self, image: &[u8]) -> Value {
        let jpeg = http::base64_encode(image);
        json!({
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "temperature": 0,
            "messages": [
                {
                    "role": "user",
                    "content": [
                        {"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{jpeg}")}},
                        {"type": "text", "text": PILL_LOOK},
                    ],
                }
            ],
            "response_format": {"type": "json_schema", "json_schema": {"name": "pill_look", "schema": pill_look_schema()}},
        })
    }

    /// 알약 사진 한 장에서 보이는 생김새를 읽는다. 못 읽은 값은 빈 글.
    pub async fn read_pill(&self, image: &[u8]) -> Result<PillLook, AppError> {
        let url = self.url();
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs_f64(self.timeout_secs.max(0.1)))
            .build()
            .map_err(|_| AppError::internal())?;
        let res = client
            .post(url.clone())
            .json(&self.payload(image))
            .send()
            .await
            .map_err(|err| {
                if err.is_timeout() {
                    AppError::new(
                        "VISION_TIMEOUT",
                        "알약 사진 분석이 너무 오래 걸립니다. 잠시 후 다시 시도하세요.",
                        504,
                    )
                    .with_details(json!({"timeout_seconds": self.timeout_secs}))
                } else {
                    AppError::new(
                        "VISION_UNAVAILABLE",
                        "알약 사진을 읽는 AI 서버에 연결할 수 없습니다. llama 라우터(8080)가 켜져 있는지 확인하세요.",
                        503,
                    )
                    .with_details(json!({"url": url}))
                }
            })?;
        if res.status() != reqwest::StatusCode::OK {
            let mut details = Map::new();
            details.insert(
                "http_status".to_string(),
                Value::from(res.status().as_u16()),
            );
            return Err(AppError::new(
                "VISION_ERROR",
                "알약 사진을 읽는 AI 서버가 오류를 돌려줬습니다.",
                502,
            )
            .with_details(Value::Object(details)));
        }
        let body: Value = res.json().await.map_err(|_| {
            AppError::new(
                "VISION_BAD_RESPONSE",
                "알약 사진 분석 결과를 읽을 수 없습니다.",
                502,
            )
        })?;
        let data: Value = body
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str(s).ok())
            .ok_or_else(|| {
                AppError::new(
                    "VISION_BAD_RESPONSE",
                    "알약 사진 분석 결과를 읽을 수 없습니다.",
                    502,
                )
            })?;
        if !data.is_object() {
            return Err(AppError::new(
                "VISION_BAD_RESPONSE",
                "알약 사진 분석 결과를 읽을 수 없습니다.",
                502,
            ));
        }
        Ok(to_look(&data))
    }
}

/// 알약 사진 읽기 mock: 사진과 상관없이 예시 알약(해열진통정 500mg (예시))의 앞면을
/// 읽은 것처럼 돌려준다. Python `MockVision`과 같음.
pub fn mock_pill_look() -> PillLook {
    PillLook {
        imprint: "EX".to_string(),
        shape: "장방형".to_string(),
        color: "하양".to_string(),
        line: "-".to_string(),
        form: "정제".to_string(),
    }
}

/// vision 제공자. mock 또는 실물 중 하나다.
pub enum Vision {
    Mock,
    Live(QwenVision),
}

impl Vision {
    pub async fn read_pill(&self, image: &[u8]) -> Result<PillLook, AppError> {
        match self {
            Self::Mock => Ok(mock_pill_look()),
            Self::Live(inner) => inner.read_pill(image).await,
        }
    }
}

/// 알약 사진 읽기. Python `make_vision`과 같음.
pub fn make_vision(settings: &Settings) -> Vision {
    if settings.is_mock("vision") {
        return Vision::Mock;
    }
    // 주소를 비우면 라우터(LLM_BASE_URL)를 쓴다.
    let base_url = if settings.vision_base_url.is_empty() {
        settings.llm_base_url.as_str()
    } else {
        settings.vision_base_url.as_str()
    };
    Vision::Live(QwenVision::new(
        base_url,
        &settings.vision_model,
        settings.vision_timeout_seconds,
    ))
}

//! Qwen3.5-4B (llama.cpp 라우터, OpenAI 호환 API)로 알약 사진의
//! 겉모습(모양·색·분할선·제형)과 각인을 따로 읽는다.
//!
//! Python `providers/vision/llamacpp.py` + `base.py`의 Rust 대응이다.
//! 모델은 하나(`vision_model`, Qwen3.5-4B 묶음)라 겉모습 → 각인 사이에 바꿔 올리지 않는다.
//! 약 이름은 묻지 않고(지어냄) 식약처 낱알식별 정보에서 코드가 찾는다. 출력 모양은 JSON 스키마로 강제하고
//! temperature 0, 생각(thinking)은 끈다. 사진은 저장하지도, 로그에 남기지도 않는다.
//!
//! 예전 1단계 한 번에 찾기(`read_pill`, `mock_pill_look`, `QwenVision` 한 번 호출)가 쓰는 자리는 둔다
//! (묶음 시험이 고정). 새 3단계 흐름은 `VisionProvider` 특성(`read_look`·`read_imprint`)을 쓴다.

use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::{
    config::Settings,
    errors::AppError,
    prompts::pill::{PILL_IMPRINT, PILL_LOOK, pill_imprint_schema, pill_look_schema},
    providers::http,
    schemas::pill::PillLook,
};

/// 사진 긴 쪽 (실측 시험과 같은 크기). Python `LONG_SIDE`와 같음.
pub const LONG_SIDE: u32 = 1024;
/// 알약 사진 읽기 최대 토큰 수. Python `MAX_TOKENS`와 같음.
pub const MAX_TOKENS: u32 = 200;

/// 알약 사진 읽기 인터페이스. 겉모습(모양·색·분할선·제형)과 각인을 따로 묻는다. 사진은 저장하지 않는다.
/// Python `providers/vision/base.py`의 `VisionProvider`와 같음.
pub trait VisionProvider {
    /// (겉모습 — 각인 칸은 빈 글, 어두워서 밝기를 올려 읽었는지). 못 읽은 값은 빈 글.
    fn read_look(
        &self,
        image: &[u8],
    ) -> impl std::future::Future<Output = Result<(PillLook, bool), AppError>> + Send;
    /// 알약 각인 글자. 없거나 못 읽었으면 빈 글.
    /// `turned`: 화면이 알약 기울기만큼 세워 보낸 사진 — 글자가 거꾸로일 수 있다.
    fn read_imprint(
        &self,
        image: &[u8],
        turned: bool,
    ) -> impl std::future::Future<Output = Result<String, AppError>> + Send;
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
/// 예전 1단계 응답이 쓰는 자리라 각인 칸까지 읽는다 (묶음 시험이 고정).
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

/// ① 겉모습 답(영어 값 JSON) → PillLook(식약처 한국어 이름). 정해진 값 밖의 글은 버리고, 각인 칸은 늘 비운다.
/// Python `to_look`과 같음.
pub fn to_pill_look(data: &Value) -> PillLook {
    let mut look = to_look(data);
    look.imprint = String::new();
    look
}

/// ② 각인 답 JSON → 각인 글자 (다른 칸은 버린다). Python `to_imprint`와 같음.
pub fn to_imprint(data: &Value) -> String {
    data.get("imprint")
        .and_then(Value::as_str)
        .map(|s| s.trim().chars().take(40).collect::<String>())
        .unwrap_or_default()
}

/// 사진 읽기 실패. Python `prepare_image`의 읽기 실패(`INVALID_IMAGE` 400)와 같다.
fn invalid_image() -> AppError {
    AppError::new(
        "INVALID_IMAGE",
        "사진을 읽을 수 없습니다. JPG나 PNG 사진을 올려 주세요.",
        400,
    )
}

/// (긴 쪽 1024px JPEG, 밝기를 올렸는지). 휴대폰 사진의 회전 정보도 반영한다. 너무 어두우면 다시 찍어 달라고 한다.
/// Python `prepare_image`와 같음: 어두우면 밝히고, 너무 어두우면 422다.
/// 모든 운영체제에서 `image` 상자로 돌린다 (밝기 통계·보정은 sips로 못 해서).
pub fn prepare_image(image: &[u8]) -> Result<(Vec<u8>, bool), AppError> {
    let mut rgb = crate::services::images::decode_oriented(image)?;
    let (bright95, edge) = brightness(&rgb);
    let (action, gain) = crate::rules::pill_match::light_plan(bright95, edge);
    if action == "too_dark" {
        return Err(AppError::new(
            "PHOTO_TOO_DARK",
            "사진이 너무 어두워요. 밝은 곳에서 다시 찍어 주세요.",
            422,
        ));
    }
    let mut brightened = false;
    if action == "brighten" {
        rgb = brighten_image(&rgb, gain);
        brightened = true;
    }
    Ok((encode_thumbnail(&rgb)?, brightened))
}

/// 사진 밝기 두 숫자 (Python `brightness`와 같음): 밝은 쪽 5% 밝기·가장자리(알약 바깥) 중간값.
/// 회색 바꿈은 Pillow식(601 계수·반올림), 중앙값은 위쪽 중간(`sorted[n/2]`), 타원은 Pillow 실측식이다.
pub fn brightness(rgb: &image::RgbImage) -> (f64, f64) {
    let (w, h) = (rgb.width(), rgb.height());
    let mut hist = [0u64; 256];
    let mut gray = Vec::with_capacity((w * h) as usize);
    for px in rgb.pixels() {
        let [r, g, b] = px.0;
        let v = (u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114 + 500) / 1000;
        hist[v as usize] += 1;
        gray.push(v as u8);
    }
    // 상위 5% 지점 (Pillow 누적 히스토그램과 같은 순서).
    let total = f64::from(w * h);
    let mut seen = 0u64;
    let mut bright95 = 255.0;
    for (value, count) in hist.iter().enumerate() {
        seen += count;
        if seen as f64 >= total * 0.95 {
            bright95 = value as f64;
            break;
        }
    }
    // 알약이 사진 가운데 박혀 있다고 보고 바깥(배경)만 본다.
    let (cx, cy) = (f64::from(w - 1) / 2.0, f64::from(h - 1) / 2.0);
    let (rx, ry) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
    let mut edge: Vec<u8> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let dx = (f64::from(x) - cx) / rx;
            let dy = (f64::from(y) - cy) / ry;
            if dx * dx + dy * dy > 1.0 {
                edge.push(gray[(y * w + x) as usize]);
            }
        }
    }
    if edge.is_empty() {
        return (bright95, bright95);
    }
    edge.sort_unstable();
    (bright95, f64::from(edge[edge.len() / 2]))
}

/// 어두운 사진을 밝힌다. Python `_brighten`과 같은 감마표다 (은행원 반올림).
fn brighten_image(rgb: &image::RgbImage, gain: f64) -> image::RgbImage {
    let table: Vec<u8> = (0..256)
        .map(|v| {
            let lit = f64::powf(f64::powf(f64::from(v) / 255.0, 2.2) * gain, 1.0 / 2.2) * 255.0;
            lit.round_ties_even().clamp(0.0, 255.0) as u8
        })
        .collect();
    let mut out = rgb.clone();
    for px in out.pixels_mut() {
        px.0[0] = table[px.0[0] as usize];
        px.0[1] = table[px.0[1] as usize];
        px.0[2] = table[px.0[2] as usize];
    }
    out
}

/// 긴 쪽 1024px로 줄여 JPEG(q90)로 굳힌다. 작으면 키우지 않는다 (Python `thumbnail`과 같음).
fn encode_thumbnail(rgb: &image::RgbImage) -> Result<Vec<u8>, AppError> {
    const LONG_SIDE: u32 = 1024;
    let (w, h) = (rgb.width(), rgb.height());
    let long = w.max(h);
    let small = if long > LONG_SIDE {
        let scale = f64::from(LONG_SIDE) / f64::from(long);
        let nw = ((f64::from(w) * scale).round() as u32).max(1);
        let nh = ((f64::from(h) * scale).round() as u32).max(1);
        image::imageops::resize(rgb, nw, nh, image::imageops::FilterType::Lanczos3)
    } else {
        rgb.clone()
    };
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&small)
        .map_err(|_| invalid_image())?;
    Ok(out)
}

/// 사진을 180도 돌린 JPEG (세운 알약의 글자가 거꾸로일 때).
/// macOS는 sips, 바깥은 `image` 크레이트로 돌린다. 실패하면 원본을 그대로 돌려준다.
pub fn flip_image(image: &[u8]) -> Vec<u8> {
    #[cfg(target_os = "macos")]
    {
        flip_via_sips(image).unwrap_or_else(|| image.to_vec())
    }
    #[cfg(not(target_os = "macos"))]
    {
        flip_via_image(image).unwrap_or_else(|| image.to_vec())
    }
}

/// `image` 크레이트로 180도 돌려 JPEG로 받는다. Python `flip_image`(회전 후 JPEG 95)와 같다.
#[cfg(not(target_os = "macos"))]
fn flip_via_image(image: &[u8]) -> Option<Vec<u8>> {
    use image::ImageEncoder;
    let decoded = image::load_from_memory(image).ok()?;
    let rgb = image::imageops::rotate180(&decoded.to_rgb8());
    let (w, h) = (rgb.width(), rgb.height());
    if w == 0 || h == 0 {
        return None;
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
        .write_image(rgb.as_raw(), w, h, image::ExtendedColorType::Rgb8)
        .ok()?;
    (!out.is_empty()).then_some(out)
}

/// sips로 180도 돌려 JPEG로 받아 온다. 실패하면 `None` (부른 쪽이 원본을 쓴다).
#[cfg(target_os = "macos")]
fn flip_via_sips(image: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    let mut src = std::env::temp_dir();
    src.push(format!(
        "ufill-flip-{}-{}.bin",
        std::process::id(),
        flip_seq()
    ));
    let mut dst = std::env::temp_dir();
    dst.push(format!(
        "ufill-flip-{}-{}.jpg",
        std::process::id(),
        flip_seq()
    ));
    std::fs::File::create(&src)
        .and_then(|mut f| f.write_all(image))
        .ok()?;
    let out = std::process::Command::new("sips")
        .args([
            "-r".to_string(),
            "180".to_string(),
            "-s".to_string(),
            "format".to_string(),
            "jpeg".to_string(),
            src.to_string_lossy().into_owned(),
            "--out".to_string(),
            dst.to_string_lossy().into_owned(),
        ])
        .output()
        .ok()?;
    let _ = std::fs::remove_file(&src);
    if !out.status.success() {
        let _ = std::fs::remove_file(&dst);
        return None;
    }
    let bytes = std::fs::read(&dst).ok()?;
    let _ = std::fs::remove_file(&dst);
    Some(bytes)
}

/// 겹치지 않는 임시 이름용 일련번호.
#[cfg(target_os = "macos")]
fn flip_seq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Qwen3.5-4B 실물 (llama.cpp 라우터, OpenAI 호환 API). Python `LlamaVision`과 같음.
///
/// 겉모습·각인을 같은 모델에 따로 묻는다. 사진 크기 맞추기는 `prepare_image`가 한다.
/// 뒤집어 다시 읽기는 서비스(`services::pill_photo::read_imprint`)가 맡는다.
pub struct LlamaVision {
    /// VISION_BASE_URL. 끝의 `/`는 뗀다.
    pub base_url: String,
    /// models.jsonc의 qwen35 묶음 이름.
    pub model: String,
    pub timeout_secs: f64,
}

impl LlamaVision {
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

    fn payload(&self, jpeg: &[u8], prompt: &str, schema: Value, name: &str) -> Value {
        let image = http::base64_encode(jpeg);
        json!({
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "temperature": 0,
            "messages": [
                {
                    "role": "user",
                    "content": [
                        {"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{image}")}},
                        {"type": "text", "text": prompt},
                    ],
                }
            ],
            "response_format": {"type": "json_schema", "json_schema": {"name": name, "schema": schema}},
            // 생각(thinking)은 끈다 (생각하면 느리고 JSON 한도를 넘김)
            "chat_template_kwargs": {"enable_thinking": false},
        })
    }

    async fn ask(
        &self,
        jpeg: &[u8],
        prompt: &str,
        schema: Value,
        what: &str,
    ) -> Result<Value, AppError> {
        let url = self.url();
        let details = || {
            let mut details = Map::new();
            details.insert("stage".to_string(), Value::from(what));
            details.insert("model".to_string(), Value::from(self.model.clone()));
            details
        };
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs_f64(self.timeout_secs.max(0.1)))
            .build()
            .map_err(|_| AppError::internal())?;
        let res = client
            .post(url.clone())
            .json(&self.payload(jpeg, prompt, schema, "pill"))
            .send()
            .await
            .map_err(|err| {
                if err.is_timeout() {
                    let mut details = details();
                    details.insert(
                        "timeout_seconds".to_string(),
                        Value::from(self.timeout_secs),
                    );
                    AppError::new(
                        "VISION_TIMEOUT",
                        format!(
                            "알약 {what}을 읽는 데 너무 오래 걸립니다. 잠시 후 다시 시도하세요."
                        ),
                        504,
                    )
                    .with_details(Value::Object(details))
                } else {
                    let mut details = details();
                    details.insert("url".to_string(), Value::from(url.clone()));
                    AppError::new(
                        "VISION_UNAVAILABLE",
                        "알약 사진을 읽는 AI 서버에 연결할 수 없습니다. llama 라우터(8080)가 켜져 있는지 확인하세요.",
                        503,
                    )
                    .with_details(Value::Object(details))
                }
            })?;
        if res.status() != reqwest::StatusCode::OK {
            let mut details = details();
            details.insert(
                "http_status".to_string(),
                Value::from(res.status().as_u16()),
            );
            return Err(AppError::new(
                "VISION_ERROR",
                format!("알약 {what}을 읽는 AI 서버가 오류를 돌려줬습니다."),
                502,
            )
            .with_details(Value::Object(details)));
        }
        let body: Value = res.json().await.map_err(|_| {
            AppError::new(
                "VISION_BAD_RESPONSE",
                format!("알약 {what} 분석 결과를 읽을 수 없습니다."),
                502,
            )
            .with_details(Value::Object(details()))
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
                    format!("알약 {what} 분석 결과를 읽을 수 없습니다."),
                    502,
                )
                .with_details(Value::Object(details()))
            })?;
        if !data.is_object() {
            return Err(AppError::new(
                "VISION_BAD_RESPONSE",
                format!("알약 {what} 분석 결과를 읽을 수 없습니다."),
                502,
            )
            .with_details(Value::Object(details())));
        }
        Ok(data)
    }

    /// ① 겉모습. 앞면·뒷면을 이어서 읽어 모델을 한 번만 올린다 (부른 쪽이 두 번 부른다).
    pub async fn read_look(&self, image: &[u8]) -> Result<(PillLook, bool), AppError> {
        // 디코드·리사이즈 CPU 작업을 별 스레드로 (워커 점유 방지).
        let owned = image.to_vec();
        let (jpeg, brightened) = tokio::task::spawn_blocking(move || prepare_image(&owned))
            .await
            .map_err(|_| AppError::internal())??;
        let data = self
            .ask(&jpeg, PILL_LOOK, pill_look_schema(), "겉모습")
            .await?;
        Ok((to_pill_look(&data), brightened))
    }

    /// ② 각인. 한 번만 읽는다 — 세워 보낸 면의 뒤집어 다시 읽기는 서비스가 맡는다.
    pub async fn read_imprint(&self, image: &[u8], _turned: bool) -> Result<String, AppError> {
        // 디코드·리사이즈 CPU 작업을 별 스레드로 (워커 점유 방지).
        let owned = image.to_vec();
        let (jpeg, _) = tokio::task::spawn_blocking(move || prepare_image(&owned))
            .await
            .map_err(|_| AppError::internal())??;
        let data = self
            .ask(&jpeg, PILL_IMPRINT, pill_imprint_schema(), "각인")
            .await?;
        Ok(to_imprint(&data))
    }

    /// 알약 사진 한 장에서 보이는 생김새를 읽는다. 못 읽은 값은 빈 글.
    /// 예전 1단계 한 번에 찾기가 쓰는 자리라 둔다.
    pub async fn read_pill(&self, image: &[u8]) -> Result<PillLook, AppError> {
        let (mut look, _) = self.read_look(image).await?;
        look.imprint = self.read_imprint(image, false).await?;
        Ok(look)
    }
}

/// 알약 사진 읽기 mock: 사진과 상관없이 예시 알약(해열진통정 500mg (예시))의 앞면을 읽은 것처럼 돌려준다.
/// Python `MockVision`과 같음.
pub fn mock_pill_look() -> PillLook {
    PillLook {
        imprint: "EX".to_string(),
        shape: "장방형".to_string(),
        color: "하양".to_string(),
        line: "-".to_string(),
        form: "정제".to_string(),
    }
}

/// mock 겉모습: 예시 알약의 모양·색·분할선·제형 (각인 칸은 비어 있다). Python `MockVision.read_look`과 같음.
pub fn mock_look() -> PillLook {
    PillLook {
        imprint: String::new(),
        shape: "장방형".to_string(),
        color: "하양".to_string(),
        line: "-".to_string(),
        form: "정제".to_string(),
    }
}

/// vision 제공자. mock 또는 실물 중 하나다.
pub enum Vision {
    Mock,
    Live(LlamaVision),
}

impl Vision {
    /// 예전 1단계 한 번에 찾기가 쓰는 자리라 둔다 (묶음 시험이 고정).
    pub async fn read_pill(&self, image: &[u8]) -> Result<PillLook, AppError> {
        match self {
            Self::Mock => Ok(mock_pill_look()),
            Self::Live(inner) => inner.read_pill(image).await,
        }
    }
}

impl VisionProvider for Vision {
    async fn read_look(&self, image: &[u8]) -> Result<(PillLook, bool), AppError> {
        match self {
            // 사진이 어두워 밝기를 올려 읽었는지 — mock은 항상 그대로.
            Self::Mock => Ok((mock_look(), false)),
            Self::Live(inner) => inner.read_look(image).await,
        }
    }

    async fn read_imprint(&self, image: &[u8], turned: bool) -> Result<String, AppError> {
        match self {
            // mock은 사진과 상관없이 예시 각인 (뒤집기 재시도와 관계없이).
            Self::Mock => {
                let _ = (image, turned);
                Ok("EX".to_string())
            }
            Self::Live(inner) => inner.read_imprint(image, turned).await,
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
    Vision::Live(LlamaVision::new(
        base_url,
        &settings.vision_model,
        settings.vision_timeout_seconds,
    ))
}

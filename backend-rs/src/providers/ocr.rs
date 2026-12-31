//! Surya 2.5 OCR (llama.cpp llama-server, OpenAI 호환 API) — 약 봉투 사진 분석(F05)용.
//!
//! Python `providers/ocr/surya.py`의 Rust 대응이다.
//! surya-ocr 패키지는 쓰지 않고 켜 둔 서버에 직접 요청한다.
//! 요청 형식은 surya 패키지의 '사진 한 장 통째로 읽기'와 같다: 사진 + 학습 때 쓴 지시문 그대로.
//! 사진과 읽은 글자는 저장하지도, 로그에 남기지도 않는다.

use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{config::Settings, errors::AppError, providers::http};

/// surya 패키지의 HIGH_ACCURACY_BBOX_PROMPT. 모델이 학습한 문장이라 바꾸면 안 된다.
pub const PROMPT: &str = "OCR this image to HTML. Each block is a div with data-label and data-bbox (x0 y0 x1 y1, normalized 0-1000).";
/// 약 봉투 LoRA 어댑터(models.jsonc의 qwen35-envelope)가 학습한 지시문. 학습한 문장 그대로라 바꾸면 안 된다.
pub const ENVELOPE_LORA_MODEL: &str = "qwen35-envelope";
pub const ENVELOPE_LORA_PROMPT: &str = "약봉투 사진에 적힌 약을 한 줄에 하나씩 '약이름|1회량|하루 횟수|일수|복용 시점' 형식으로 적어줘. 적혀 있지 않은 칸은 없음으로 적어줘";
/// surya 패키지의 사진 한 장 최대 토큰 수 (SURYA_MAX_TOKENS_FULL_PAGE).
pub const MAX_TOKENS: u32 = 12288;

/// 사진 폭: 이보다 작으면 키운다.
pub const MIN_WIDTH: u32 = 1440;
/// 못 찾은 약이 있을 때 다시 읽는 폭.
pub const LARGER_WIDTH: u32 = 2000;

/// 서버 오류 본문에서 꺼내는 오류 문장 최대 길이. Python `SERVER_MESSAGE_LIMIT`과 같음.
pub const SERVER_MESSAGE_LIMIT: usize = 300;

/// 읽는 동안 진행 상황 알림 종류: `"read"` 사진을 보내고 읽기 시작함, `"lines"` 읽은 줄 수.
/// Python `OcrProgress`와 같음.
pub type OcrProgress<'a> = &'a dyn Fn(&str, Option<usize>);

/// 읽은 결과: 글자 줄 + (모델이 주면) 모델이 낸 글자 조각과 그 확신 점수(0~1).
/// Python `OcrReading`과 같음.
#[derive(Debug, Clone, Default)]
pub struct OcrReading {
    pub lines: Vec<String>,
    /// tokens을 이어 붙이면 모델이 낸 원래 답(HTML 등)이 된다.
    pub tokens: Vec<(String, f32)>,
}

fn special_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // 응답에 섞여 오는 특수 토큰 (<|Text|>, <|214|>, <|im_end!>)
    RE.get_or_init(|| Regex::new(r"<\|[^|<>]*[|!]>").expect("고정 정규식"))
}

fn img_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // 그림 태그: alt에 모델이 지어낸 설명이 들어 있어 통째로 버린다
    RE.get_or_init(|| Regex::new(r"(?i)<img\b[^>]*>").expect("고정 정규식"))
}

fn cell_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<t[dh]\b[^>]*>").expect("고정 정규식"))
}

fn line_break_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)<br\s*/?>|<tr\b[^>]*>|</(?:tr|p|div|h\d|li|table)>").expect("고정 정규식")
    })
}

fn tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<[^>]+>").expect("고정 정규식"))
}

fn edge_pipe_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:\s*\|\s*)+|(?:\s*\|\s*)+$").expect("고정 정규식"))
}

fn spaces_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+").expect("고정 정규식"))
}

/// Surya의 HTML 답을 글자 줄로 바꾼다. 표의 한 줄 안에서 칸은 ' | '로 잇는다.
/// Python `html_to_lines`와 같음.
pub fn html_to_lines(text: &str) -> Vec<String> {
    let text = special_re().replace_all(text, "\n");
    let text = img_re().replace_all(&text, "");
    let text = line_break_re().replace_all(&text, "\n");
    let text = cell_re().replace_all(&text, " | ");
    // Python `html.unescape` 자리: 자주 나오는 개체만 푼다 (의존성 추가 없이).
    let text = tag_re().replace_all(&text, "");
    let text = text
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    text.lines()
        .filter_map(|line| {
            let line = spaces_re().replace_all(line, " ");
            let line = edge_pipe_re().replace(&line, "").trim().to_string();
            (!line.is_empty()).then_some(line)
        })
        .collect()
}

/// OCR 서버 오류 본문({"error": {"message"}} 또는 {"message"})에서 오류 문장만 꺼낸다.
/// 본문 전체는 넣지 않는다 — 읽은 글자가 섞여 있을 수 있어서. Python `_server_message`와 같음.
pub fn server_message(body: &Value) -> Option<String> {
    let error = body.get("error").unwrap_or(body);
    let message = error.get("message").and_then(Value::as_str)?;
    let message = message.trim();
    (!message.is_empty()).then(|| message.chars().take(SERVER_MESSAGE_LIMIT).collect())
}

fn status_error(status: u16, body_text: &str) -> AppError {
    let mut details = Map::new();
    details.insert("status".to_string(), Value::from(status));
    if let Ok(body) = serde_json::from_str::<Value>(body_text)
        && let Some(message) = server_message(&body)
    {
        details.insert("server_message".to_string(), Value::String(message));
    }
    AppError::new("OCR_ERROR", "OCR 서버가 오류를 돌려줬습니다.", 502)
        .with_details(Value::Object(details))
}

fn raise_stream_error(body: &Value) -> AppError {
    let mut details = Map::new();
    details.insert("status".to_string(), Value::from(200));
    if let Some(message) = server_message(body) {
        details.insert("server_message".to_string(), Value::String(message));
    }
    AppError::new("OCR_ERROR", "OCR 서버가 오류를 돌려줬습니다.", 502)
        .with_details(Value::Object(details))
}

/// 응답의 글자 조각별 확신 점수. 없거나 이어 붙인 글자가 답과 다르면 비운다 (점수 검사를 하지 않음).
/// Python `_tokens`와 같음.
pub fn tokens_of(choice: &Value, content: &str) -> Vec<(String, f32)> {
    let items = choice
        .get("logprobs")
        .and_then(|l| l.get("content"))
        .and_then(Value::as_array);
    let Some(items) = items else {
        return Vec::new();
    };
    let mut tokens = Vec::new();
    for item in items {
        let (Some(token), Some(logprob)) = (
            item.get("token").and_then(Value::as_str),
            item.get("logprob").and_then(Value::as_f64),
        ) else {
            return Vec::new();
        };
        let prob = logprob.exp();
        if !prob.is_finite() {
            return Vec::new();
        }
        tokens.push((token.to_string(), prob as f32));
    }
    if tokens.iter().map(|(t, _)| t.as_str()).collect::<String>() == content {
        tokens
    } else {
        Vec::new()
    }
}

/// Surya 2.5 OCR 실물. Python `SuryaOCR`과 같음.
///
/// 사진 크기 맞추기는 `services::images::prepare_surya`가 한다
/// (작은 사진 키우기·큰 사진 줄이기·28px 맞춤, 다시 읽기는 2000px).
pub struct SuryaOcr {
    /// OCR_BASE_URL. 끝의 `/`는 뗀다.
    pub base_url: String,
    /// OCR_MODEL — 서버의 --alias.
    pub model: String,
    /// 모델에 맞춘 지시문 (`qwen35-envelope`면 LoRA 지시문, 아니면 Surya 지시문).
    pub prompt: String,
    pub timeout_secs: f64,
}

impl SuryaOcr {
    pub fn new(base_url: &str, model: &str, timeout_secs: f64) -> Self {
        // 지시문만 모델에 맞춘다. 사진 크기 맞춤과 약 이름·복용방법 뽑기는 모델과 상관없이 같다.
        let prompt = if model == ENVELOPE_LORA_MODEL {
            ENVELOPE_LORA_PROMPT
        } else {
            PROMPT
        };
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            model: model.to_string(),
            prompt: prompt.to_string(),
            timeout_secs,
        }
    }

    fn url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    fn payload(&self, image: &[u8]) -> Value {
        let png = http::base64_encode(image);
        json!({
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            // surya 기본값. 매번 같은 결과
            "temperature": 0,
            "top_p": 1,
            // 글자 조각마다 확신 점수를 받는다. 흐린 글자를 지어내 읽은 약 이름을 '읽을 수 없음'으로 가리려고
            "logprobs": true,
            "messages": [
                {
                    "role": "user",
                    "content": [
                        {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{png}")}},
                        {"type": "text", "text": self.prompt},
                    ],
                }
            ],
        })
    }

    fn client(&self, timeout_secs: f64) -> Result<reqwest::Client, AppError> {
        // Python `httpx` 기본값처럼 리다이렉트를 따라가지 않는다 (OCR은 로컬 서버).
        reqwest::Client::builder()
            .timeout(Duration::from_secs_f64(timeout_secs.max(0.1)))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| AppError::internal())
    }

    /// 이미지에서 글자를 줄 단위로 읽는다.
    pub async fn extract_lines(&self, image: &[u8]) -> Result<Vec<String>, AppError> {
        Ok(self.read(image, None).await?.lines)
    }

    /// 사진을 더 크게 키워 다시 읽는다. 원래 큰 사진은 크기가 그대로라 다시 읽어도 같아서 None이다.
    /// Python `read_larger`와 같음.
    pub async fn read_larger(
        &self,
        image: &[u8],
        on_start: Option<&dyn Fn()>,
    ) -> Result<Option<OcrReading>, AppError> {
        let larger = crate::services::images::prepare_surya_width(image, LARGER_WIDTH)?;
        // 원래 큰 사진은 크기가 그대로라 다시 읽어도 같은 결과다.
        if larger == crate::services::images::prepare_surya(image)? {
            return Ok(None);
        }
        if let Some(notify) = on_start {
            notify();
        }
        Ok(Some(self.read_png(&larger, None).await?))
    }

    /// 사진을 읽는다. on_progress가 있으면 답을 조금씩 받으며(stream) 읽은 줄 수를 알린다.
    /// 읽은 글자 내용은 알리지 않는다 — 다 읽기 전에는 개인정보 줄을 가릴 수 없어서.
    /// Python `read`와 같음.
    pub async fn read(
        &self,
        image: &[u8],
        on_progress: Option<OcrProgress<'_>>,
    ) -> Result<OcrReading, AppError> {
        let prepared = crate::services::images::prepare_surya(image)?;
        self.read_png(&prepared, on_progress).await
    }

    /// 크기 맞춘 PNG를 읽는다. Python `_read_png`와 같음.
    async fn read_png(
        &self,
        png: &[u8],
        on_progress: Option<OcrProgress<'_>>,
    ) -> Result<OcrReading, AppError> {
        if on_progress.is_none() {
            let res = self
                .client(self.timeout_secs)?
                .post(self.url())
                .json(&self.payload(png))
                .send()
                .await
                .map_err(|err| self.transport_error(&err))?;
            return Self::answer(res).await;
        }
        let on_progress = on_progress.expect("분기에서 is_none을 확인했으므로 콜백이 있다");
        on_progress("read", None);
        let mut payload = self.payload(png);
        payload["stream"] = Value::Bool(true);
        let res = self
            .client(self.timeout_secs)?
            .post(self.url())
            .json(&payload)
            .send()
            .await
            .map_err(|err| self.transport_error(&err))?;
        Self::stream_answer(res, &on_progress).await
    }

    fn transport_error(&self, err: &reqwest::Error) -> AppError {
        if err.is_timeout() {
            return AppError::new(
                "OCR_TIMEOUT",
                "사진 분석이 너무 오래 걸립니다. 잠시 후 다시 시도하세요.",
                504,
            )
            .with_details(json!({"timeout_seconds": self.timeout_secs}));
        }
        AppError::new(
            "OCR_UNAVAILABLE",
            "OCR 서버에 연결할 수 없습니다. llama 라우터(8080)가 켜져 있는지 확인하세요.",
            503,
        )
        .with_details(json!({"url": self.url()}))
    }

    /// 한 번에 받은 답. Python `_answer`와 같음.
    async fn answer(res: reqwest::Response) -> Result<OcrReading, AppError> {
        let status = res.status().as_u16();
        let body = res.text().await.unwrap_or_default();
        if status >= 400 {
            return Err(status_error(status, &body));
        }
        let data: Value = serde_json::from_str(&body).map_err(|_| {
            AppError::new("OCR_BAD_RESPONSE", "OCR 서버 응답을 읽을 수 없습니다.", 502)
        })?;
        let choice = data.get("choices").and_then(|c| c.get(0)).ok_or_else(|| {
            AppError::new("OCR_BAD_RESPONSE", "OCR 서버 응답을 읽을 수 없습니다.", 502)
        })?;
        let content = choice
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .unwrap_or("");
        Ok(OcrReading {
            lines: html_to_lines(content),
            tokens: tokens_of(choice, content),
        })
    }

    /// 조금씩 받은 답('data: {...}' 줄). 글자 조각과 확신 점수를 모으고,
    /// 읽은 줄 수가 늘어날 때만 알린다. Python `_stream_answer`와 같음.
    async fn stream_answer(
        res: reqwest::Response,
        on_progress: OcrProgress<'_>,
    ) -> Result<OcrReading, AppError> {
        let status = res.status().as_u16();
        let text = res.text().await.unwrap_or_default();
        if status >= 400 {
            return Err(status_error(status, &text));
        }
        let mut content = String::new();
        let mut items: Vec<Value> = Vec::new();
        let mut count: usize = 0;
        for line in text.lines() {
            // 답을 보내기 시작한 뒤(200)에 난 오류는 'error: {...}' 줄이나 "error"가 든 data 줄로 온다.
            // 건너뛰면 읽은 글자 0줄로 끝나 '찾은 약 0개'로 보였다.
            if let Some(body) = line.strip_prefix("error: ") {
                let parsed: Value = serde_json::from_str(body).map_err(|_| {
                    AppError::new("OCR_BAD_RESPONSE", "OCR 서버 응답을 읽을 수 없습니다.", 502)
                })?;
                return Err(raise_stream_error(&parsed));
            }
            if !line.starts_with("data: ") {
                continue;
            }
            let data = line["data: ".len()..].trim();
            if data == "[DONE]" {
                break;
            }
            let chunk: Value = serde_json::from_str(data).map_err(|_| {
                AppError::new("OCR_BAD_RESPONSE", "OCR 서버 응답을 읽을 수 없습니다.", 502)
            })?;
            if chunk.get("error").is_some() {
                return Err(raise_stream_error(&chunk));
            }
            let Some(choice) = chunk.get("choices").and_then(|c| c.get(0)) else {
                continue;
            };
            let piece = choice
                .get("delta")
                .and_then(|d| d.get("content"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if let Some(logprobs) = choice
                .get("logprobs")
                .and_then(|l| l.get("content"))
                .and_then(Value::as_array)
            {
                items.extend(logprobs.iter().cloned());
            }
            if !piece.is_empty() {
                content.push_str(piece);
                // 줄이 덜 끝난 동안 잠깐 줄어들 수 있어 늘어날 때만 알린다.
                let lines = html_to_lines(&content).len();
                if lines > count {
                    count = lines;
                    on_progress("lines", Some(count));
                }
            }
        }
        Ok(OcrReading {
            lines: html_to_lines(&content),
            tokens: tokens_of(&json!({"logprobs": {"content": items}}), &content),
        })
    }
}

/// 어떤 사진이 와도 고정된 약 봉투 글자를 돌려주는 mock. Python `MockOCR`과 같음.
pub const MOCK_OCR_LINES: [&str; 5] = [
    "예시약국 복약안내",
    "해열진통정 500mg (예시)  1일 3회",
    "항응고정 (예시)  1일 1회",
    // OCR이 글자를 잘못 읽은 예 ('소염진통정' → '소염진퉁정') — 채팅 사진 첨부의 '확인 필요' 시험용
    "소염진퉁정 (예시)  1일 2회",
    "식후 30분",
];

/// 약 봉투 사진 분석(F05)용 mock. Python `MockEnvelopeOCR`과 같음.
pub const MOCK_ENVELOPE_OCR_LINES: [&str; 11] = [
    "조제약 복약안내 (다음내방일 : )",
    "환자정보 : 홍길동(예시)",
    "약품사진 | 약품명 | 복약안내(투약량/횟수/일수) | 주의사항",
    "해열진통정500mg (예시)",
    "백색의 원형 정제 | [해열진통제]",
    "해열, 진통제 | 1정씩3회3일분",
    "밀폐용기, 실온보관",
    "소화캡슐 (예시)",
    "흰색 분말이 충진된 경질캡슐제 | [소화제]",
    // OCR이 단위를 틀리게 읽은 예 ('1캡슐씩' → '1알술박') — 단위는 이름의 제형으로 채운다
    "소화 효소제 | 1알술박2회3일분",
    "기밀용기",
];

/// OCR 제공자. mock 또는 실물 중 하나다.
pub enum Ocr {
    /// 채팅 사진 첨부용 mock (Python `MockOCR` 자리).
    Mock,
    /// 약 봉투 분석용 mock (Python `MockEnvelopeOCR` 자리).
    EnvelopeMock,
    Live(SuryaOcr),
}

impl Ocr {
    /// 사진을 더 크게 키워 다시 읽는다. mock은 `None`이다 (Python 기본 동작과 같음).
    pub async fn read_larger(
        &self,
        image: &[u8],
        on_start: Option<&dyn Fn()>,
    ) -> Result<Option<OcrReading>, AppError> {
        match self {
            Self::Mock | Self::EnvelopeMock => Ok(None),
            Self::Live(inner) => inner.read_larger(image, on_start).await,
        }
    }

    pub async fn extract_lines(&self, image: &[u8]) -> Result<Vec<String>, AppError> {
        match self {
            Self::Mock => Ok(MOCK_OCR_LINES.iter().map(|s| s.to_string()).collect()),
            Self::EnvelopeMock => Ok(MOCK_ENVELOPE_OCR_LINES
                .iter()
                .map(|s| s.to_string())
                .collect()),
            Self::Live(inner) => inner.extract_lines(image).await,
        }
    }

    pub async fn read(
        &self,
        image: &[u8],
        on_progress: Option<OcrProgress<'_>>,
    ) -> Result<OcrReading, AppError> {
        match self {
            Self::Mock => {
                if let Some(notify) = on_progress {
                    notify("read", None);
                    notify("lines", Some(MOCK_OCR_LINES.len()));
                }
                Ok(OcrReading {
                    lines: MOCK_OCR_LINES.iter().map(|s| s.to_string()).collect(),
                    tokens: Vec::new(),
                })
            }
            Self::EnvelopeMock => {
                if let Some(notify) = on_progress {
                    notify("read", None);
                    notify("lines", Some(MOCK_ENVELOPE_OCR_LINES.len()));
                }
                Ok(OcrReading {
                    lines: MOCK_ENVELOPE_OCR_LINES
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                    tokens: Vec::new(),
                })
            }
            Self::Live(inner) => inner.read(image, on_progress).await,
        }
    }
}

/// 채팅 사진 첨부(약 이름 찾기)용 OCR. Python `make_ocr`와 같음.
pub fn make_ocr(settings: &Settings) -> Ocr {
    if settings.is_mock("ocr") {
        return Ocr::Mock;
    }
    make_envelope_ocr(settings)
}

/// 약 봉투 사진 분석(F05)용 OCR. Python `make_envelope_ocr`와 같음.
pub fn make_envelope_ocr(settings: &Settings) -> Ocr {
    if settings.is_mock("ocr") {
        return Ocr::EnvelopeMock;
    }
    // OCR_BASE_URL을 비우면 라우터(LLM_BASE_URL)를 쓴다 — Surya가 8080에 함께 있어서 따로 적지 않아도 된다.
    let base_url = if settings.ocr_base_url.is_empty() {
        settings.llm_base_url.as_str()
    } else {
        settings.ocr_base_url.as_str()
    };
    Ocr::Live(SuryaOcr::new(
        base_url,
        &settings.ocr_model,
        settings.ocr_timeout_seconds,
    ))
}

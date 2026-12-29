//! llama.cpp llama-server 라우터 임베딩 클라이언트.
//!
//! Python `providers/embedding/llamacpp.py`의 Rust 대응이다.
//! 채팅과 같은 라우터(포트 하나, LLM_BASE_URL)에 기본 임베딩 모델로 요청한다 —
//! 임베딩 전용 서버를 따로 띄우지 않는다.
//! 약 정보 적재처럼 문장이 많으면 `_BATCH`개씩 나눠 보낸다 (요청 하나가 너무 길어지지 않게).

use serde_json::{Value, json};

use crate::{config::Settings, errors::AppError, providers::http};

/// 한 번에 보내는 문장 수 (CPU에서 요청이 너무 길어지지 않게). Python `_BATCH`와 같음.
pub const BATCH: usize = 16;
/// 연결이 끊기거나 거부될 때 다시 시도하는 횟수. Python `_RETRIES`와 같음.
pub const RETRIES: u32 = 3;

/// models.jsonc의 기본 임베딩 모델 이름 (Python `model_defaults()[1]`과 같음).
/// Rust에는 models.jsonc 로더가 없어 기본값을 직접 둔다.
pub const DEFAULT_EMBEDDING_MODEL: &str = "bge-m3";

/// llama.cpp 임베딩 실물. Python `LlamaCppEmbedding`과 같음.
pub struct LlamaCppEmbedding {
    /// LLM_BASE_URL (라우터, 포트 하나). 끝의 `/`는 뗀다.
    pub base_url: String,
    /// models.jsonc 이름 — 라우터가 이 이름으로 모델을 골라 올린다.
    pub model: String,
    /// EMBEDDING_DIM — DB의 vector(차원)과 같아야 한다.
    pub dim: u32,
    pub timeout_secs: f64,
    /// 다시 시도 전 기다리는 시간의 기준(1, 2, 4배). 테스트에서는 0.
    pub retry_wait_secs: f64,
}

impl LlamaCppEmbedding {
    pub fn new(
        base_url: &str,
        model: &str,
        dim: u32,
        timeout_secs: f64,
        retry_wait_secs: f64,
    ) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            model: model.to_string(),
            dim,
            timeout_secs,
            retry_wait_secs,
        }
    }

    fn url(&self) -> String {
        format!("{}/embeddings", self.base_url)
    }

    fn model_opt(&self) -> Option<&str> {
        Some(self.model.as_str())
    }

    /// 연결 끊김·거부(LLM_UNAVAILABLE)만 잠깐 기다렸다 다시 시도한다.
    /// 시간 초과·서버 오류는 바로 올린다. Python `_post`와 같음.
    async fn post(&self, texts: &[String]) -> Result<Value, AppError> {
        let payload = json!({"model": self.model, "input": texts});
        let mut attempt: u32 = 0;
        loop {
            match http::post_json(&self.url(), &payload, self.timeout_secs, self.model_opt()).await
            {
                Ok(data) => return Ok(data),
                Err(err) if err.code == "LLM_UNAVAILABLE" && attempt < RETRIES => {
                    let wait = self.retry_wait_secs * f64::from(1 << attempt);
                    if wait > 0.0 {
                        tokio::time::sleep(std::time::Duration::from_secs_f64(wait)).await;
                    }
                    attempt += 1;
                }
                Err(err) => return Err(err),
            }
        }
    }

    async fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, AppError> {
        let data = self.post(texts).await?;
        let mut items: Vec<(i64, Vec<f32>)> = data
            .get("data")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| {
                        let index = row.get("index")?.as_i64()?;
                        let embedding = row.get("embedding")?.as_array()?;
                        let vector: Vec<f32> = embedding
                            .iter()
                            .filter_map(|v| v.as_f64().map(|f| f as f32))
                            .collect();
                        (vector.len() == embedding.len()).then_some((index, vector))
                    })
                    .collect()
            })
            .ok_or_else(|| {
                AppError::new(
                    "LLM_BAD_RESPONSE",
                    "임베딩 응답 형식이 올바르지 않습니다.",
                    502,
                )
            })?;
        items.sort_by_key(|(index, _)| *index);
        let vectors: Vec<Vec<f32>> = items.into_iter().map(|(_, v)| v).collect();

        if vectors.len() != texts.len() {
            return Err(AppError::new(
                "LLM_BAD_RESPONSE",
                "임베딩 개수가 입력 개수와 다릅니다.",
                502,
            ));
        }
        let mut wrong: Vec<u32> = vectors
            .iter()
            .map(|v| v.len() as u32)
            .filter(|len| *len != self.dim)
            .collect();
        wrong.sort_unstable();
        wrong.dedup();
        if !wrong.is_empty() {
            return Err(AppError::new(
                "EMBEDDING_DIM_MISMATCH",
                "임베딩 차원이 설정(EMBEDDING_DIM)과 다릅니다.",
                500,
            )
            .with_details(json!({"expected": self.dim, "got": wrong})));
        }
        Ok(vectors)
    }

    /// 문장 목록을 벡터 목록으로 바꾼다. 벡터 차원은 EMBEDDING_DIM.
    pub async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, AppError> {
        let mut vectors = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(BATCH) {
            vectors.extend(self.embed_batch(chunk).await?);
        }
        Ok(vectors)
    }
}

/// 문장 해시로 만든 고정 벡터 (같은 문장 → 같은 벡터).
/// Python `MockEmbedding`(sha256 기반)과 같은 자리다.
/// sha256 상자가 의존성에 없어 FNV-1a 해시 + LCG로 같은 성질(결정적·0~1)만 유지한다 —
/// mock-only로 남긴 부분이다 (실측 비교용이 아니라 테스트 자리 표시용).
pub fn mock_embed(dim: u32, texts: &[String]) -> Vec<Vec<f32>> {
    texts
        .iter()
        .map(|text| {
            // FNV-1a 64비트 해시로 씨앗을 만든다.
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for byte in text.bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
            // LCG로 dim개를 뽑는다.
            let mut state = hash.max(1);
            (0..dim)
                .map(|_| {
                    state = state
                        .wrapping_mul(6364_1362_2349_3781)
                        .wrapping_add(1_442_695);
                    ((state >> 33) as f64) / (u32::MAX as f64)
                })
                .map(|f| f as f32)
                .collect()
        })
        .collect()
}

/// 임베딩 제공자. mock 또는 실물 중 하나다.
pub enum Embedding {
    Mock { dim: u32 },
    Live(LlamaCppEmbedding),
}

impl Embedding {
    pub async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, AppError> {
        match self {
            Self::Mock { dim } => Ok(mock_embed(*dim, texts)),
            Self::Live(inner) => inner.embed(texts).await,
        }
    }

    /// mock인지.
    pub fn is_mock(&self) -> bool {
        matches!(self, Self::Mock { .. })
    }
}

/// 임베딩 연결. models.jsonc의 기본 임베딩 모델을 쓴다.
/// Python `providers/factory.py make_embedding`과 같음.
pub fn make_embedding(settings: &Settings) -> Embedding {
    if settings.is_mock("embedding") {
        return Embedding::Mock {
            dim: settings.embedding_dim,
        };
    }
    Embedding::Live(LlamaCppEmbedding::new(
        &settings.llm_base_url,
        DEFAULT_EMBEDDING_MODEL,
        settings.embedding_dim,
        settings.request_timeout_seconds,
        1.0,
    ))
}

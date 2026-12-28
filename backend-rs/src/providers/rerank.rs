//! 리랭커: 질문과 문서들을 받아 문서마다 0~1 점수 (높을수록 질문에 맞음).
//!
//! Python `providers/rerank/`의 Rust 대응이다. 채팅·임베딩과 같은 라우터
//! (LLM_BASE_URL)의 `/rerank`에 `"model": "bge-reranker"`로 요청한다.
//! 리랭커도 임베딩과 같은 라우터라 mock 전환은 `MOCK_EMBEDDING`을 따른다
//! (Python `factory.make_reranker`와 같다).

use serde_json::{Value, json};

use crate::{config::Settings, errors::AppError, providers::http};

/// 라우터에 올리는 리랭커 모델 이름 (Python `RERANK_MODEL`과 같다).
pub const RERANK_MODEL: &str = "bge-reranker";

/// 원점수(logit)에 씌워 0~1로 돌린다 (Python `_sigmoid`와 같다).
pub fn sigmoid(x: f64) -> f64 {
    1.0 / (1.0 + (-x).exp())
}

/// 질문 낱말이 문서에 몇 개 들어 있는지로 점수를 낸다 (Python `MockReranker`와 같다).
pub fn mock_rerank(query: &str, docs: &[String]) -> Vec<f32> {
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return vec![0.0; docs.len()];
    }
    docs.iter()
        .map(|d| {
            let hits = words.iter().filter(|w| d.contains(**w)).count();
            hits as f32 / words.len() as f32
        })
        .collect()
}

/// llama.cpp 라우터의 리랭커 실물. Python `LlamaCppReranker`와 같다.
pub struct LlamaCppReranker {
    /// LLM_BASE_URL (라우터, 포트 하나). 끝의 `/`는 뗀다.
    pub base_url: String,
    pub timeout_secs: f64,
    /// models.jsonc 이름 — 라우터가 이 이름으로 모델을 골라 올린다.
    pub model: String,
}

impl LlamaCppReranker {
    pub fn new(base_url: &str, timeout_secs: f64, model: &str) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            timeout_secs,
            model: model.to_string(),
        }
    }

    fn url(&self) -> String {
        format!("{}/rerank", self.base_url)
    }

    fn model_opt(&self) -> Option<&str> {
        Some(self.model.as_str())
    }

    /// 요청 본문 (Python `rerank`의 `post_json` 인자와 같다).
    /// 테스트에서 모양을 바로 보려고 열어 둔다.
    pub fn payload(&self, query: &str, docs: &[String]) -> Value {
        json!({
            "model": self.model,
            "query": query,
            "documents": docs,
            "top_n": docs.len(),
        })
    }

    /// 응답에서 문서 순서대로 점수를 꺼낸다 (없는 자리는 0).
    /// Python `rerank`의 `results` 읽기 + `sigmoid`와 같다.
    /// 테스트에서 가짜 `/rerank` 응답을 바로 넣어 보려고 열어 둔다.
    pub fn scores(data: &Value, len: usize) -> Vec<f32> {
        let mut scores = vec![0.0; len];
        if let Some(items) = data.get("results").and_then(Value::as_array) {
            for item in items {
                let (Some(index), Some(score)) = (
                    item.get("index").and_then(Value::as_u64),
                    item.get("relevance_score").and_then(Value::as_f64),
                ) else {
                    continue;
                };
                if (index as usize) < len {
                    scores[index as usize] = sigmoid(score) as f32;
                }
            }
        }
        scores
    }

    /// docs 순서대로 점수. 문서가 없으면 빈 목록.
    pub async fn rerank(&self, query: &str, docs: &[String]) -> Result<Vec<f32>, AppError> {
        if docs.is_empty() {
            return Ok(Vec::new());
        }
        let data = http::post_json(
            &self.url(),
            &self.payload(query, docs),
            self.timeout_secs,
            self.model_opt(),
        )
        .await?;
        Ok(Self::scores(&data, docs.len()))
    }
}

/// 리랭커 제공자. mock 또는 실물 중 하나다.
pub enum Rerank {
    Mock,
    Live(LlamaCppReranker),
}

impl Rerank {
    /// docs 순서대로 점수. 문서가 없으면 빈 목록.
    pub async fn rerank(&self, query: &str, docs: &[String]) -> Result<Vec<f32>, AppError> {
        match self {
            Self::Mock => Ok(mock_rerank(query, docs)),
            Self::Live(inner) => inner.rerank(query, docs).await,
        }
    }

    /// mock인지.
    pub fn is_mock(&self) -> bool {
        matches!(self, Self::Mock)
    }
}

/// 리랭커 연결 (임베딩과 같은 라우터라 `MOCK_EMBEDDING`을 따른다).
/// Python `providers/factory.py make_reranker`와 같음.
pub fn make_reranker(settings: &Settings) -> Rerank {
    if settings.is_mock("embedding") {
        return Rerank::Mock;
    }
    Rerank::Live(LlamaCppReranker::new(
        &settings.llm_base_url,
        settings.request_timeout_seconds,
        RERANK_MODEL,
    ))
}

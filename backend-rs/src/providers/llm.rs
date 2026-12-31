//! llama.cpp llama-server 라우터(OpenAI 호환 API) 채팅 클라이언트.
//!
//! Python `providers/llm/llamacpp.py`의 Rust 대응이다. 모델은 기본 채팅 모델.
//! 판정은 규칙 엔진이 하고, AI는 근거를 설명하는 문장만 만든다.

use serde_json::{Value, json};

use crate::{config::Settings, errors::AppError, providers::http, services::mock_data};

/// JSON 답을 기다릴 때 가정하는 가장 느린 생성 속도(토큰/초).
/// 800토큰 항목별 정리면 80초까지 기다린다.
/// 짧은 답(에이전트 한 단계, 192토큰)은 설정의 타임아웃이 더 길어 그대로 쓴다.
/// Python `JSON_MIN_TOKENS_PER_SECOND`와 같음.
pub const JSON_MIN_TOKENS_PER_SECOND: f64 = 10.0;

/// models.jsonc의 기본 채팅 모델 이름 (Python `model_defaults()[0]`과 같음).
/// Rust에는 models.jsonc 로더가 없어 기본값을 직접 둔다.
pub const DEFAULT_CHAT_MODEL: &str = "medgemma2";

/// 생각 조각 종류 (Python `chat_stream_parts`의 첫째 값과 같음).
pub const PART_REASONING: &str = "reasoning";
/// 답 조각 종류 (Python `chat_stream_parts`의 첫째 값과 같음).
pub const PART_ANSWER: &str = "answer";

/// 대화 한 턴. Python `ChatTurn`과 같음.
#[derive(Debug, Clone)]
pub struct ChatTurn {
    /// `"user"` 또는 `"assistant"`.
    pub role: String,
    pub content: String,
}

impl ChatTurn {
    /// 사용자 질문 턴.
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
        }
    }

    /// 이전 어시스턴트 답변 턴.
    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
        }
    }
}

/// llama.cpp 채팅 실물. Python `LlamaCppLLM`과 같음.
pub struct LlamaCppLlm {
    /// LLM_BASE_URL (라우터, 포트 하나). 끝의 `/`는 뗀다.
    pub base_url: String,
    /// models.jsonc 이름 — 라우터가 이 이름으로 모델을 골라 올린다.
    pub model: String,
    pub timeout_secs: f64,
    pub max_tokens: u32,
    /// 답 쓰기에서 먼저 생각할 토큰 수 (0이면 생각 안 함).
    /// 서버는 생각을 꺼 두고(계획·칸 채우기 JSON은 생각 없이) 답 쓰기 요청에서만 켠다.
    pub think_budget: u32,
    /// 항목별 정리(칸 채우기)에서 먼저 생각할 토큰 수 (0이면 지금처럼 생각 끔).
    pub overview_think_budget: u32,
    /// 답 쓰기 temperature. 운영 기본값 0.2 (Python 답쓰기 고정값과 같음).
    pub temperature: f64,
}

impl LlamaCppLlm {
    pub fn new(
        base_url: &str,
        model: &str,
        timeout_secs: f64,
        max_tokens: u32,
        think_budget: u32,
        overview_think_budget: u32,
        temperature: f64,
    ) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            model: model.to_string(),
            timeout_secs,
            max_tokens,
            think_budget,
            overview_think_budget,
            temperature,
        }
    }

    fn messages(&self, system: &str, turns: &[ChatTurn]) -> Vec<Value> {
        let mut messages = vec![json!({"role": "system", "content": system})];
        messages.extend(
            turns
                .iter()
                .map(|t| json!({"role": t.role, "content": t.content})),
        );
        messages
    }

    /// 기본 채팅 요청 본문. Python `_chat_payload`와 같음.
    fn chat_payload(&self, system: &str, turns: &[ChatTurn]) -> Value {
        json!({
            "model": self.model,
            "messages": self.messages(system, turns),
            "max_tokens": self.max_tokens,
            // 운영 기본값 0 (D 검증 조건). 근거에서 벗어나지 않도록 낮게 유지한다.
            "temperature": self.temperature,
        })
    }

    /// 생각을 켠 답 쓰기 요청. 생각은 think_budget까지만 하고(넘으면 서버가 생각을 끝냄)
    /// 답 한도는 따로 남긴다. 생각 글은 delta.reasoning_content로 따로 온다 (영어).
    /// Python `_think_payload`와 같음.
    fn think_payload(&self, system: &str, turns: &[ChatTurn]) -> Value {
        let mut payload = self.chat_payload(system, turns);
        payload["max_tokens"] = Value::from(self.max_tokens + self.think_budget);
        payload["chat_template_kwargs"] = json!({"enable_thinking": true});
        payload["thinking_budget_tokens"] = Value::from(self.think_budget);
        payload
    }

    /// JSON 강제 요청 본문. Python `_json_payload`와 같음.
    fn json_payload(&self, system: &str, turns: &[ChatTurn], tokens: u32) -> Value {
        json!({
            "model": self.model,
            "messages": self.messages(system, turns),
            // 기본은 에이전트 한 단계(생각 한 문장 + 도구 + 검색어). 항목별 정리처럼 칸이 많으면 늘려서 부른다
            "max_tokens": tokens,
            "temperature": 0,
            "response_format": {"type": "json_schema", "json_schema": {"name": "plan", "schema": Value::Null}},
        })
    }

    fn json_payload_with_schema(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
        tokens: u32,
    ) -> Value {
        let mut payload = self.json_payload(system, turns, tokens);
        payload["response_format"] = json!({
            "type": "json_schema",
            "json_schema": {"name": "plan", "schema": schema},
        });
        if self.think_budget > 0 {
            // 생각하는 모델은 JSON(계획·질문 정리 등)을 쓸 때 생각을 켜고 예산 0을 준다 — 바로 JSON을 쓴다.
            // 서버에서 생각을 꺼도 몰래 생각해 한도를 다 쓰고 JSON이 잘릴 수 있다 (Python `_json_payload`와 같음).
            // 칸 채우기(`chat_json_stream_parts`)는 아래에서 자기 예산으로 덮어쓴다.
            payload["chat_template_kwargs"] = json!({"enable_thinking": true});
            payload["thinking_budget_tokens"] = Value::from(0);
        }
        payload
    }

    fn url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    fn model_opt(&self) -> Option<&str> {
        Some(self.model.as_str())
    }

    /// 지난 대화를 포함해 다음 답변을 만든다. 마지막 턴은 사용자 질문이다.
    pub async fn chat(&self, system: &str, turns: &[ChatTurn]) -> Result<String, AppError> {
        let data = http::post_json(
            &self.url(),
            &self.chat_payload(system, turns),
            self.timeout_secs,
            self.model_opt(),
        )
        .await?;
        data.get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .ok_or_else(|| {
                AppError::new(
                    "LLM_BAD_RESPONSE",
                    "AI 서버 응답 형식이 올바르지 않습니다.",
                    502,
                )
            })
    }

    /// 답변을 만들어지는 대로 받는다 (OpenAI 호환 SSE: choices[0].delta.content).
    pub async fn chat_stream(
        &self,
        system: &str,
        turns: &[ChatTurn],
    ) -> Result<Vec<String>, AppError> {
        let deltas = http::stream_deltas(
            &self.url(),
            &self.chat_payload(system, turns),
            self.timeout_secs,
            self.model_opt(),
        )
        .await?;
        Ok(deltas
            .into_iter()
            .map(|d| d.content)
            .filter(|s| !s.is_empty())
            .collect())
    }

    /// `chat_stream`과 같지만 ('reasoning', 생각 조각) / ('answer', 답 조각)으로 나눠 돌려준다.
    /// think=true이고 모델에 생각 예산이 있으면 답 앞에 생각부터 한다.
    pub async fn chat_stream_parts(
        &self,
        system: &str,
        turns: &[ChatTurn],
        think: bool,
    ) -> Result<Vec<(String, String)>, AppError> {
        if !(think && self.think_budget > 0) {
            return Ok(self
                .chat_stream(system, turns)
                .await?
                .into_iter()
                .map(|piece| (PART_ANSWER.to_string(), piece))
                .collect());
        }
        let deltas = http::stream_deltas(
            &self.url(),
            &self.think_payload(system, turns),
            self.timeout_secs,
            self.model_opt(),
        )
        .await?;
        let mut parts = Vec::new();
        for delta in deltas {
            if !delta.reasoning.is_empty() {
                parts.push((PART_REASONING.to_string(), delta.reasoning));
            }
            if !delta.content.is_empty() {
                parts.push((PART_ANSWER.to_string(), delta.content));
            }
        }
        Ok(parts)
    }

    /// JSON 스키마에 맞는 답을 받는다 (에이전트의 도구 고르기, 칸 채우기).
    /// 지원하지 않거나 형식이 틀리면 None — 호출하는 쪽이 규칙 기반으로 대신 정한다.
    /// `no_think`면 생각을 켜고 예산 0을 주어 바로 JSON을 쓰게 한다
    /// (서버에서 생각을 꺼도 몰래 생각해 한도를 다 쓰는 모델용).
    pub async fn chat_json(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
        max_tokens: Option<u32>,
        no_think: bool,
    ) -> Result<Option<Value>, AppError> {
        // 스트리밍이 아니라 다 만들어질 때까지 기다리므로, 출력을 길게 요청하면 그만큼 더 기다린다
        let tokens = max_tokens.unwrap_or(192);
        let timeout = self
            .timeout_secs
            .max(f64::from(tokens) / JSON_MIN_TOKENS_PER_SECOND);
        let mut payload = self.json_payload_with_schema(system, turns, schema, tokens);
        if no_think {
            // 생각을 켜고 예산 0을 주면 바로 JSON을 쓴다 (생각 예산이 없는 모델도 이 호출만은 바로 쓰게).
            payload["chat_template_kwargs"] = json!({"enable_thinking": true});
            payload["thinking_budget_tokens"] = Value::from(0);
        }
        let data = http::post_json(&self.url(), &payload, timeout, self.model_opt()).await?;
        let parsed = data
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        Ok(parsed.filter(|v| v.is_object()))
    }

    /// `chat_json`과 같지만 JSON을 쓰기 전에 `think_budget` 토큰까지 생각하게 한다
    /// (생각하는 모델만, 짧은 판단에 쓰는 것). 생각하지 않는 모델이면 생각 끄고 바로 쓴다.
    /// Python `LlamaCppLLM.chat_json_think`와 같음.
    pub async fn chat_json_think(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
        think_budget: u32,
        max_tokens: Option<u32>,
    ) -> Result<Option<Value>, AppError> {
        // 생각하는 모델(think_budget이 있는 묶음)만 생각을 켠다. 생각 글(reasoning_content)은 버리고 JSON만 쓴다.
        if self.think_budget == 0 || think_budget == 0 {
            // 생각을 켜고 예산 0을 주면 바로 JSON을 쓴다 (Python `chat_json(no_think=True)`와 같음).
            return self
                .chat_json(system, turns, schema, max_tokens, true)
                .await;
        }
        let tokens = max_tokens.unwrap_or(192) + think_budget;
        let mut payload = self.json_payload_with_schema(system, turns, schema, tokens);
        payload["chat_template_kwargs"] = json!({"enable_thinking": true});
        payload["thinking_budget_tokens"] = Value::from(think_budget);
        let timeout = self
            .timeout_secs
            .max(f64::from(tokens) / JSON_MIN_TOKENS_PER_SECOND);
        let data = http::post_json(&self.url(), &payload, timeout, self.model_opt()).await?;
        let parsed = data
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        Ok(parsed.filter(|v| v.is_object()))
    }

    /// `chat_json`과 같지만 JSON 글을 만들어지는 대로 조각으로 돌려준다.
    pub async fn chat_json_stream(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
        max_tokens: Option<u32>,
    ) -> Result<Vec<String>, AppError> {
        // 스키마 강제(문법)는 스트리밍에서도 그대로 된다. 조각마다 기다리므로 설정 타임아웃이면 충분하다.
        let deltas = http::stream_deltas(
            &self.url(),
            &self.json_payload_with_schema(system, turns, schema, max_tokens.unwrap_or(192)),
            self.timeout_secs,
            self.model_opt(),
        )
        .await?;
        Ok(deltas
            .into_iter()
            .map(|d| d.content)
            .filter(|s| !s.is_empty())
            .collect())
    }

    /// `chat_json_stream`과 같지만 ('reasoning', 생각 조각) / ('answer', JSON 조각)으로 나눠 돌려준다.
    pub async fn chat_json_stream_parts(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
        max_tokens: Option<u32>,
    ) -> Result<Vec<(String, String)>, AppError> {
        let budget = self.overview_think_budget;
        if budget == 0 {
            return Ok(self
                .chat_json_stream(system, turns, schema, max_tokens)
                .await?
                .into_iter()
                .map(|piece| (PART_ANSWER.to_string(), piece))
                .collect());
        }
        // 생각은 budget까지만(넘으면 서버가 생각을 끝냄), 칸 JSON 한도는 따로 남긴다.
        let tokens = max_tokens.unwrap_or(192) + budget;
        let mut payload = self.json_payload_with_schema(system, turns, schema, tokens);
        payload["chat_template_kwargs"] = json!({"enable_thinking": true});
        payload["thinking_budget_tokens"] = Value::from(budget);
        let deltas =
            http::stream_deltas(&self.url(), &payload, self.timeout_secs, self.model_opt()).await?;
        let mut parts = Vec::new();
        for delta in deltas {
            if !delta.reasoning.is_empty() {
                parts.push((PART_REASONING.to_string(), delta.reasoning));
            }
            if !delta.content.is_empty() {
                parts.push((PART_ANSWER.to_string(), delta.content));
            }
        }
        Ok(parts)
    }

    /// 대화 기록 없이 한 번 묻고 답을 받는다.
    pub async fn generate(&self, system: &str, user: &str) -> Result<String, AppError> {
        self.chat(system, &[ChatTurn::user(user)]).await
    }
}

/// 채팅 제공자. mock 또는 실물 중 하나다.
pub enum Llm {
    Mock,
    Live(LlamaCppLlm),
}

impl Llm {
    /// mock 한 줄 설명. Python `MockLLM.generate`와 같다 (`user` 앞 80자).
    fn mock_generate(system: &str, user: &str) -> String {
        mock_data::mock_generate(system, user)
    }

    /// mock 채팅. Python `MockLLM.chat`과 같다 (숫자를 넣지 않는다).
    fn mock_chat(turns: &[ChatTurn]) -> String {
        let question = turns.last().map(|t| t.content.as_str()).unwrap_or("");
        let head: String = question.chars().take(60).collect();
        let history = if turns.len() > 1 {
            "지난 대화 참고"
        } else {
            "첫 질문"
        };
        format!("[mock 답변] '{head}'에 대한 답변 자리입니다. ({history})")
    }

    pub async fn chat(&self, system: &str, turns: &[ChatTurn]) -> Result<String, AppError> {
        match self {
            Self::Mock => Ok(Self::mock_chat(turns)),
            Self::Live(inner) => inner.chat(system, turns).await,
        }
    }

    pub async fn chat_stream(
        &self,
        system: &str,
        turns: &[ChatTurn],
    ) -> Result<Vec<String>, AppError> {
        match self {
            Self::Mock => Ok(vec![Self::mock_chat(turns)]),
            Self::Live(inner) => inner.chat_stream(system, turns).await,
        }
    }

    pub async fn chat_stream_parts(
        &self,
        system: &str,
        turns: &[ChatTurn],
        think: bool,
    ) -> Result<Vec<(String, String)>, AppError> {
        match self {
            Self::Mock => Ok(vec![(PART_ANSWER.to_string(), Self::mock_chat(turns))]),
            Self::Live(inner) => inner.chat_stream_parts(system, turns, think).await,
        }
    }

    pub async fn chat_json(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
        max_tokens: Option<u32>,
        no_think: bool,
    ) -> Result<Option<Value>, AppError> {
        match self {
            // mock은 JSON 강제 답이 없어 호출하는 쪽이 규칙 기반으로 대신 정한다.
            Self::Mock => Ok(None),
            Self::Live(inner) => {
                inner
                    .chat_json(system, turns, schema, max_tokens, no_think)
                    .await
            }
        }
    }

    /// `chat_json`과 같지만 JSON 글을 만들어지는 대로 조각으로 돌려준다.
    /// mock은 빈 조각 하나 (Python base: `chat_json`이 `None`이면 빈 조각).
    pub async fn chat_json_stream(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
        max_tokens: Option<u32>,
    ) -> Result<Vec<String>, AppError> {
        match self {
            Self::Mock => Ok(vec![String::new()]),
            Self::Live(inner) => {
                inner
                    .chat_json_stream(system, turns, schema, max_tokens)
                    .await
            }
        }
    }

    /// `chat_json_stream`과 같지만 ('reasoning', 생각 조각) / ('answer', JSON 조각)으로 나눈다.
    pub async fn chat_json_stream_parts(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
        max_tokens: Option<u32>,
    ) -> Result<Vec<(String, String)>, AppError> {
        match self {
            Self::Mock => Ok(vec![(PART_ANSWER.to_string(), String::new())]),
            Self::Live(inner) => {
                inner
                    .chat_json_stream_parts(system, turns, schema, max_tokens)
                    .await
            }
        }
    }

    /// mock은 JSON 강제 답이 없어 호출하는 쪽이 규칙 기반으로 대신 정한다
    /// (Python `MockLLM`은 `chat_json`을 두지 않아 base가 `None`을 돌려준다).
    pub async fn chat_json_think(
        &self,
        system: &str,
        turns: &[ChatTurn],
        schema: &Value,
        think_budget: u32,
        max_tokens: Option<u32>,
    ) -> Result<Option<Value>, AppError> {
        match self {
            Self::Mock => Ok(None),
            Self::Live(inner) => {
                inner
                    .chat_json_think(system, turns, schema, think_budget, max_tokens)
                    .await
            }
        }
    }

    pub async fn generate(&self, system: &str, user: &str) -> Result<String, AppError> {
        match self {
            Self::Mock => Ok(Self::mock_generate(system, user)),
            Self::Live(inner) => inner.generate(system, user).await,
        }
    }
}

/// 채팅 모델 연결. model을 비우면 기본 채팅 모델(models.jsonc의 default_chat).
/// Python `providers/factory.py make_llm`과 같음 — 생각 예산도 models.jsonc 묶음의
/// `think_budget`·`overview_think_budget`을 넘긴다 (없으면 0 = 생각 끔).
pub fn make_llm(settings: &Settings, model: Option<&str>) -> Llm {
    if settings.is_mock("llm") {
        return Llm::Mock;
    }
    let name: &str = match model {
        Some(name) => name,
        None => crate::prompts::default_chat_model().unwrap_or(DEFAULT_CHAT_MODEL),
    };
    let (think, overview_think) = crate::prompts::think_budgets(name);
    Llm::Live(LlamaCppLlm::new(
        &settings.llm_base_url,
        name,
        settings.request_timeout_seconds,
        settings.chat_max_tokens,
        think,
        overview_think,
        settings.answer_temperature,
    ))
}

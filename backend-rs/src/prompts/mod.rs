//! 채팅 모델별 프롬프트 묶음 등록부 (파이썬 `backend/app/prompts/__init__.py`를 옮김).
//!
//! 새 모델 넣을 때: `models.jsonc`의 models에 한 묶음 추가 → ini 다시 만들기 → 질문 세트로 확인 →
//! `default_chat`을 바꿈. 등록은 파일을 읽어 자동으로 된다.
//! 등록되지 않은 모델은 시험하지 않은 프롬프트로 답하지 않고 오류를 낸다.
//!
//! 파이썬과 달리 전역 정적 로딩을 하지 않는다: `load_from_dir`로 `models.jsonc`
//! 경로를 받아 읽는다. 호출할 때마다 같은 경로를 넘기면 된다.

pub mod base;
pub mod common;
pub mod loader;
pub mod pill;
pub mod symptom_search;

pub use base::{ChatPrompts, build_prompts};
pub use loader::{
    load_packs, load_prompts, load_think_budgets, loads_jsonc, model_defaults, pack_to_prompts,
    preload_order, render_ini,
};
pub use pill::{PILL_LOOK, pill_look_schema};
pub use symptom_search::{REWRITE, REWRITE_FORMS, REWRITE_KINDS, rewrite_schema};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::errors::AppError;

/// `models.jsonc` 경로. 환경 변수 `MODELS_JSONC`가 있으면 그것을 쓰고,
/// 없으면 작업 폴더에서 위로 찾는다 (서버는 저장소 맨 위, 테스트는 `backend-rs/`에서 돈다).
pub fn models_path() -> PathBuf {
    if let Ok(path) = std::env::var("MODELS_JSONC") {
        return PathBuf::from(path);
    }
    for candidate in ["models.jsonc", "../models.jsonc", "../../models.jsonc"] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return path;
        }
    }
    PathBuf::from("models.jsonc")
}

/// 프로세스에서 한 번만 읽어 두는 묶음 + 기본 채팅 모델 이름 (AI 연결을 만들 때 생각 예산을 찾는 데 씀).
/// 파일을 못 읽으면 `None` — 그때는 생각 예산 0(생각 끔)으로 둔다.
fn cached() -> Option<&'static (PromptRegistry, String)> {
    static CACHE: OnceLock<Option<(PromptRegistry, String)>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let path = models_path();
            let registry = load_from_dir(&path).ok()?;
            let (chat_default, _) = model_defaults(&path).ok()?;
            Some((registry, chat_default))
        })
        .as_ref()
}

/// `models.jsonc`의 기본 채팅 모델 이름 (못 읽으면 `None`).
pub fn default_chat_model() -> Option<&'static str> {
    cached().map(|(_, name)| name.as_str())
}

/// 모델의 (답 쓰기 생각 예산, 항목별 정리 생각 예산). Python `factory.make_llm`이
/// `think_budget_for`·`overview_think_budget_for`로 넘기는 값과 같다. 못 읽으면 (0, 0).
pub fn think_budgets(model: &str) -> (u32, u32) {
    let Some((registry, _)) = cached() else {
        return (0, 0);
    };
    let clamp = |v: i64| u32::try_from(v.max(0)).unwrap_or(0);
    (
        clamp(registry.think_budget_for(model)),
        clamp(registry.overview_think_budget_for(model)),
    )
}

/// `models.jsonc`에서 읽은 프롬프트·생각 예산 묶음 한 벌.
#[derive(Debug, Clone)]
pub struct PromptRegistry {
    prompts: BTreeMap<String, ChatPrompts>,
    think_budgets: BTreeMap<String, i64>,
    overview_think_budgets: BTreeMap<String, i64>,
}

/// `models.jsonc` 경로에서 묶음 한 벌을 읽는다 (등록 시점).
pub fn load_from_dir(models_jsonc: &Path) -> Result<PromptRegistry, AppError> {
    Ok(PromptRegistry {
        prompts: loader::load_prompts(models_jsonc)?,
        think_budgets: loader::load_think_budgets(models_jsonc, "think_budget")?,
        overview_think_budgets: loader::load_think_budgets(models_jsonc, "overview_think_budget")?,
    })
}

impl PromptRegistry {
    /// 모델 이름 → 프롬프트 묶음. 등록 안 된 모델은 `PROMPTS_NOT_FOUND` 오류를 낸다.
    pub fn prompts_for(&self, model: &str) -> Result<&ChatPrompts, AppError> {
        self.prompts
            .get(model)
            .ok_or_else(|| prompts_not_found(model))
    }

    /// 답 쓰기에서 모델이 먼저 생각할 토큰 수 (없으면 0 = 생각 안 함).
    pub fn think_budget_for(&self, model: &str) -> i64 {
        self.think_budgets.get(model).copied().unwrap_or(0)
    }

    /// 항목별 정리(칸 채우기)에서 먼저 생각할 토큰 수 (없으면 0 = 생각 켜지 않음).
    pub fn overview_think_budget_for(&self, model: &str) -> i64 {
        self.overview_think_budgets.get(model).copied().unwrap_or(0)
    }

    /// 든 모델 이름 목록.
    pub fn model_names(&self) -> Vec<&str> {
        self.prompts.keys().map(|name| name.as_str()).collect()
    }
}

/// 등록되지 않은 모델을 가리키는 오류 (파이썬 `chat_model_parts`의 자리).
/// 다른 모델용 프롬프트를 쓰지 않고 바로 실패한다.
pub fn prompts_not_found(model: &str) -> AppError {
    AppError::new(
        "PROMPTS_NOT_FOUND",
        format!(
            "채팅 모델 '{model}'에 맞춘 프롬프트가 없어요. models.jsonc(저장소 맨 위)에 묶음을 더하세요."
        ),
        500,
    )
}

/// 검증용: 모델명 → 필드명→문자열. 호출자가 파이썬 출력과 바이트 단위로 맞추는 용도다.
/// (읽기에 실패하면 바로 멈춘다: 검증 도구가 조용히 빈 표를 내지 않게.)
pub fn render_all(models_jsonc: &Path) -> BTreeMap<String, BTreeMap<String, String>> {
    match loader::load_prompts(models_jsonc) {
        Ok(prompts) => prompts
            .into_iter()
            .map(|(name, chat)| (name, chat.to_map()))
            .collect(),
        Err(error) => panic!("render_all: 모델 묶음을 읽지 못했어요: {}", error.message),
    }
}

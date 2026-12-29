//! mock 외부 연동. Python mock 제공자들의 대응이다.
//!
//! - 약 카탈로그: `providers/public_data/mock.py`의 `MockPublicDataClient`.
//! - 복용 주의 자료: `providers/drug_safety/mock.py`의 `MockDrugSafety`.
//! - LLM 한 줄 설명: `providers/llm/mock.py`의 `MockLLM.generate`.
//! - DUR 조회: mock 모드에서는 예시 규칙으로 판정한다 (`DurLookups(mock=True)`).
//!
//! 모두 예시이며 실제 약 정보가 아니다.

use std::collections::{HashMap, HashSet};

use crate::{
    errors::AppError,
    repositories::drugs::{closest_by_letters, pick_ids},
    rules::{
        intake_limits::{Limit, Strength},
        interaction_rules::InteractionRule,
        pill_match,
    },
    schemas::{
        drugs::{DrugDetail, DrugSummary},
        foods::FoodCaution,
    },
    services::mock_data,
};

/// mock 약 카탈로그. 예시 약 8개를 들고 있다.
pub struct MockDrugCatalog {
    drugs: Vec<DrugDetail>,
}

impl MockDrugCatalog {
    pub fn new() -> Self {
        Self {
            drugs: mock_data::mock_drugs(),
        }
    }

    fn of_kind(&self, kind: &str) -> Vec<&DrugDetail> {
        self.drugs.iter().filter(|d| d.kind == kind).collect()
    }

    /// 종류별 약 검색. 검색어가 비면 전체다 (대소문자 그대로 견준다).
    pub fn search_drugs(&self, kind: &str, query: &str) -> Vec<DrugDetail> {
        let q = query.trim();
        self.of_kind(kind)
            .into_iter()
            .filter(|d| q.is_empty() || d.product_name.contains(q))
            .cloned()
            .collect()
    }

    /// id로 약 하나 조회. 없으면 `None`이다.
    pub fn get_drug(&self, drug_id: i64) -> Option<DrugDetail> {
        self.drugs.iter().find(|d| d.id == drug_id).cloned()
    }

    /// 약 이름 → 약 번호. 못 찾은 이름은 빠진다.
    pub fn ids_by_names(&self, kind: &str, names: &[String]) -> HashMap<String, i64> {
        let rows: Vec<(i64, String)> = self
            .of_kind(kind)
            .into_iter()
            .map(|d| (d.id, d.product_name.clone()))
            .collect();
        pick_ids(names, &rows)
    }

    /// 제품명에 글자가 그대로 들어 있는 약 이름.
    pub fn names_containing(&self, kind: &str, part: &str, limit: i64) -> Vec<String> {
        self.of_kind(kind)
            .into_iter()
            .map(|d| d.product_name.clone())
            .filter(|n| !part.is_empty() && n.contains(part))
            .take(limit.max(0) as usize)
            .collect()
    }

    /// 제품명이 이 글자로 시작하는 약 이름, 짧은 것부터.
    pub fn names_starting(&self, kind: &str, prefix: &str, limit: i64) -> Vec<String> {
        let mut names: Vec<String> = self
            .of_kind(kind)
            .into_iter()
            .map(|d| d.product_name.clone())
            .filter(|n| !prefix.is_empty() && n.starts_with(prefix))
            .collect();
        names.sort_by_key(|n| n.len());
        names.into_iter().take(limit.max(0) as usize).collect()
    }

    /// 자음·모음으로 쪼개 견줘 닮은 제품명.
    pub fn names_by_letters(&self, kind: &str, name: &str, limit: i64) -> Vec<String> {
        let products: Vec<String> = self
            .of_kind(kind)
            .into_iter()
            .map(|d| d.product_name.clone())
            .collect();
        closest_by_letters(name, &products, limit)
    }

    /// 비슷한 제품명 (글자 비슷함 0.5 이상).
    pub fn similar_names(&self, kind: &str, name: &str, limit: i64) -> Vec<String> {
        let mut scored: Vec<(i64, String)> = self
            .of_kind(kind)
            .into_iter()
            .map(|d| {
                let score =
                    (pill_match::similarity(name.trim(), &d.product_name) * 1_000_000.0) as i64;
                (score, d.product_name.clone())
            })
            .filter(|(score, _)| *score >= 500_000)
            .collect();
        scored.sort_by(|a, b| b.cmp(a));
        scored
            .into_iter()
            .map(|(_, n)| n)
            .take(limit.max(0) as usize)
            .collect()
    }

    /// 약·음식 주의 정보.
    pub fn get_food_cautions(&self, drug_id: i64) -> Vec<FoodCaution> {
        mock_data::mock_food_cautions()
            .into_iter()
            .find(|(id, _)| *id == drug_id)
            .map(|(_, items)| items)
            .unwrap_or_default()
    }

    /// DUR 병용금기·효능군중복 예시 규칙.
    pub fn get_dur_rules(&self) -> Vec<InteractionRule> {
        mock_data::mock_dur_rules()
    }
}

impl Default for MockDrugCatalog {
    fn default() -> Self {
        Self::new()
    }
}

/// 약 카탈로그. mock(예시 8개)과 SQL(약 검색 데이터)을 같은 모양으로 쓴다.
/// Python `PublicDataClient`·`DrugsRepository` 자리에 둔다.
pub enum DrugCatalog {
    Mock(MockDrugCatalog),
    Sql(crate::repositories::drugs::SqlDrugsRepository),
}

impl DrugCatalog {
    /// mock인지. DUR 판정은 mock이면 예시 규칙으로 한다.
    pub fn is_mock(&self) -> bool {
        matches!(self, Self::Mock(_))
    }

    pub async fn search_drugs(
        &self,
        kind: &str,
        query: &str,
    ) -> Result<Vec<DrugSummary>, AppError> {
        match self {
            Self::Mock(catalog) => Ok(catalog
                .search_drugs(kind, query)
                .into_iter()
                .map(summary_of)
                .collect()),
            // SQL 저장소는 요약 형태로 바로 돌려준다 (항목 본문 없이 목록만 그릴 때).
            Self::Sql(repo) => repo
                .search_drugs(kind, query)
                .await
                .map_err(|_| AppError::internal()),
        }
    }

    pub async fn get_drug(&self, drug_id: i64) -> Result<Option<DrugDetail>, AppError> {
        match self {
            Self::Mock(catalog) => Ok(catalog.get_drug(drug_id)),
            Self::Sql(repo) => repo
                .get_drug(drug_id)
                .await
                .map_err(|_| AppError::internal()),
        }
    }

    pub async fn ids_by_names(
        &self,
        kind: &str,
        names: &[String],
    ) -> Result<HashMap<String, i64>, AppError> {
        match self {
            Self::Mock(catalog) => Ok(catalog.ids_by_names(kind, names)),
            Self::Sql(repo) => repo
                .ids_by_names(kind, names)
                .await
                .map_err(|_| AppError::internal()),
        }
    }

    pub async fn names_containing(
        &self,
        kind: &str,
        part: &str,
        limit: i64,
    ) -> Result<Vec<String>, AppError> {
        match self {
            Self::Mock(catalog) => Ok(catalog.names_containing(kind, part, limit)),
            Self::Sql(repo) => repo
                .names_containing(kind, part, limit)
                .await
                .map_err(|_| AppError::internal()),
        }
    }

    pub async fn names_starting(
        &self,
        kind: &str,
        prefix: &str,
        limit: i64,
    ) -> Result<Vec<String>, AppError> {
        match self {
            Self::Mock(catalog) => Ok(catalog.names_starting(kind, prefix, limit)),
            Self::Sql(repo) => repo
                .names_starting(kind, prefix, limit)
                .await
                .map_err(|_| AppError::internal()),
        }
    }

    pub async fn names_by_letters(
        &self,
        kind: &str,
        name: &str,
        limit: i64,
    ) -> Result<Vec<String>, AppError> {
        match self {
            Self::Mock(catalog) => Ok(catalog.names_by_letters(kind, name, limit)),
            Self::Sql(repo) => repo
                .names_by_letters(kind, name, limit)
                .await
                .map_err(|_| AppError::internal()),
        }
    }

    pub async fn similar_names(
        &self,
        kind: &str,
        name: &str,
        limit: i64,
    ) -> Result<Vec<String>, AppError> {
        match self {
            Self::Mock(catalog) => Ok(catalog.similar_names(kind, name, limit)),
            Self::Sql(repo) => repo
                .similar_names(kind, name, limit)
                .await
                .map_err(|_| AppError::internal()),
        }
    }

    pub async fn get_food_cautions(&self, drug_id: i64) -> Result<Vec<FoodCaution>, AppError> {
        match self {
            Self::Mock(catalog) => Ok(catalog.get_food_cautions(drug_id)),
            Self::Sql(repo) => repo
                .get_food_cautions(drug_id)
                .await
                .map_err(|_| AppError::internal()),
        }
    }

    /// DUR 예시 규칙. SQL 모드에서는 빈 목록이다 (실제 DUR 조회는 5단계).
    pub fn dur_rules(&self) -> Vec<InteractionRule> {
        match self {
            Self::Mock(catalog) => catalog.get_dur_rules(),
            Self::Sql(_) => vec![],
        }
    }
}

/// 약 상세 → 목록 요약. Python `DrugSummary.model_validate(d.model_dump())`와 같다.
fn summary_of(detail: DrugDetail) -> DrugSummary {
    DrugSummary {
        id: detail.id,
        kind: detail.kind,
        product_name: detail.product_name,
        company_name: detail.company_name,
        item_code: detail.item_code,
        image_url: detail.image_url,
        etc_otc: detail.etc_otc,
        permit_status: detail.permit_status,
        narcotic_kind: detail.narcotic_kind,
        ingredients: detail.ingredients,
        efficacy_group: detail.efficacy_group,
    }
}

/// mock 복용 주의 자료. Python `MockDrugSafety`의 대응이다.
pub struct SafetyClient;

impl SafetyClient {
    fn facts() -> Vec<(String, String, Vec<Strength>, Option<String>)> {
        mock_data::mock_safety_facts()
            .into_iter()
            .map(|(code, name, strengths, kind)| {
                let strengths = strengths
                    .into_iter()
                    .map(|(sname, mg, pers, scode)| Strength {
                        name: sname.clone(),
                        amount_mg: Some(mg),
                        pers,
                        code: scode,
                        as_name: String::new(),
                        as_mg: None,
                    })
                    .collect();
                (code, name, strengths, kind)
            })
            .collect()
    }

    /// 품목코드·제품명으로 한 건을 찾는다.
    pub fn find(item_code: &str, name: &str) -> Option<(String, Vec<Strength>)> {
        Self::facts()
            .into_iter()
            .find_map(|(code, pname, strengths, _)| {
                if code == item_code || pname == name {
                    Some((code, strengths))
                } else {
                    None
                }
            })
    }

    /// 복용 상한 목록.
    pub fn limits() -> Vec<Limit> {
        mock_data::mock_safety_limits()
            .into_iter()
            .map(|(ingredient, codes, parts, days)| Limit {
                ingredient,
                codes: codes.into_iter().collect::<HashSet<_>>(),
                size: 1,
                form: String::new(),
                parts,
                days,
                condition: String::new(),
            })
            .collect()
    }

    /// 품목코드의 병용금기: [(성분, 사유)].
    pub fn combo_taboos(item_code: &str) -> Vec<(String, String)> {
        mock_data::mock_safety_combo_taboos()
            .into_iter()
            .find(|(code, _)| code == item_code)
            .map(|(_, items)| items)
            .unwrap_or_default()
    }

    /// 품목코드의 DUR 효능군 이름들.
    pub fn efficacy_groups(item_code: &str) -> Vec<String> {
        mock_data::mock_safety_efficacy_groups()
            .into_iter()
            .find(|(code, _)| code == item_code)
            .map(|(_, groups)| groups)
            .unwrap_or_default()
    }
}

/// mock LLM. 한 줄 설명만 만든다.
pub struct LlmClient;

impl LlmClient {
    pub fn generate(system: &str, user: &str) -> String {
        mock_data::mock_generate(system, user)
    }
}

/// 식약처 DUR 조회 묶음. 4단계에서는 mock 판정만 쓴다.
/// Python `DurLookups`와 같다 (`mock=True` 자리).
pub struct DurLookups {
    pub mock: bool,
}

impl DurLookups {
    pub fn mock() -> Self {
        Self { mock: true }
    }
}

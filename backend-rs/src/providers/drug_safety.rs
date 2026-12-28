//! 복용 주의 판정에 쓸 자료. Python `providers/drug_safety/`의 대응이다.
//!
//! - 허가정보(상세): 주성분과 양(`MATERIAL_NAME`), 성분 코드(`MAIN_ITEM_INGR`),
//!   마약류 구분(`NARCOTIC_KIND_CODE`). 심평원 보험코드(`EDI_CODE`)로 바로 찾을 수 있다.
//! - DUR 성분정보: 용량주의(하루 최대 용량)·투여기간주의(최대 투여일수).
//!
//! 조회 실패는 오류, 뒤에서 받는 중이면 `LookupPending` (서비스가 줄 맨 뒤에서 다시 시도).
//! mock이면 `services::mock_data` 예시 자료를 쓴다. 실키는 없어 실행하지 않았다.

use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;

use super::public_data::dur::{self, DurApiClient};
use crate::{
    config::Settings,
    errors::AppError,
    rules::intake_limits::{Limit, Strength, parse_max_qty, parse_pers, to_mg},
    services::{mock_clients::SafetyClient, mock_data},
};

/// 아직 받지 못해 뒤에서 받는 중인 자료.
#[derive(Debug, Clone)]
pub struct LookupPending;

impl std::fmt::Display for LookupPending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "뒤에서 받는 중인 자료입니다.")
    }
}

impl std::error::Error for LookupPending {}

/// 약 하나. Python `drug_safety/base.py`의 `DrugFact`와 같다.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DrugFact {
    /// 품목기준코드.
    pub item_code: String,
    pub product_name: String,
    pub strengths: Vec<Strength>,
    /// `'향정'`·`'마약'`·`'한외마약'`, 아니면 빈 값.
    pub narcotic: String,
    /// 이름만으로는 함량이 여러 가지라 하나로 정하지 못함. 성분·마약류만 쓴다.
    pub strength_unknown: bool,
}

impl DrugFact {
    pub fn is_narcotic(&self) -> bool {
        !self.narcotic.is_empty()
    }
}

fn text(value: Option<&serde_json::Value>) -> String {
    match value {
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::String(s)) => s.trim().to_string(),
        Some(other) => other.to_string().trim_matches('"').to_string(),
    }
}

fn squash(text: &str) -> String {
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("정규식 오류"));
    SPACES.replace_all(text, "").into_owned()
}

static AS_FORM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(.+?)\s*(?:\(으\)|으)?로서\s*(\d[\d,]*)\s*(마이크로그램|밀리그램|그램|mg|㎎|g|㎍|μg)",
    )
    .expect("정규식 오류")
});

/// 허가정보의 `MATERIAL_NAME` → 주성분 양.
pub fn parse_strengths(material: &str, main_ingredients: &str) -> Vec<Strength> {
    static CODE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([A-Z]\d+)\]([^|\[]*)").expect("정규식 오류"));
    let codes: std::collections::HashMap<String, String> = CODE
        .captures_iter(main_ingredients)
        .map(|c| (squash(&c[2]), c[1].to_string()))
        .collect();
    let mut out = Vec::new();
    let mut pers: Vec<(f64, String)> = Vec::new();
    for block in material.split(';') {
        let mut cells: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
        for cell in block.split('|') {
            if let Some((key, value)) = cell.split_once(':') {
                cells.insert(key.trim(), value.trim());
            }
        }
        let name = cells.get("성분명").unwrap_or(&"").to_string();
        if name.is_empty() {
            continue;
        }
        let parsed = parse_pers(cells.get("총량").unwrap_or(&""));
        if !parsed.is_empty() {
            pers = parsed;
        }
        let as_form = cells.get("성분정보").and_then(|s| AS_FORM.captures(s));
        out.push(Strength {
            name: name.clone(),
            amount_mg: to_mg(
                cells.get("분량").unwrap_or(&""),
                cells.get("단위").unwrap_or(&""),
            ),
            pers: pers.clone(),
            code: codes.get(&squash(&name)).cloned().unwrap_or_default(),
            as_name: as_form
                .as_ref()
                .map(|c| c[1].trim().to_string())
                .unwrap_or_default(),
            as_mg: as_form.and_then(|c| to_mg(c[2].trim_end_matches(['.', ',']).trim(), &c[3])),
        });
    }
    out
}

/// 이름 비교용: 괄호·띄어쓰기를 빼고 캡슐·함량 단위 표기를 맞춘다.
fn name_key(name: &str) -> String {
    static PAREN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\([^)]*\)").expect("정규식 오류"));
    static CAPSULE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"캅셀|캡셀").expect("정규식 오류"));
    static UNIT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(\d)(?:㎎|[mM][gG]|밀리그[램람])").expect("정규식 오류"));
    let bare: String = PAREN.replace_all(&squash(name), "").into_owned();
    let bare = bare.trim_end_matches('_').to_string();
    UNIT.replace_all(&CAPSULE.replace_all(&bare, "캡슐"), "${1}mg")
        .into_owned()
}

fn bare_name(name: &str) -> String {
    static PAREN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\([^)]*\)").expect("정규식 오류"));
    PAREN
        .replace_all(&squash(name), "")
        .trim_end_matches('_')
        .to_string()
}

pub fn to_fact(item: &serde_json::Value, strength_unknown: bool) -> DrugFact {
    DrugFact {
        item_code: text(item.get("ITEM_SEQ")),
        product_name: text(item.get("ITEM_NAME")),
        strengths: parse_strengths(
            &text(item.get("MATERIAL_NAME")),
            &text(item.get("MAIN_ITEM_INGR")),
        ),
        narcotic: text(item.get("NARCOTIC_KIND_CODE")),
        strength_unknown,
    }
}

/// 이름이 같은 약. 없으면 뒤에 함량만 더 붙은 약.
/// 함량이 여러 가지면 성분 구성·마약류가 모두 같을 때만 함량 모름으로 돌려준다.
pub fn pick_by_name(items: &[serde_json::Value], name: &str) -> Option<DrugFact> {
    let key = name_key(name);
    let mut ordered: Vec<&serde_json::Value> = items.iter().collect();
    ordered.sort_by_key(|i| text(i.get("CANCEL_NAME")) != "정상");
    let named: Vec<(String, &serde_json::Value)> = ordered
        .iter()
        .map(|i| (name_key(&text(i.get("ITEM_NAME"))), *i))
        .collect();
    if let Some((_, item)) = named.iter().find(|(n, _)| *n == key) {
        return Some(to_fact(item, false));
    }
    let longer: Vec<&serde_json::Value> = named
        .iter()
        .filter(|(n, _)| {
            n.starts_with(key.as_str()) && n[key.len()..].starts_with(|c: char| c.is_ascii_digit())
        })
        .map(|(_, i)| *i)
        .collect();
    let facts: Vec<DrugFact> = longer
        .iter()
        .map(|i| to_fact(i, longer.len() > 1))
        .collect();
    let mut kinds: HashSet<(String, Vec<String>)> = HashSet::new();
    for f in &facts {
        let mut names: Vec<String> = f.strengths.iter().map(|s| s.name.clone()).collect();
        names.sort();
        names.dedup();
        kinds.insert((f.narcotic.clone(), names));
    }
    if kinds.len() == 1 {
        facts.into_iter().next()
    } else {
        None
    }
}

/// DUR 성분정보 줄 → 기준. 삭제된 기준과 하루 mg·일수로 읽을 수 없는 기준은 뺀다.
pub fn parse_limits(
    dose_rows: &[serde_json::Value],
    period_rows: &[serde_json::Value],
) -> Vec<Limit> {
    static MIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[D\d+\]").expect("정규식 오류"));
    static CODE_M: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[(M\d+)\]").expect("정규식 오류"));
    static DAYS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(\d+)\s*일$").expect("정규식 오류"));
    let mut limits = Vec::new();
    let rows: Vec<(&serde_json::Value, bool)> = dose_rows
        .iter()
        .map(|r| (r, true))
        .chain(period_rows.iter().map(|r| (r, false)))
        .collect();
    for (row, is_dose) in rows {
        let del = text(row.get("DEL_YN"));
        if !del.is_empty() && del != "정상" {
            continue;
        }
        let ingredient = text(row.get("INGR_NAME"));
        let remark = text(row.get("REMARK"));
        let mut size = 1;
        if text(row.get("MIX_TYPE")) == "복합" {
            size += MIX.find_iter(&text(row.get("MIX_INGR"))).count();
            if size == 1 {
                // 무엇과 섞인 약의 기준인지 모름.
                continue;
            }
        }
        let codes: HashSet<String> = CODE_M
            .captures_iter(&text(row.get("ORI_INGR")))
            .map(|c| c[1].to_string())
            .collect();
        let form = text(row.get("FORM_NAME"));
        let form = if form.is_empty() && remark.contains("주사") {
            "주사제".to_string()
        } else {
            form
        };
        if is_dose {
            if let Some((parts, condition)) = parse_max_qty(&ingredient, &text(row.get("MAX_QTY")))
            {
                limits.push(Limit {
                    ingredient,
                    codes,
                    size,
                    form,
                    parts,
                    days: 0,
                    condition,
                });
            }
        } else if let Some(m) = DAYS.captures(&text(row.get("MAX_DOSAGE_TERM")))
            && let Ok(days) = m[1].parse::<i64>()
        {
            limits.push(Limit {
                ingredient,
                codes,
                size,
                form,
                parts: Vec::new(),
                days,
                condition: String::new(),
            });
        }
    }
    limits
}

/// 식약처 자료로 복용 주의 판정 자료를 만든다.
#[derive(Debug, Clone)]
pub struct MfdsDrugSafety {
    permit_url: String,
    permit_key: String,
    ingredient_url: String,
    dur_key: String,
    dur: DurApiClient,
    timeout: f64,
}

impl MfdsDrugSafety {
    pub fn new(
        permit_url: &str,
        permit_key: &str,
        ingredient_url: &str,
        dur_key: &str,
        dur: DurApiClient,
        timeout: f64,
    ) -> Self {
        Self {
            permit_url: permit_url.to_string(),
            permit_key: permit_key.to_string(),
            ingredient_url: ingredient_url.trim_end_matches('/').to_string(),
            dur_key: dur_key.to_string(),
            dur,
            timeout,
        }
    }

    /// 응답 `body`. 키가 주소에 들어가므로 원래 오류를 잇지 않고 오류 종류만 남긴다.
    async fn body_of(
        &self,
        url: &str,
        params: &[(&str, String)],
    ) -> Result<serde_json::Value, AppError> {
        let mut reason = "Request".to_string();
        for attempt in 0..2 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            match super::public_data::http_get_json(url, params, self.timeout).await {
                Ok(data) => {
                    let code = data
                        .get("header")
                        .and_then(|h| h.get("resultCode"))
                        .and_then(|c| c.as_str())
                        .unwrap_or("");
                    if code.is_empty() || code == "00" {
                        return Ok(data.get("body").cloned().unwrap_or(serde_json::Value::Null));
                    }
                    reason = "오류 응답".to_string();
                }
                Err(f) => {
                    reason = match f.status {
                        Some(code) if code >= 500 => {
                            // 500 미만이면 다시 불러도 같아서 그만둔다.
                            format!("HTTP {code}")
                        }
                        Some(code) => {
                            return Err(AppError::new(
                                "PUBLIC_API_ERROR",
                                format!(
                                    "식약처 조회 실패({}): HTTP {code}",
                                    url.rsplit('/').next().unwrap_or("")
                                ),
                                502,
                            ));
                        }
                        None => f.kind.to_string(),
                    };
                    if f.status.is_some_and(|c| c < 500) {
                        break;
                    }
                }
            }
        }
        Err(AppError::new(
            "PUBLIC_API_ERROR",
            format!(
                "식약처 조회 실패({}): {reason}",
                url.rsplit('/').next().unwrap_or("")
            ),
            502,
        ))
    }

    /// 항목이 `{"item": {...}}`로 한 번 더 감싸여 오기도 한다 (DUR 성분정보).
    fn items_of(body: &serde_json::Value) -> Vec<serde_json::Value> {
        body.get("items")
            .and_then(|i| i.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|i| {
                        i.get("item")
                            .filter(|inner| inner.is_object())
                            .cloned()
                            .unwrap_or_else(|| i.clone())
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn permits(
        &self,
        params: Vec<(&str, String)>,
    ) -> Result<Vec<serde_json::Value>, AppError> {
        let mut all = vec![
            ("serviceKey", self.permit_key.clone()),
            ("type", "json".to_string()),
            ("pageNo", "1".to_string()),
            ("numOfRows", "30".to_string()),
        ];
        all.extend(params);
        Ok(Self::items_of(&self.body_of(&self.permit_url, &all).await?))
    }

    /// 보험코드 → 품목기준코드 → 제품명 순서로 찾는다. 없는 약이면 `None`, 조회 실패는 오류.
    pub async fn find(
        &self,
        insurance_code: &str,
        item_code: &str,
        name: &str,
    ) -> Result<Option<DrugFact>, AppError> {
        static NINE_DIGITS: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^\d{9}$").expect("정규식 오류"));
        if NINE_DIGITS.is_match(insurance_code) {
            let items = self
                .permits(vec![("edi_code", insurance_code.to_string())])
                .await?;
            for item in &items {
                if text(item.get("EDI_CODE"))
                    .split(',')
                    .any(|c| c == insurance_code)
                {
                    return Ok(Some(to_fact(item, false)));
                }
            }
        }
        if !item_code.is_empty() {
            let items = self
                .permits(vec![("item_seq", item_code.to_string())])
                .await?;
            for item in &items {
                if text(item.get("ITEM_SEQ")) == item_code {
                    return Ok(Some(to_fact(item, false)));
                }
            }
        }
        let bare = bare_name(name);
        let short: String = bare
            .char_indices()
            .find(|(_, c)| c.is_ascii_digit())
            .map(|(i, _)| bare[..i].to_string())
            .unwrap_or_else(|| bare.clone());
        // `mg`와 `밀리그램`은 제품마다 다르게 적혀 있어, 못 찾으면 숫자 앞까지만으로 한 번 더 찾는다.
        let mut words = vec![bare];
        if short != words[0] {
            words.push(short);
        }
        for word in words {
            if word.chars().count() >= 2 {
                let items = self.permits(vec![("item_name", word.clone())]).await?;
                if let Some(fact) = pick_by_name(&items, name) {
                    return Ok(Some(fact));
                }
            }
        }
        Ok(None)
    }

    /// DUR 용량주의·투여기간주의 기준 전체. 조회 실패는 오류.
    pub async fn limits(&self) -> Result<Vec<Limit>, AppError> {
        Ok(parse_limits(
            &self.rows("getCpctyAtentInfoList02").await?,
            &self.rows("getMdctnPdAtentInfoList02").await?,
        ))
    }

    async fn rows(&self, op: &str) -> Result<Vec<serde_json::Value>, AppError> {
        let params = |page: i64| {
            vec![
                ("serviceKey", self.dur_key.clone()),
                ("type", "json".to_string()),
                ("pageNo", page.to_string()),
                ("numOfRows", "500".to_string()),
            ]
        };
        let first = self
            .body_of(&format!("{}/{}", self.ingredient_url, op), &params(1))
            .await?;
        let total = first
            .get("totalCount")
            .and_then(|c| c.as_i64())
            .unwrap_or(0);
        let mut rows = Self::items_of(&first);
        let pages = (total.max(0) + 499) / 500;
        // Python은 스레드로 동시에 받는다. 여기는 순서대로 받는다.
        for page in 2..=pages {
            let body = self
                .body_of(&format!("{}/{}", self.ingredient_url, op), &params(page))
                .await?;
            rows.extend(Self::items_of(&body));
        }
        Ok(rows)
    }

    /// 병용금기 (상대 성분별). 우리 약 데이터에 없는 약에 쓴다.
    pub async fn combo_taboos(
        &self,
        item_code: &str,
    ) -> Result<Vec<crate::schemas::drugs::ComboTaboo>, AppError> {
        let (rows, _) = self.dur.fetch_combo_taboos(item_code).await?;
        Ok(dur::group_combo_taboos(&rows))
    }

    /// DUR 효능군 이름들.
    pub async fn efficacy_groups(&self, item_code: &str) -> Result<Vec<String>, AppError> {
        self.dur.fetch_efficacy_groups(item_code).await
    }

    /// 실패로 기억한 조회를 다시 시도할 수 있게 한다 (실패를 기억하지 않는다).
    pub fn forget_failures(&self) {}
}

/// 복용 주의 예시 자료. `services::mock_data`와 같다 (실제 약 정보·기준이 아니다).
pub struct MockDrugSafety;

impl MockDrugSafety {
    pub fn find(_insurance_code: &str, item_code: &str, name: &str) -> Option<(DrugFact, bool)> {
        mock_data::mock_safety_facts()
            .into_iter()
            .find(|(code, pname, _, _)| code == item_code || pname == name)
            .map(|(code, pname, strengths, narcotic)| {
                (
                    DrugFact {
                        item_code: code,
                        product_name: pname,
                        strengths: strengths
                            .into_iter()
                            .map(|(sname, mg, pers, scode)| Strength {
                                name: sname,
                                amount_mg: Some(mg),
                                pers,
                                code: scode,
                                as_name: String::new(),
                                as_mg: None,
                            })
                            .collect(),
                        narcotic: narcotic.unwrap_or_default(),
                        strength_unknown: false,
                    },
                    false,
                )
            })
    }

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

    pub fn combo_taboos(item_code: &str) -> Vec<(String, String)> {
        SafetyClient::combo_taboos(item_code)
    }

    pub fn efficacy_groups(item_code: &str) -> Vec<String> {
        SafetyClient::efficacy_groups(item_code)
    }
}

/// 복용 주의 자료 제공자. mock(예시) 또는 실제 식약처 API.
#[derive(Debug, Clone)]
pub enum DrugSafetyProvider {
    Mock,
    Live(MfdsDrugSafety),
}

impl DrugSafetyProvider {
    pub fn is_mock(&self) -> bool {
        matches!(self, Self::Mock)
    }
}

/// 내 정보 '복용 주의' 자료 (허가정보의 성분 양·마약류, DUR 성분정보의 기준).
/// 약 데이터가 mock이면 예시 자료. 키가 모자라면 501 + 기존 메시지.
pub fn make_drug_safety(settings: &Settings) -> Result<DrugSafetyProvider, AppError> {
    if settings.is_mock("drug_db") {
        return Ok(DrugSafetyProvider::Mock);
    }
    if settings.drug_permit_api_url.is_empty()
        || settings.data_go_kr_api_key.is_empty()
        || settings.dur_api_url.is_empty()
        || settings.dur_api_key.is_empty()
    {
        return Err(AppError::not_implemented(
            "복용 주의 확인은 DATA_GO_KR_API_KEY, DUR_API_URL, DUR_API_KEY 설정이 필요합니다.",
        ));
    }
    let dur = dur::DurApiClient::new(
        &settings.dur_api_url,
        &settings.dur_api_key,
        settings.request_timeout_seconds,
        1,
    )?;
    Ok(DrugSafetyProvider::Live(MfdsDrugSafety::new(
        &settings.drug_permit_api_url,
        &settings.data_go_kr_api_key,
        &settings.dur_ingredient_api_url,
        &settings.dur_api_key,
        dur,
        settings.drug_label_timeout_seconds,
    )))
}

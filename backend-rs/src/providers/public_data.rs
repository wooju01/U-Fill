//! 공공데이터 API 클라이언트. Python `providers/public_data/`의 대응이다.
//!
//! - `e_drug`: 식약처 e약은요 (일반의약품 위주, 약 4,700건).
//! - `dur`: 식약처 DUR 품목정보 (전문의약품 포함, 약 23,500건) + 병용금기·효능군 실시간 조회.
//! - `pill_id`: 식약처 낱알식별 정보 (전체 페이징 적재용, 약 25,554건).
//! - `animal`: 검역본부 동물용의약품 허가 (odcloud 실시간 + CSV 적재).
//!
//! 실호출 코드는 있으나 실키가 없어 실행하지 않았다 (mock-only).
//! 공공 API는 GET+쿼리 호출이라 llama용 `crate::providers::http`(POST·SSE)와는 별도로
//! 이 파일의 작은 `http_get_json`을 쓴다.

use std::time::Duration;

use chrono::NaiveDate;
use serde_json::Value;

use crate::{config::Settings, schemas::drugs::DrugSection};

/// 작은 HTTP 실패. 키가 주소에 들어가므로 주소·키는 담지 않는다.
pub(crate) struct HttpFail {
    /// HTTP 상태 (연결 실패·파싱 실패면 `None`).
    pub status: Option<u16>,
    /// 오류 종류 (`Timeout`·`Connect`·`Decode`·`Request`).
    pub kind: &'static str,
}

impl HttpFail {
    /// `HTTP 403`처럼 상태가 있으면 그쪽, 없으면 종류만.
    pub fn short(&self) -> String {
        match self.status {
            Some(code) => format!("HTTP {code}"),
            None => self.kind.to_string(),
        }
    }
}

/// GET 한 건을 JSON으로 받는다.
pub(crate) async fn http_get_json(
    url: &str,
    params: &[(&str, String)],
    timeout: f64,
) -> Result<Value, HttpFail> {
    let kind_of = |e: &reqwest::Error| -> &'static str {
        if e.is_timeout() {
            "Timeout"
        } else if e.is_connect() {
            "Connect"
        } else if e.is_decode() {
            "Decode"
        } else {
            "Request"
        }
    };
    // Python `httpx` 기본값처럼 리다이렉트를 따라가지 않는다 (공공 API는 직접 주소).
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs_f64(timeout.max(1.0)))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| HttpFail {
            status: None,
            kind: "Request",
        })?;
    let mut req = client.get(url);
    for (k, v) in params {
        req = req.query(&[(k, v)]);
    }
    let res = req.send().await.map_err(|e| HttpFail {
        status: e.status().map(|s| s.as_u16()),
        kind: kind_of(&e),
    })?;
    let status = res.status();
    if !status.is_success() {
        return Err(HttpFail {
            status: Some(status.as_u16()),
            kind: "Request",
        });
    }
    res.json::<Value>().await.map_err(|e| HttpFail {
        status: None,
        kind: kind_of(&e),
    })
}

/// API에서 받은 약 하나 (DB 저장 전). Python `e_drug.FetchedDrug`와 같다.
#[derive(Debug, Clone)]
pub struct FetchedDrug {
    /// 품목기준코드 (`itemSeq`).
    pub item_code: String,
    pub product_name: String,
    pub company_name: Option<String>,
    pub image_url: Option<String>,
    pub updated_at: Option<NaiveDate>,
    pub sections: Vec<DrugSection>,
    /// DUR 품목정보에서 채우는 값 (e약은요에는 없음).
    pub ingredients: Vec<String>,
    /// 약효 분류 (예: 진해거담제).
    pub efficacy_group: Option<String>,
    /// 전문의약품 / 일반의약품.
    pub etc_otc: Option<String>,
    /// 마약류 구분 (허가정보에서만, 빈 값이면 마약류 아님).
    pub narcotic_kind: Option<String>,
    /// 동물용 약: 최신 허가 목록에 있는지 (`animal::LISTED`/`UNLISTED`).
    pub permit_status: Option<String>,
}

/// 받은 한 페이지. Python `e_drug.FetchedPage`와 같다.
#[derive(Debug, Clone)]
pub struct FetchedPage {
    pub total_count: i64,
    pub items: Vec<FetchedDrug>,
}

pub mod e_drug {
    //! 식약처 e약은요(의약품개요정보) API 클라이언트 (공공데이터포털 15075057).
    //!
    //! 목록 조회로 페이지 단위로 받아 오고, 항목을 6개 항목으로 나눈다.

    use chrono::NaiveDate;
    use regex::Regex;
    use std::sync::LazyLock;

    use super::{FetchedDrug, FetchedPage, http_get_json};
    use crate::{config::Settings, errors::AppError, schemas::drugs::DrugSection};

    pub const SOURCE: &str = "식약처 e약은요";

    /// API 필드 → 항목 종류. 같은 종류가 여럿이면 순서대로 이어 붙인다.
    const FIELD_TO_SECTION: &[(&str, &str)] = &[
        ("efcyQesitm", "효능"),
        ("useMethodQesitm", "사용법"),
        ("atpnWarnQesitm", "주의사항"),
        ("atpnQesitm", "주의사항"),
        ("intrcQesitm", "상호작용"),
        ("seQesitm", "부작용"),
        ("depositMethodQesitm", "보관법"),
    ];

    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("정규식 오류"));

    /// HTML 태그·엔티티를 지우고 줄바꿈은 문단 단위로 정리한다.
    pub fn clean_text(value: Option<&str>) -> String {
        let Some(value) = value else {
            return String::new();
        };
        // `html_escape` 없이 흔한 엔티티만 푼다 (새 의존 없이).
        let text = TAG.replace_all(value, " ");
        let text = text
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&nbsp;", " ");
        text.split('\n')
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\D").expect("정규식 오류"));

    pub fn parse_date(value: Option<&str>) -> Option<NaiveDate> {
        let digits: String = DIGITS.replace_all(value.unwrap_or(""), "").into_owned();
        if digits.len() < 8 {
            return None;
        }
        NaiveDate::from_ymd_opt(
            digits[0..4].parse().ok()?,
            digits[4..6].parse().ok()?,
            digits[6..8].parse().ok()?,
        )
    }

    /// API 응답 한 건을 `FetchedDrug`로 바꾼다.
    pub fn parse_item(item: &serde_json::Value) -> Option<FetchedDrug> {
        let code = item
            .get("itemSeq")?
            .to_string()
            .trim_matches('"')
            .to_string();
        if code.is_empty() || code == "null" {
            return None;
        }
        let mut merged: Vec<(String, Vec<String>)> = Vec::new();
        for (field, section_type) in FIELD_TO_SECTION {
            let body = clean_text(item.get(field).and_then(|v| v.as_str()));
            if body.is_empty() {
                continue;
            }
            match merged.iter_mut().find(|(t, _)| t == section_type) {
                Some((_, parts)) => parts.push(body),
                None => merged.push((section_type.to_string(), vec![body])),
            }
        }
        let name = clean_text(item.get("itemName").and_then(|v| v.as_str()));
        Some(FetchedDrug {
            item_code: code.clone(),
            product_name: if name.is_empty() { code } else { name },
            company_name: {
                let c = clean_text(item.get("entpName").and_then(|v| v.as_str()));
                if c.is_empty() { None } else { Some(c) }
            },
            image_url: item
                .get("itemImage")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            updated_at: parse_date(item.get("updateDe").and_then(|v| v.as_str()))
                .or_else(|| parse_date(item.get("openDe").and_then(|v| v.as_str()))),
            sections: merged
                .into_iter()
                .map(|(section_type, parts)| DrugSection {
                    section_type,
                    body: parts.join("\n"),
                    source: SOURCE.to_string(),
                })
                .collect(),
            ingredients: Vec::new(),
            efficacy_group: None,
            etc_otc: None,
            narcotic_kind: None,
            permit_status: None,
        })
    }

    pub struct EDrugApiClient {
        base_url: String,
        api_key: String,
        timeout: f64,
    }

    impl EDrugApiClient {
        pub fn new(base_url: &str, api_key: &str, timeout: f64) -> Result<Self, AppError> {
            if base_url.is_empty() || api_key.is_empty() {
                return Err(AppError::new(
                    "CONFIG_MISSING",
                    "E_DRUG_API_URL과 DATA_GO_KR_API_KEY를 .env에 설정하세요.",
                    500,
                ));
            }
            Ok(Self {
                base_url: base_url.to_string(),
                api_key: api_key.to_string(),
                timeout,
            })
        }

        /// 제품명(부분 일치)으로 찾는다 (검색 화면의 즉시 조회용).
        pub async fn search_by_name(
            &self,
            item_name: &str,
            limit: i64,
        ) -> Result<Vec<FetchedDrug>, AppError> {
            Ok(self.fetch_page(1, limit, Some(item_name)).await?.items)
        }

        pub async fn fetch_page(
            &self,
            page_no: i64,
            num_of_rows: i64,
            item_name: Option<&str>,
        ) -> Result<FetchedPage, AppError> {
            let mut params = vec![
                ("serviceKey", self.api_key.clone()),
                ("type", "json".to_string()),
                ("pageNo", page_no.to_string()),
                ("numOfRows", num_of_rows.to_string()),
            ];
            if let Some(name) = item_name {
                params.push(("itemName", name.to_string()));
            }
            let payload = http_get_json(&self.base_url, &params, self.timeout)
                .await
                .map_err(|f| {
                    // 키가 틀리면 XML 오류 본문이 오므로 JSON 파싱 실패도 호출 실패로 본다.
                    AppError::new(
                        "PUBLIC_API_ERROR",
                        format!("e약은요 API 호출 실패: {}", f.short()),
                        502,
                    )
                })?;
            let header = payload.get("header");
            if header
                .and_then(|h| h.get("resultCode"))
                .and_then(|c| c.as_str())
                != Some("00")
            {
                let msg = header
                    .and_then(|h| h.get("resultMsg"))
                    .and_then(|m| m.as_str())
                    .unwrap_or("");
                return Err(AppError::new(
                    "PUBLIC_API_ERROR",
                    format!("e약은요 API 오류: {msg}"),
                    502,
                ));
            }
            let body = payload.get("body");
            let total = body
                .and_then(|b| b.get("totalCount"))
                .and_then(|c| c.as_i64())
                .unwrap_or(0);
            let items = body
                .and_then(|b| b.get("items"))
                .and_then(|i| i.as_array())
                .map(|arr| arr.iter().filter_map(parse_item).collect())
                .unwrap_or_default();
            Ok(FetchedPage {
                total_count: total,
                items,
            })
        }
    }

    /// 식약처 e약은요 API (적재 스크립트용). mock 여부와 상관없이 실제 API를 부른다.
    pub fn make_e_drug_client(settings: &Settings) -> Result<EDrugApiClient, AppError> {
        EDrugApiClient::new(
            &settings.e_drug_api_url,
            &settings.data_go_kr_api_key,
            settings.request_timeout_seconds,
        )
    }
}

pub mod dur {
    //! 식약처 DUR 품목정보 API 클라이언트 (공공데이터포털 15059486, `DURPrdlstInfoService03`).
    //!
    //! e약은요에 없는 약(대부분 전문의약품)을 보강한다.
    //! 병용금기(약 79만 건)는 적재하지 않고 약 상세 화면에서 그 약 하나만 실시간으로 조회한다.

    use regex::Regex;
    use std::sync::LazyLock;

    use super::{FetchedDrug, e_drug, http_get_json};
    use crate::{
        config::Settings,
        errors::AppError,
        schemas::drugs::{ComboTaboo, DrugSection},
    };

    pub const SOURCE: &str = "식약처 DUR";

    /// 일시 오류 시 다시 시도하는 횟수.
    pub const RETRIES: u32 = 4;

    pub const LIST_OP: &str = "getDurPrdlstInfoList03";
    /// 병용금기 (약 상세 화면에서 품목기준코드로 실시간 조회).
    pub const COMBO_TABOO_OP: &str = "getUsjntTabooInfoList03";
    /// 병용금기 조회 최대 페이지 수 (한 페이지 100건).
    pub const COMBO_TABOO_MAX_PAGES: i64 = 10;
    /// 효능군중복 (조합 경고에서 품목기준코드로 실시간 조회).
    pub const EFFICACY_DUP_OP: &str = "getEfcyDplctInfoList03";
    /// 유형별 상세 오퍼레이션 (주의사항 문장을 만든다).
    pub const DETAIL_OPS: &[&str] = &[
        "getPwnmTabooInfoList03",
        "getOdsnAtentInfoList03",
        "getSpcifyAgrdeTabooInfoList03",
        "getCpctyAtentInfoList03",
        "getMdctnPdAtentInfoList03",
        "getEfcyDplctInfoList03",
        "getSeobangjeongPartitnAtentInfoList03",
    ];

    #[derive(Debug, Clone)]
    pub struct DurPage {
        pub total_count: i64,
        pub items: Vec<serde_json::Value>,
    }

    /// 키 뒤에 공백이 붙어 오는 필드(`TYPE_NAME  `)도 있어 공백을 무시하고 찾는다.
    pub fn get(item: &serde_json::Value, key: &str) -> String {
        let Some(obj) = item.as_object() else {
            return String::new();
        };
        for (k, v) in obj {
            if k.trim() == key {
                return match v {
                    serde_json::Value::String(s) => e_drug::clean_text(Some(s)),
                    serde_json::Value::Null => String::new(),
                    other => other.to_string().trim_matches('"').to_string(),
                };
            }
        }
        String::new()
    }

    /// `'에페드린염산염,,40,밀리그램,KP,/카페인,,…'` → 성분 이름들 (순서 유지, 중복 제거).
    pub fn parse_ingredients(material_name: &str) -> Vec<String> {
        let mut names = Vec::new();
        for part in material_name.split('/') {
            let name = part.split(',').next().unwrap_or("").trim();
            if !name.is_empty() && !names.contains(&name.to_string()) {
                names.push(name.to_string());
            }
        }
        names
    }

    static CLASS_NO: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\[[^\]]*\]\s*").expect("정규식 오류"));

    /// `'[222]진해거담제'` → `'진해거담제'`.
    pub fn parse_class_name(class_no: &str) -> Option<String> {
        let name = CLASS_NO.replace(class_no, "").trim().to_string();
        if name.is_empty() { None } else { Some(name) }
    }

    /// 유형별 상세 한 줄 → `'[임부금기] 아미노필린 성분. 동물실험에서 …'`.
    pub fn detail_sentence(row: &serde_json::Value) -> String {
        let type_name = get(row, "TYPE_NAME");
        let ingr = {
            let v = get(row, "INGR_NAME");
            if v.is_empty() {
                get(row, "INGR_KOR_NAME")
            } else {
                v
            }
        };
        let mut parts = vec![format!("[{type_name}]")];
        if !ingr.is_empty() {
            parts.push(format!("{ingr} 성분."));
        }
        let effect = get(row, "EFFECT_NAME");
        if !effect.is_empty() {
            let sers = get(row, "SERS_NAME");
            if sers.is_empty() {
                parts.push(format!(
                    "효능군 '{effect}' — 같은 효능군 약과 함께 먹지 않도록 주의."
                ));
            } else {
                parts.push(format!(
                    "효능군 '{effect}'({sers}) — 같은 효능군 약과 함께 먹지 않도록 주의."
                ));
            }
        }
        let content = get(row, "PROHBT_CONTENT");
        if !content.is_empty() {
            parts.push(content);
        }
        parts.join(" ")
    }

    /// 품목 한 건 + 유형별 상세 문장 → `FetchedDrug` (성분·약효 분류·전문/일반 포함).
    pub fn build_drug(item: &serde_json::Value, details: &[String]) -> FetchedDrug {
        let ingredients = parse_ingredients(&get(item, "MATERIAL_NAME"));
        let class_name = parse_class_name(&get(item, "CLASS_NO"));
        let etc_otc = {
            let v = get(item, "ETC_OTC_CODE");
            if v.is_empty() { None } else { Some(v) }
        };

        let mut sections = Vec::new();
        let mut efficacy = Vec::new();
        if let Some(class) = &class_name {
            efficacy.push(format!("약효 분류: {class}."));
        }
        if let Some(etc) = &etc_otc {
            efficacy.push(format!("{etc}."));
        }
        if !ingredients.is_empty() {
            efficacy.push(format!("성분: {}.", ingredients.join(", ")));
        }
        if !efficacy.is_empty() {
            sections.push(DrugSection {
                section_type: "효능".to_string(),
                body: efficacy.join(" "),
                source: SOURCE.to_string(),
            });
        }

        let mut cautions: Vec<String> = details.to_vec();
        cautions.retain(|c| !c.is_empty());
        let mut seen = std::collections::HashSet::new();
        cautions.retain(|c| seen.insert(c.clone()));
        if cautions.is_empty() {
            let types = get(item, "TYPE_NAME");
            if !types.is_empty() {
                // 상세가 없는 유형(첨가제주의 등).
                cautions.push(format!("DUR 주의 유형: {}.", types.replace(',', ", ")));
            }
        }
        if !cautions.is_empty() {
            sections.push(DrugSection {
                section_type: "주의사항".to_string(),
                body: cautions.join("\n"),
                source: SOURCE.to_string(),
            });
        }

        let storage = [
            get(item, "STORAGE_METHOD")
                .trim_end_matches(',')
                .to_string(),
            get(item, "VALID_TERM"),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
        if !storage.is_empty() {
            sections.push(DrugSection {
                section_type: "보관법".to_string(),
                body: storage,
                source: SOURCE.to_string(),
            });
        }

        let item_code = get(item, "ITEM_SEQ");
        let name = get(item, "ITEM_NAME");
        FetchedDrug {
            item_code: item_code.clone(),
            product_name: if name.is_empty() {
                item_code.clone()
            } else {
                name
            },
            company_name: {
                let c = get(item, "ENTP_NAME");
                if c.is_empty() { None } else { Some(c) }
            },
            image_url: None,
            updated_at: None,
            sections,
            ingredients,
            efficacy_group: class_name,
            etc_otc,
            narcotic_kind: None,
            permit_status: None,
        }
    }

    #[derive(Debug, Clone)]
    pub struct DurApiClient {
        base_url: String,
        api_key: String,
        timeout: f64,
        retries: u32,
    }

    impl DurApiClient {
        pub fn new(
            base_url: &str,
            api_key: &str,
            timeout: f64,
            retries: u32,
        ) -> Result<Self, AppError> {
            if base_url.is_empty() || api_key.is_empty() {
                return Err(AppError::new(
                    "CONFIG_MISSING",
                    "DUR_API_URL과 DUR_API_KEY를 .env에 설정하세요.",
                    500,
                ));
            }
            Ok(Self {
                base_url: base_url.trim_end_matches('/').to_string(),
                api_key: api_key.to_string(),
                timeout,
                retries: retries.max(1),
            })
        }

        pub async fn fetch(
            &self,
            op: &str,
            page_no: i64,
            num_of_rows: i64,
            item_name: Option<&str>,
            item_seq: Option<&str>,
        ) -> Result<DurPage, AppError> {
            let mut params = vec![
                ("serviceKey", self.api_key.clone()),
                ("type", "json".to_string()),
                ("pageNo", page_no.to_string()),
                ("numOfRows", num_of_rows.to_string()),
            ];
            if let Some(name) = item_name {
                params.push(("itemName", name.to_string()));
            }
            if let Some(seq) = item_seq {
                params.push(("itemSeq", seq.to_string()));
            }
            // 공공 API가 가끔 일시적인 오류(5xx)를 내서 잠깐 쉬고 몇 번 다시 시도한다.
            let mut attempt = 0;
            let payload = loop {
                match http_get_json(&format!("{}/{}", self.base_url, op), &params, self.timeout)
                    .await
                {
                    Ok(payload) => break payload,
                    Err(f) => {
                        attempt += 1;
                        if attempt >= self.retries {
                            return Err(AppError::new(
                                "PUBLIC_API_ERROR",
                                format!("DUR API 호출 실패({op}): {}", f.short()),
                                502,
                            ));
                        }
                    }
                }
            };
            let header = payload.get("header");
            if header
                .and_then(|h| h.get("resultCode"))
                .and_then(|c| c.as_str())
                != Some("00")
            {
                let msg = header
                    .and_then(|h| h.get("resultMsg"))
                    .and_then(|m| m.as_str())
                    .unwrap_or("");
                return Err(AppError::new(
                    "PUBLIC_API_ERROR",
                    format!("DUR API 오류({op}): {msg}"),
                    502,
                ));
            }
            let body = payload.get("body");
            let total = body
                .and_then(|b| b.get("totalCount"))
                .and_then(|c| c.as_i64())
                .unwrap_or(0);
            let items = body
                .and_then(|b| b.get("items"))
                .and_then(|i| i.as_array())
                .cloned()
                .unwrap_or_default();
            Ok(DurPage {
                total_count: total,
                items,
            })
        }

        /// 유형별 상세를 모두 받아 품목기준코드 → 주의 문장 목록으로 모은다.
        pub async fn fetch_details(
            &self,
            item_name: Option<&str>,
            rows: i64,
        ) -> Result<std::collections::HashMap<String, Vec<String>>, AppError> {
            let mut details: std::collections::HashMap<String, Vec<String>> =
                std::collections::HashMap::new();
            for op in DETAIL_OPS {
                let mut page = 1;
                loop {
                    let result = self.fetch(op, page, rows, item_name, None).await?;
                    if result.items.is_empty() {
                        break;
                    }
                    for row in &result.items {
                        details
                            .entry(get(row, "ITEM_SEQ"))
                            .or_default()
                            .push(detail_sentence(row));
                    }
                    // Python은 스레드로 7개 유형을 동시에 받는다. 여기는 순서대로 받는다.
                    if page * rows >= result.total_count {
                        break;
                    }
                    page += 1;
                }
            }
            Ok(details)
        }

        /// 품목기준코드 하나의 병용금기 행(상대 약 제품별 한 줄)과 전체 건수.
        /// 건수가 많으면 `COMBO_TABOO_MAX_PAGES` 페이지까지만 받는다.
        pub async fn fetch_combo_taboos(
            &self,
            item_seq: &str,
        ) -> Result<(Vec<serde_json::Value>, i64), AppError> {
            let first = self
                .fetch(COMBO_TABOO_OP, 1, 100, None, Some(item_seq))
                .await?;
            let total = first.total_count;
            let pages = (total.max(0) + 99) / 100;
            let pages = pages.clamp(1, COMBO_TABOO_MAX_PAGES);
            let mut rows = first.items;
            for page in 2..=pages {
                let next = self
                    .fetch(COMBO_TABOO_OP, page, 100, None, Some(item_seq))
                    .await?;
                rows.extend(next.items);
            }
            Ok((rows, total))
        }

        /// 품목기준코드 하나의 성분 이름들. 같은 성분 중복 판정용. 없으면 빈 목록.
        /// 품목번호가 비어 있는 행도 일치로 본다 (Python과 같음).
        pub async fn fetch_ingredients(&self, item_seq: &str) -> Result<Vec<String>, AppError> {
            let page = self.fetch(LIST_OP, 1, 5, None, Some(item_seq)).await?;
            for item in &page.items {
                let seq = get(item, "ITEM_SEQ");
                if seq.is_empty() || seq == item_seq {
                    return Ok(parse_ingredients(&get(item, "MATERIAL_NAME")));
                }
            }
            Ok(Vec::new())
        }

        /// 품목기준코드 하나의 전문/일반 구분 ('전문의약품'·'일반의약품'). 없으면 빈 글.
        pub async fn fetch_etc_otc(&self, item_seq: &str) -> Result<String, AppError> {
            let page = self.fetch(LIST_OP, 1, 5, None, Some(item_seq)).await?;
            for item in &page.items {
                let seq = get(item, "ITEM_SEQ");
                if seq.is_empty() || seq == item_seq {
                    return Ok(get(item, "ETC_OTC_CODE"));
                }
            }
            Ok(String::new())
        }

        /// 품목기준코드 하나의 DUR 효능군 이름들. 효능군중복 대상이 아니면 빈 목록.
        pub async fn fetch_efficacy_groups(&self, item_seq: &str) -> Result<Vec<String>, AppError> {
            let page = self
                .fetch(EFFICACY_DUP_OP, 1, 100, None, Some(item_seq))
                .await?;
            let mut groups = Vec::new();
            for row in &page.items {
                let g = get(row, "EFFECT_NAME");
                if !g.is_empty() && !groups.contains(&g) {
                    groups.push(g);
                }
            }
            Ok(groups)
        }

        /// 제품명으로 품목 목록만 받는다 (유형별 상세 없이, 빠름).
        pub async fn search_list(
            &self,
            item_name: &str,
            limit: i64,
        ) -> Result<Vec<FetchedDrug>, AppError> {
            Ok(self
                .fetch(LIST_OP, 1, limit, Some(item_name), None)
                .await?
                .items
                .iter()
                .map(|i| build_drug(i, &[]))
                .collect())
        }

        /// 제품명(부분 일치)으로 품목과 상세를 받아 온다 (검색 화면의 즉시 조회용).
        pub async fn search_by_name(
            &self,
            item_name: &str,
            limit: i64,
        ) -> Result<Vec<FetchedDrug>, AppError> {
            let result = self.fetch(LIST_OP, 1, limit, Some(item_name), None).await?;
            if result.items.is_empty() {
                return Ok(Vec::new());
            }
            let details = self.fetch_details(Some(item_name), 100).await?;
            Ok(result
                .items
                .iter()
                .map(|i| {
                    let seq = get(i, "ITEM_SEQ");
                    let owned = details.get(&seq).cloned().unwrap_or_default();
                    build_drug(i, &owned)
                })
                .collect())
        }
    }

    /// 스트리밍 검색용: `search_by_name`이 목록만 받는 클라이언트.
    pub struct DurQuickSearch<'a> {
        client: &'a DurApiClient,
    }

    impl<'a> DurQuickSearch<'a> {
        pub fn new(client: &'a DurApiClient) -> Self {
            Self { client }
        }

        pub async fn search_by_name(
            &self,
            item_name: &str,
            limit: i64,
        ) -> Result<Vec<FetchedDrug>, AppError> {
            self.client.search_list(item_name, limit).await
        }
    }

    /// 병용금기 행을 상대 성분·금기 사유별로 묶는다.
    /// API는 상대 '제품'마다 한 줄이라 같은 성분이 수십 줄 반복된다.
    pub fn group_combo_taboos(rows: &[serde_json::Value]) -> Vec<ComboTaboo> {
        let mut groups: Vec<ComboTaboo> = Vec::new();
        for row in rows {
            let ingr = get(row, "MIXTURE_INGR_KOR_NAME");
            if ingr.is_empty() {
                continue;
            }
            let reason = get(row, "PROHBT_CONTENT");
            let ingredient_en = {
                let v = get(row, "MIXTURE_INGR_ENG_NAME");
                if v.is_empty() { None } else { Some(v) }
            };
            let product = get(row, "MIXTURE_ITEM_NAME");
            match groups
                .iter_mut()
                .find(|g| g.ingredient == ingr && g.reason == reason)
            {
                Some(g) => {
                    if !product.is_empty() && !g.products.contains(&product) {
                        g.products.push(product);
                    }
                }
                None => groups.push(ComboTaboo {
                    ingredient: ingr,
                    ingredient_en,
                    reason,
                    products: if product.is_empty() {
                        Vec::new()
                    } else {
                        vec![product]
                    },
                }),
            }
        }
        groups.sort_by(|a, b| a.ingredient.cmp(&b.ingredient));
        groups
    }

    /// 식약처 DUR 품목정보 API (적재 스크립트·제품명 즉시 조회용).
    pub fn make_dur_client(settings: &Settings) -> Result<DurApiClient, AppError> {
        DurApiClient::new(
            &settings.dur_api_url,
            &settings.dur_api_key,
            settings.request_timeout_seconds,
            RETRIES,
        )
    }
}

pub mod pill_id {
    //! 식약처 의약품 낱알식별 정보 API 클라이언트 (공공데이터포털, `MdcinGrnIdntfcInfoService03`).
    //!
    //! 각인·모양·색으로 거르는 요청변수가 없어 전체를 페이지로 받아 DB에 넣는다.
    //! 한 번에 500건 → 전체 52번, 1~2분.

    use super::{HttpFail, e_drug, http_get_json};
    use crate::{config::Settings, errors::AppError, schemas::pill::PillIdentity};

    pub const LIST_OP: &str = "getMdcinGrnIdntfcInfoList03";
    /// 한 페이지 최대 건수 (500건까지 받아짐).
    pub const MAX_ROWS: i64 = 500;
    /// 일시 오류 때 다시 시도하는 횟수.
    const RETRIES: u32 = 3;

    fn text(item: &serde_json::Value, key: &str) -> String {
        match item.get(key) {
            None | Some(serde_json::Value::Null) => String::new(),
            Some(serde_json::Value::String(s)) => e_drug::clean_text(Some(s)).trim().to_string(),
            Some(other) => other.to_string().trim_matches('"').to_string(),
        }
    }

    /// API 응답 한 건 → `PillIdentity`. 품목일련번호가 없으면 `None`.
    pub fn to_identity(item: &serde_json::Value) -> Option<PillIdentity> {
        let item_seq = text(item, "ITEM_SEQ");
        if item_seq.is_empty() {
            return None;
        }
        Some(PillIdentity {
            item_seq,
            item_name: text(item, "ITEM_NAME"),
            entp_name: text(item, "ENTP_NAME"),
            print_front: text(item, "PRINT_FRONT"),
            print_back: text(item, "PRINT_BACK"),
            drug_shape: text(item, "DRUG_SHAPE"),
            color_front: text(item, "COLOR_CLASS1"),
            color_back: text(item, "COLOR_CLASS2"),
            line_front: text(item, "LINE_FRONT"),
            line_back: text(item, "LINE_BACK"),
            form_name: text(item, "FORM_CODE_NAME"),
            chart: text(item, "CHART"),
            image_url: text(item, "ITEM_IMAGE"),
            etc_otc: text(item, "ETC_OTC_NAME"),
            class_name: text(item, "CLASS_NAME"),
            change_date: text(item, "CHANGE_DATE"),
        })
    }

    pub struct PillIdApiClient {
        url: String,
        api_key: String,
        timeout: f64,
    }

    impl PillIdApiClient {
        pub fn new(base_url: &str, api_key: &str, timeout: f64) -> Self {
            Self {
                url: format!("{}/{LIST_OP}", base_url.trim_end_matches('/')),
                api_key: api_key.to_string(),
                timeout,
            }
        }

        /// `page`번째 페이지(1부터)를 받는다. (전체 건수, 이 페이지의 약)을 돌려준다.
        pub async fn fetch_page(
            &self,
            page: i64,
            rows: i64,
        ) -> Result<(i64, Vec<PillIdentity>), AppError> {
            let params = vec![
                ("serviceKey", self.api_key.clone()),
                ("type", "json".to_string()),
                ("pageNo", page.to_string()),
                ("numOfRows", rows.min(MAX_ROWS).to_string()),
            ];
            let mut last: Option<HttpFail> = None;
            for _ in 0..RETRIES {
                match http_get_json(&self.url, &params, self.timeout).await {
                    Ok(payload) => {
                        let body = payload.get("body");
                        let total = body
                            .and_then(|b| b.get("totalCount"))
                            .and_then(|c| c.as_i64())
                            .unwrap_or(0);
                        let items = body
                            .and_then(|b| b.get("items"))
                            .and_then(|i| i.as_array())
                            .map(|arr| arr.iter().filter_map(to_identity).collect())
                            .unwrap_or_default();
                        return Ok((total, items));
                    }
                    Err(f) => {
                        last = Some(f);
                    }
                }
            }
            // 주소에 키가 들어 있어 원래 오류를 잇지 않고 상태·종류만 남긴다.
            match last {
                Some(f) if f.status.is_some() => Err(AppError::new(
                    "PILL_ID_API_ERROR",
                    format!("낱알식별 API가 오류를 돌려줬습니다 ({}).", f.short()),
                    502,
                )),
                Some(f) => Err(AppError::new(
                    "PILL_ID_API_ERROR",
                    format!("낱알식별 API에 연결할 수 없습니다 ({}).", f.kind),
                    502,
                )),
                None => Err(AppError::internal()),
            }
        }
    }

    /// 낱알식별 정보 mock (실제 약이 아닌 예시 4개).
    /// `services::mock_data`에는 알약 예시가 없어 여기 둔다 (보고 참조).
    pub struct MockPillIdClient;

    impl MockPillIdClient {
        /// 예시 알약 4개를 한 페이지로 준다.
        pub fn fetch_page(page: i64, _rows: i64) -> (i64, Vec<PillIdentity>) {
            let pills = vec![
                PillIdentity {
                    item_seq: "900000001".to_string(),
                    item_name: "해열진통정 500mg (예시)".to_string(),
                    entp_name: "예시제약".to_string(),
                    print_front: "EX".to_string(),
                    print_back: "500".to_string(),
                    drug_shape: "장방형".to_string(),
                    color_front: "하양".to_string(),
                    color_back: String::new(),
                    line_front: "-".to_string(),
                    line_back: String::new(),
                    form_name: "필름코팅정".to_string(),
                    chart: "흰색의 장방형 필름코팅정".to_string(),
                    image_url: String::new(),
                    etc_otc: String::new(),
                    class_name: String::new(),
                    change_date: String::new(),
                },
                PillIdentity {
                    item_seq: "900000002".to_string(),
                    item_name: "소화캡슐 (예시)".to_string(),
                    entp_name: "예시제약".to_string(),
                    print_front: "SOHWA".to_string(),
                    print_back: String::new(),
                    drug_shape: "장방형".to_string(),
                    color_front: "노랑".to_string(),
                    color_back: "하양".to_string(),
                    line_front: String::new(),
                    line_back: String::new(),
                    form_name: "경질캡슐".to_string(),
                    chart: "상부 노랑, 하부 하양의 경질캡슐".to_string(),
                    image_url: String::new(),
                    etc_otc: String::new(),
                    class_name: String::new(),
                    change_date: String::new(),
                },
                PillIdentity {
                    item_seq: "900000003".to_string(),
                    item_name: "비타민연질캡슐 (예시)".to_string(),
                    entp_name: "예시제약".to_string(),
                    print_front: "VT".to_string(),
                    print_back: String::new(),
                    drug_shape: "타원형".to_string(),
                    color_front: "주황".to_string(),
                    color_back: String::new(),
                    line_front: String::new(),
                    line_back: String::new(),
                    form_name: "연질캡슐".to_string(),
                    chart: "주황색의 타원형 연질캡슐".to_string(),
                    image_url: String::new(),
                    etc_otc: String::new(),
                    class_name: String::new(),
                    change_date: String::new(),
                },
                PillIdentity {
                    item_seq: "900000004".to_string(),
                    item_name: "무각인정 (예시)".to_string(),
                    entp_name: "예시제약".to_string(),
                    print_front: String::new(),
                    print_back: String::new(),
                    drug_shape: "원형".to_string(),
                    color_front: "하양".to_string(),
                    color_back: String::new(),
                    line_front: String::new(),
                    line_back: String::new(),
                    form_name: "나정".to_string(),
                    chart: "흰색의 원형 정제".to_string(),
                    image_url: String::new(),
                    etc_otc: String::new(),
                    class_name: String::new(),
                    change_date: String::new(),
                },
            ];
            (
                pills.len() as i64,
                if page == 1 { pills } else { Vec::new() },
            )
        }
    }

    /// 낱알식별 클라이언트. mock(예시 알약) 또는 실제 API.
    pub enum PillIdClient {
        Mock,
        Live(PillIdApiClient),
    }

    impl PillIdClient {
        /// `page`번째 페이지를 받는다. (전체 건수, 이 페이지의 약).
        pub async fn fetch_page(
            &self,
            page: i64,
            rows: i64,
        ) -> Result<(i64, Vec<PillIdentity>), AppError> {
            match self {
                Self::Mock => Ok(MockPillIdClient::fetch_page(page, rows)),
                Self::Live(client) => client.fetch_page(page, rows).await,
            }
        }

        pub fn is_mock(&self) -> bool {
            matches!(self, Self::Mock)
        }
    }

    /// 식약처 낱알식별 정보: 약 데이터가 mock이거나 키가 없으면 예시 알약.
    pub fn make_pill_id_client(settings: &Settings) -> PillIdClient {
        if settings.is_mock("drug_db") || settings.pill_id_api_key.is_empty() {
            PillIdClient::Mock
        } else {
            PillIdClient::Live(PillIdApiClient::new(
                &settings.pill_id_api_url,
                &settings.pill_id_api_key,
                settings.drug_label_timeout_seconds,
            ))
        }
    }
}

pub mod animal {
    //! 동물용 약: 농림축산검역본부 동물의약품 허가 현황.
    //!
    //! - odcloud API 실시간 조회 (`AnimalApiClient`).
    //! - CSV 적재 (`parse_csv_text`, cp949·UTF-8 모두 읽기). 적응증·용법 정보는 없으므로
    //!   '허가정보' 항목 하나만 둔다.

    use chrono::NaiveDate;
    use std::collections::HashMap;

    use super::{FetchedDrug, http_get_json};
    use crate::{config::Settings, errors::AppError, schemas::drugs::DrugSection};

    pub const SOURCE: &str = "농림축산검역본부 동물용의약품 허가";

    /// 약으로 보는 용도 (동물용의료기기는 뺀다).
    pub const DRUG_USES: &[(&str, &str)] = &[("동물용의약품", "P"), ("동물용의약외품", "Q")];
    /// 업종 → 품목 코드에 쓰는 한 글자.
    pub const BUSINESS_CODES: &[(&str, &str)] =
        &[("제조", "M"), ("수입", "I"), ("위탁제조판매", "C")];
    /// 허가 상태. 실제 취소 여부 자료는 없어서 '최신 허가 목록에 있는지'만 적는다.
    pub const LISTED: &str = "2023 허가 목록에 있음";
    pub const UNLISTED: &str = "2023 허가 목록에 없음";

    /// 기본 자료: 3037261의 가장 최근 분기 (2019-09-30).
    pub const DEFAULT_PATH: &str = "3037261/v1/uddi:1d12f4d3-4b40-4ccf-88e0-e8d496fd5be4";
    /// 최신 자료 번호. 이 자료가 아니면 허가 취소된 약이 섞여 있을 수 있다.
    pub const LATEST_DATASET: &str = "15112723";
    const ANIMAL_RETRIES: u32 = 3;

    pub struct AnimalApiClient {
        url: String,
        api_key: String,
        timeout: f64,
    }

    impl AnimalApiClient {
        pub fn new(base_url: &str, path: &str, api_key: &str, timeout: f64) -> Self {
            let path = if path.is_empty() { DEFAULT_PATH } else { path };
            Self {
                url: format!(
                    "{}/{}",
                    base_url.trim_end_matches('/'),
                    path.trim_matches('/')
                ),
                api_key: api_key.to_string(),
                timeout,
            }
        }

        /// 최신 허가 현황 자료를 쓰는지 (아니면 DB에 이미 있는 약만 갱신해야 함).
        pub fn is_latest(&self) -> bool {
            self.url.split('/').any(|seg| seg == LATEST_DATASET)
        }

        /// 한 페이지를 받는다. (행 목록, 조건에 맞는 전체 건수).
        pub async fn fetch(
            &self,
            page: i64,
            per_page: i64,
            item_name: Option<&str>,
        ) -> Result<(Vec<HashMap<String, String>>, i64), AppError> {
            let mut params = vec![
                ("page", page.to_string()),
                ("perPage", per_page.to_string()),
                ("returnType", "JSON".to_string()),
                ("serviceKey", self.api_key.clone()),
            ];
            if let Some(name) = item_name {
                params.push(("cond[품목명::LIKE]", name.to_string()));
            }
            let mut attempt = 0;
            let payload = loop {
                match http_get_json(&self.url, &params, self.timeout).await {
                    Ok(payload) => break payload,
                    Err(f) => {
                        attempt += 1;
                        if attempt > ANIMAL_RETRIES {
                            // 요청 주소에 키가 들어가므로 원래 오류를 잇지 않는다.
                            return Err(AppError::new(
                                "PUBLIC_API_ERROR",
                                format!("동물용 약 API 호출 실패: {}", f.short()),
                                502,
                            ));
                        }
                    }
                }
            };
            let rows = payload
                .get("data")
                .and_then(|d| d.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|r| {
                            r.as_object()
                                .map(|obj| {
                                    obj.iter()
                                        .map(|(k, v)| {
                                            (
                                                k.trim().to_string(),
                                                match v {
                                                    serde_json::Value::String(s) => {
                                                        s.trim().to_string()
                                                    }
                                                    serde_json::Value::Null => String::new(),
                                                    other => other.to_string(),
                                                },
                                            )
                                        })
                                        .collect()
                                })
                                .unwrap_or_default()
                        })
                        .collect()
                })
                .unwrap_or_default();
            let total = payload
                .get("matchCount")
                .and_then(|c| c.as_i64())
                .unwrap_or(0);
            Ok((rows, total))
        }

        /// 제품명에 검색어가 들어간 약 (의료기기 제외).
        pub async fn search_by_name(
            &self,
            item_name: &str,
            limit: i64,
        ) -> Result<Vec<FetchedDrug>, AppError> {
            let (rows, _) = self.fetch(1, limit, Some(item_name)).await?;
            Ok(rows.iter().filter_map(parse_row).collect())
        }
    }

    fn lookup<'a>(row: &'a HashMap<String, String>, key: &str) -> &'a str {
        row.get(key).map(String::as_str).unwrap_or("")
    }

    /// DB에서 약을 구분하는 코드. 허가번호는 업종·용도마다 따로 매겨져서 셋을 합친다.
    /// 예: `AN-P-I-002-003`.
    pub fn item_code(row: &HashMap<String, String>) -> Option<String> {
        let use_code = DRUG_USES.iter().find(|(u, _)| *u == lookup(row, "용도"))?.1;
        let biz = BUSINESS_CODES
            .iter()
            .find(|(b, _)| *b == lookup(row, "업종"))
            .map(|(_, c)| *c)
            .unwrap_or("X");
        Some(format!("AN-{use_code}-{biz}-{}", lookup(row, "허가번호")))
    }

    /// `'아목시실린+클라불란산'` + `'Amoxicillin+Clavulanic acid'` → `['아목시실린(Amoxicillin)', …]`.
    pub fn parse_ingredients(korean: &str, english: &str) -> Vec<String> {
        let ko: Vec<&str> = korean
            .split('+')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let en: Vec<&str> = english
            .split('+')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if ko.len() == en.len() {
            ko.into_iter()
                .zip(en)
                .map(|(k, e)| {
                    if k == e {
                        k.to_string()
                    } else {
                        format!("{k}({e})")
                    }
                })
                .collect()
        } else if !ko.is_empty() {
            ko.into_iter().map(str::to_string).collect()
        } else {
            en.into_iter().map(str::to_string).collect()
        }
    }

    fn parse_day(value: &str) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(value.get(..10.min(value.len()))?, "%Y-%m-%d").ok()
    }

    /// 한 행 → `FetchedDrug`. 약이 아니거나(의료기기) 품목명이 없으면 `None`.
    pub fn parse_row(row: &HashMap<String, String>) -> Option<FetchedDrug> {
        if !DRUG_USES.iter().any(|(u, _)| *u == lookup(row, "용도")) {
            return None;
        }
        if lookup(row, "품목명").is_empty() || lookup(row, "허가번호").is_empty() {
            return None;
        }
        let ingredients =
            parse_ingredients(lookup(row, "성분명(국문)"), lookup(row, "성분명(영문)"));
        let mut parts = vec![format!("구분: {}", lookup(row, "용도"))];
        if !ingredients.is_empty() {
            parts.push(format!("성분: {}", ingredients.join(", ")));
        }
        if !lookup(row, "업종").is_empty() {
            parts.push(format!("업종: {}", lookup(row, "업종")));
        }
        parts.push(format!("허가번호: {}", lookup(row, "허가번호")));
        if !lookup(row, "허가일").is_empty() {
            parts.push(format!("허가일: {}", lookup(row, "허가일")));
        }
        if !lookup(row, "업체명").is_empty() {
            parts.push(format!("업체: {}", lookup(row, "업체명")));
        }
        let body = parts.join(". ") + ".";
        Some(FetchedDrug {
            item_code: item_code(row)?,
            product_name: lookup(row, "품목명").to_string(),
            company_name: {
                let c = lookup(row, "업체명");
                if c.is_empty() {
                    None
                } else {
                    Some(c.to_string())
                }
            },
            image_url: None,
            updated_at: parse_day(lookup(row, "허가일")),
            sections: vec![DrugSection {
                section_type: "허가정보".to_string(),
                body,
                source: SOURCE.to_string(),
            }],
            ingredients,
            etc_otc: Some(lookup(row, "용도").to_string()),
            efficacy_group: None,
            narcotic_kind: None,
            permit_status: None,
        })
    }

    /// CSV 글 → 약 목록. 같은 코드가 두 번 나오면 앞의 것을 쓴다.
    pub fn parse_csv_text(content: &str, permit_status: Option<&str>) -> Vec<FetchedDrug> {
        let mut lines = content.lines();
        let header = match lines.next() {
            Some(h) => h,
            None => return Vec::new(),
        };
        let cols: Vec<String> = split_csv_line(header);
        let mut seen = std::collections::HashSet::new();
        let mut drugs = Vec::new();
        for line in lines {
            if line.trim().is_empty() {
                continue;
            }
            let cells = split_csv_line(line);
            let row: HashMap<String, String> = cols
                .iter()
                .zip(cells.iter())
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                .collect();
            if let Some(mut d) = parse_row(&row)
                && seen.insert(d.item_code.clone())
            {
                d.permit_status = permit_status.map(str::to_string);
                drugs.push(d);
            }
        }
        drugs
    }

    /// 따옴표로 묶은 칸까지 읽는 작은 CSV 한 줄 나누기.
    fn split_csv_line(line: &str) -> Vec<String> {
        let mut cells = Vec::new();
        let mut cur = String::new();
        let mut quoted = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if quoted {
                if c == '"' {
                    if chars.peek() == Some(&'"') {
                        cur.push('"');
                        chars.next();
                    } else {
                        quoted = false;
                    }
                } else {
                    cur.push(c);
                }
            } else if c == '"' {
                quoted = true;
            } else if c == ',' {
                cells.push(std::mem::take(&mut cur));
            } else {
                cur.push(c);
            }
        }
        cells.push(cur);
        cells
    }

    /// 농림축산검역본부 동물의약품 허가 현황 API (제품명 실시간 조회용).
    pub fn make_animal_client(settings: &Settings) -> AnimalApiClient {
        AnimalApiClient::new(
            &settings.animal_api_url,
            &settings.animal_api_path,
            &settings.animal_api_key,
            settings.request_timeout_seconds,
        )
    }
}

/// 건강기능식품(F04, 화면 탭은 뺌)만 쓰는 예시 데이터.
/// 실제 공공 API는 약마다 따로 연결했다 (e약은요·DUR·허가정보·검역본부).
pub fn make_public_data(_settings: &Settings) -> crate::services::mock_clients::MockDrugCatalog {
    crate::services::mock_clients::MockDrugCatalog::new()
}

//! 환경 설정. 모든 설정값은 `.env`(또는 환경 변수)에서 읽는다. 코드에 기본 접속 정보를 두지 않는다.
//!
//! Python `core/config.py`의 Rust 대응이다. 변수 이름·기본값·별칭(`USE_MOCK_LLM` 등)은
//! `backend-rs/parity/env.md` 동결본과 같게 유지한다.
//! Python처럼 값이 올바르지 않으면 기본값으로 넘어가지 않고 종료한다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 부분별 mock 전환이 있는 부분 (`MOCK_<이름>`).
pub const MOCK_PARTS: [&str; 7] = [
    "llm",
    "embedding",
    "drug_db",
    "web",
    "ocr",
    "pharmacy",
    "vision",
];

/// 전체 성공 응답에 들어가는 안내 문구 (Python `schemas/common.py` DISCLAIMER와 동일).
pub const DISCLAIMER: &str = "이 정보는 의학적 조언이 아닌 일반 정보 제공 목적입니다. \
    약의 복용·중단·변경은 반드시 의사 또는 약사와 상담하세요.";

#[derive(Debug, Clone)]
pub struct Settings {
    /// DB 접속 문자열 (필수). `postgresql+psycopg://` 형식은 sqlx가 못 받으므로
    /// `+psycopg`를 떼고 읽는다 (연결 동작은 바꾸지 않음).
    pub database_url: String,
    /// DB 풀 최대 연결. Python pool 5 + overflow 10 = 15와 같게 기본 15.
    /// `DB_MAX_CONNECTIONS`으로 바꾼다.
    pub db_max_connections: u32,
    pub chat_max_tokens: u32,
    /// 답 쓰기 temperature. 운영 기본값 0.2 (Python 답쓰기 고정값과 같음).
    /// `U_FILL_ANSWER_TEMPERATURE`로만 바꾼다.
    pub answer_temperature: f64,
    pub mock_llm: bool,
    /// 임베딩. 따로 정하지 않았으면(`None`) `MOCK_LLM`을 따른다.
    pub mock_embedding: Option<bool>,
    pub mock_drug_db: bool,
    pub mock_web: bool,
    pub mock_ocr: bool,
    pub mock_vision: bool,
    pub mock_pharmacy: bool,
    /// 테스트 전용 고정 시각 (`YYYY-MM-DDTHH:MM`, KST 기준). 있으면 약국·병원
    /// 영업 판정이 실제 시각 대신 이 시각을 쓴다. 없으면 지금 시각을 쓴다 (운영).
    pub mock_now: Option<String>,

    pub ocr_base_url: String,
    pub ocr_model: String,
    pub ocr_timeout_seconds: f64,
    pub vision_base_url: String,
    pub vision_model: String,
    pub vision_timeout_seconds: f64,
    pub llm_base_url: String,
    /// 사진 동시 처리 시작 상한. `PHOTO_INITIAL_CONCURRENT`, 비우면 코어 수로 계산한다.
    pub photo_initial_concurrent: Option<usize>,
    /// 사진 적응 하한. `PHOTO_MIN_CONCURRENT`, 기본 1.
    pub photo_min_concurrent: usize,
    /// 사진 적응 상한. `PHOTO_MAX_CONCURRENT`, 기본 8.
    pub photo_max_concurrent: usize,
    /// 거짓이면 시작 상한에 고정 (킬 스위치). `PHOTO_ADAPTIVE`, 기본 true.
    pub photo_adaptive: bool,
    /// 사진 대기 상한 (실행+대기 합 기준). `PHOTO_QUEUE_MAX`, 기본 32.
    pub photo_queue_max: usize,
    /// 사진 자리 기다림 한도(초). `PHOTO_QUEUE_TIMEOUT_SECONDS`, 기본 60.
    pub photo_queue_timeout_seconds: u64,

    pub use_mock_db: bool,
    pub embedding_dim: u32,

    pub web_search_provider: String,
    pub naver_api_url: String,
    pub naver_api_key_id: String,
    pub naver_api_key: String,
    pub wiki_api_url: String,
    pub wiki_user_agent: String,
    pub web_search_max_results: u32,
    pub searxng_url: String,
    pub searxng_timeout_seconds: f64,

    pub data_go_kr_api_key: String,
    pub e_drug_api_url: String,
    pub drug_permit_api_url: String,
    pub dur_api_url: String,
    pub dur_api_key: String,
    pub dur_ingredient_api_url: String,
    pub pill_id_api_url: String,
    pub pill_id_api_key: String,
    pub animal_api_url: String,
    pub animal_api_path: String,
    pub animal_api_key: String,

    pub pharmacy_api_key: String,
    pub pharmacy_api_url: String,
    pub pharmacy_timeout_seconds: f64,
    pub hospital_api_key: String,
    pub hospital_api_url: String,

    pub jwt_secret_key: String,
    pub jwt_expire_minutes: u64,
    pub jwt_absolute_lifetime_hours: u64,

    pub request_timeout_seconds: f64,
    pub drug_label_timeout_seconds: f64,
    pub log_level: String,
    pub enable_plant: bool,
    /// 신뢰하는 프록시 (콤마 구분 IP·CIDR). 여기 들어간 프록시 뒤에서 온
    /// 요청만 `X-Forwarded-For` 첫 값을 클라이언트 IP로 쓴다.
    /// 비어 있으면 TCP 연결 주소를 그대로 쓴다.
    pub trusted_proxies: Vec<String>,
    /// API 문서(`/docs`·`/openapi.json`) 노출 여부. 기본값은 꺼짐(운영).
    pub enable_docs: bool,
}

/// 설정 읽기 실패. Python의 `ValidationError` 종료와 같은 취지다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// 필수값이 비어 있다.
    Missing {
        names: Vec<String>,
        no_dotenv_file: bool,
    },
    /// 값이 형식에 맞지 않는다. 조용히 기본값으로 넘기지 않고 종료한다.
    Invalid { name: &'static str, value: String },
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing {
                names,
                no_dotenv_file,
            } => {
                write!(f, "필수 설정이 비어 있습니다: {}", names.join(", "))?;
                if *no_dotenv_file {
                    write!(
                        f,
                        ". backend/.env 파일이 없습니다. \
                         backend/.env.example을 복사해 backend/.env로 만들고 값을 채우세요"
                    )?;
                }
                Ok(())
            }
            Self::Invalid { name, value } => {
                write!(f, "{name} 값이 올바르지 않습니다: {value:?} (종료합니다)")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// 빈 문자열은 없는 것으로 본다 (`MOCK_LLM=`처럼 비워 두면 기본값을 쓴다).
fn get(vars: &HashMap<String, String>, names: &[&str]) -> Option<String> {
    names
        .iter()
        .filter_map(|n| vars.get(*n))
        .find(|v| !v.is_empty())
        .cloned()
}

fn parse_bool_flag(value: &str) -> Option<bool> {
    match value.to_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// bool 값. 적혀 있으면 반드시 참·거짓 중 하나여야 한다 (Python 검증과 동일).
fn parse_bool(
    vars: &HashMap<String, String>,
    names: &[&str],
    name: &'static str,
    default: bool,
) -> Result<bool, ConfigError> {
    match get(vars, names) {
        None => Ok(default),
        Some(v) => parse_bool_flag(&v).ok_or(ConfigError::Invalid { name, value: v }),
    }
}

/// 숫자 값 (없을 수 있음). 비워 두면 `None`, 적혀 있으면 반드시 형식에 맞아야 한다.
fn parse_opt_num<T: std::str::FromStr>(
    vars: &HashMap<String, String>,
    names: &[&str],
    name: &'static str,
) -> Result<Option<T>, ConfigError> {
    match get(vars, names) {
        None => Ok(None),
        Some(v) => v
            .parse()
            .map(Some)
            .map_err(|_| ConfigError::Invalid { name, value: v }),
    }
}

/// 숫자 값. 적혀 있으면 반드시 형식에 맞아야 한다.
fn parse_num<T: std::str::FromStr>(
    vars: &HashMap<String, String>,
    names: &[&str],
    name: &'static str,
    default: T,
) -> Result<T, ConfigError> {
    match get(vars, names) {
        None => Ok(default),
        Some(v) => v
            .parse()
            .map_err(|_| ConfigError::Invalid { name, value: v }),
    }
}

fn parse_string(vars: &HashMap<String, String>, names: &[&str], default: &str) -> String {
    get(vars, names).unwrap_or_else(|| default.to_string())
}

/// 읽을 `.env` 파일. `backend-rs/`에서 실행해도 같은 파일을 쓴다.
/// 저장소 루트에서 실행하면 `backend/.env`, `backend-rs/`에서 실행하면 `../backend/.env`다.
/// `dir`은 실행 디렉터리다 (테스트에서 고정하려고 인자로 받는다).
/// `..`는 어휘적으로 정리해서 같은 파일을 같은 경로로 가리킨다.
pub fn find_dotenv_in(dir: &Path) -> Option<PathBuf> {
    [".env", "backend/.env", "../backend/.env"]
        .iter()
        .map(|c| normalize(&dir.join(c)))
        .find(|p| p.is_file())
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        if comp == std::path::Component::ParentDir {
            out.pop();
        } else {
            out.push(comp.as_os_str());
        }
    }
    out
}

/// 실행 디렉터리 기준 `.env` 찾기.
pub fn find_dotenv() -> Option<PathBuf> {
    std::env::current_dir()
        .ok()
        .and_then(|d| find_dotenv_in(&d))
}

impl Settings {
    /// 실제 환경에서 읽는다. `.env` 파일이 있으면 먼저 올린다.
    pub fn from_env() -> Result<Self, ConfigError> {
        let found = find_dotenv();
        if let Some(path) = &found {
            let _ = dotenvy::from_path(path);
        }
        let vars: HashMap<String, String> = std::env::vars().collect();
        Self::from_map(&vars, found.is_none())
    }

    /// 지정한 `.env` 파일에서 읽는다 (테스트용).
    pub fn from_dotenv(path: &Path) -> Result<Self, ConfigError> {
        let vars = dotenvy::from_path_iter(path)
            .map(|iter| {
                iter.filter_map(|r| r.ok())
                    .map(|kv| (kv.0, kv.1))
                    .collect::<HashMap<String, String>>()
            })
            .unwrap_or_default();
        Self::from_map(&vars, false)
    }

    /// 주어진 변수 집합에서 읽는다 (테스트용).
    pub fn from_map(
        vars: &HashMap<String, String>,
        no_dotenv_file: bool,
    ) -> Result<Self, ConfigError> {
        let mut missing: Vec<String> = Vec::new();
        let mut required = |names: &[&str], primary: &str| -> String {
            match get(vars, names) {
                Some(v) => v,
                None => {
                    missing.push(primary.to_string());
                    String::new()
                }
            }
        };

        let database_url = required(&["DATABASE_URL"], "DATABASE_URL");
        let llm_base_url = required(&["LLM_BASE_URL"], "LLM_BASE_URL");
        let jwt_secret_key = required(&["JWT_SECRET_KEY"], "JWT_SECRET_KEY");
        let embedding_dim_s = required(&["EMBEDDING_DIM"], "EMBEDDING_DIM");
        let request_timeout_s = required(&["REQUEST_TIMEOUT_SECONDS"], "REQUEST_TIMEOUT_SECONDS");

        if !missing.is_empty() {
            return Err(ConfigError::Missing {
                names: missing,
                no_dotenv_file,
            });
        }
        // sqlx는 `postgresql+psycopg://` 형식을 못 받으므로 드라이버 접미사를 뗀다.
        let database_url = database_url
            .strip_prefix("postgresql+psycopg://")
            .map(|rest| format!("postgresql://{rest}"))
            .unwrap_or(database_url);

        let parse_required_num = |s: &str, name: &'static str| -> Result<f64, ConfigError> {
            s.parse().map_err(|_| ConfigError::Invalid {
                name,
                value: s.to_string(),
            })
        };
        let embedding_dim: u32 = embedding_dim_s.parse().map_err(|_| ConfigError::Invalid {
            name: "EMBEDDING_DIM",
            value: embedding_dim_s.clone(),
        })?;
        if embedding_dim == 0 {
            return Err(ConfigError::Invalid {
                name: "EMBEDDING_DIM",
                value: embedding_dim_s,
            });
        }
        let request_timeout_seconds: f64 =
            parse_required_num(&request_timeout_s, "REQUEST_TIMEOUT_SECONDS")?;

        let web_search_provider =
            parse_string(vars, &["WEB_SEARCH_PROVIDER"], "wikipedia").to_lowercase();
        if web_search_provider != "naver"
            && web_search_provider != "wikipedia"
            && web_search_provider != "searxng"
        {
            return Err(ConfigError::Invalid {
                name: "WEB_SEARCH_PROVIDER",
                value: web_search_provider,
            });
        }

        let mock_embedding = match get(vars, &["MOCK_EMBEDDING"]) {
            None => None,
            Some(v) => Some(parse_bool_flag(&v).ok_or(ConfigError::Invalid {
                name: "MOCK_EMBEDDING",
                value: v,
            })?),
        };

        Ok(Self {
            database_url,
            db_max_connections: parse_num(vars, &["DB_MAX_CONNECTIONS"], "DB_MAX_CONNECTIONS", 15)?,
            chat_max_tokens: parse_num(vars, &["CHAT_MAX_TOKENS"], "CHAT_MAX_TOKENS", 512)?,
            answer_temperature: parse_num(
                vars,
                &["U_FILL_ANSWER_TEMPERATURE"],
                "U_FILL_ANSWER_TEMPERATURE",
                0.2,
            )?,
            mock_llm: parse_bool(
                vars,
                &["MOCK_LLM", "USE_MOCK_LLM", "mock_llm"],
                "MOCK_LLM",
                false,
            )?,
            mock_embedding,
            mock_drug_db: parse_bool(vars, &["MOCK_DRUG_DB"], "MOCK_DRUG_DB", false)?,
            mock_web: parse_bool(
                vars,
                &["MOCK_WEB", "USE_MOCK_WEB", "mock_web"],
                "MOCK_WEB",
                false,
            )?,
            mock_ocr: parse_bool(vars, &["MOCK_OCR"], "MOCK_OCR", false)?,
            mock_vision: parse_bool(vars, &["MOCK_VISION"], "MOCK_VISION", false)?,
            mock_pharmacy: parse_bool(vars, &["MOCK_PHARMACY"], "MOCK_PHARMACY", false)?,
            mock_now: get(vars, &["MOCK_NOW"]).filter(|v| !v.trim().is_empty()),

            ocr_base_url: parse_string(vars, &["OCR_BASE_URL"], ""),
            ocr_model: parse_string(vars, &["OCR_MODEL"], "datalab-to/surya-ocr-2.5"),
            ocr_timeout_seconds: parse_num(
                vars,
                &["OCR_TIMEOUT_SECONDS"],
                "OCR_TIMEOUT_SECONDS",
                300.0,
            )?,
            vision_base_url: parse_string(vars, &["VISION_BASE_URL"], ""),
            // 겉모습(모양·색·제형·분할선)과 각인을 함께 읽는 모델 (Python 기본값 `qwen35`와 같음).
            vision_model: parse_string(vars, &["VISION_MODEL"], "qwen35"),
            vision_timeout_seconds: parse_num(
                vars,
                &["VISION_TIMEOUT_SECONDS"],
                "VISION_TIMEOUT_SECONDS",
                300.0,
            )?,
            photo_initial_concurrent: parse_opt_num(
                vars,
                &["PHOTO_INITIAL_CONCURRENT"],
                "PHOTO_INITIAL_CONCURRENT",
            )?,
            photo_min_concurrent: parse_num(
                vars,
                &["PHOTO_MIN_CONCURRENT"],
                "PHOTO_MIN_CONCURRENT",
                1_usize,
            )?,
            photo_max_concurrent: parse_num(
                vars,
                &["PHOTO_MAX_CONCURRENT"],
                "PHOTO_MAX_CONCURRENT",
                8_usize,
            )?,
            photo_adaptive: parse_bool(vars, &["PHOTO_ADAPTIVE"], "PHOTO_ADAPTIVE", true)?,
            photo_queue_max: parse_num(vars, &["PHOTO_QUEUE_MAX"], "PHOTO_QUEUE_MAX", 32_usize)?,
            photo_queue_timeout_seconds: parse_num(
                vars,
                &["PHOTO_QUEUE_TIMEOUT_SECONDS"],
                "PHOTO_QUEUE_TIMEOUT_SECONDS",
                60_u64,
            )?,
            llm_base_url,

            use_mock_db: parse_bool(vars, &["USE_MOCK_DB"], "USE_MOCK_DB", true)?,
            embedding_dim,

            web_search_provider,
            naver_api_url: parse_string(
                vars,
                &["NAVER_API_URL"],
                "https://naverapihub.apigw.ntruss.com",
            ),
            naver_api_key_id: parse_string(vars, &["NAVER_API_KEY_ID"], ""),
            naver_api_key: parse_string(vars, &["NAVER_API_KEY"], ""),
            wiki_api_url: parse_string(
                vars,
                &["WIKI_API_URL"],
                "https://ko.wikipedia.org/w/api.php",
            ),
            wiki_user_agent: parse_string(vars, &["WIKI_USER_AGENT"], ""),
            web_search_max_results: parse_num(
                vars,
                &["WEB_SEARCH_MAX_RESULTS"],
                "WEB_SEARCH_MAX_RESULTS",
                3,
            )?,
            searxng_url: parse_string(vars, &["SEARXNG_URL"], "http://127.0.0.1:8888"),
            searxng_timeout_seconds: parse_num(
                vars,
                &["SEARXNG_TIMEOUT_SECONDS"],
                "SEARXNG_TIMEOUT_SECONDS",
                10.0,
            )?,

            data_go_kr_api_key: parse_string(vars, &["DATA_GO_KR_API_KEY"], ""),
            e_drug_api_url: parse_string(
                vars,
                &["E_DRUG_API_URL"],
                "https://apis.data.go.kr/1471000/DrbEasyDrugInfoService/getDrbEasyDrugList",
            ),
            drug_permit_api_url: parse_string(
                vars,
                &["DRUG_PERMIT_API_URL"],
                "https://apis.data.go.kr/1471000/DrugPrdtPrmsnInfoService08/getDrugPrdtPrmsnDtlInq08",
            ),
            dur_api_url: parse_string(vars, &["DUR_API_URL"], ""),
            dur_api_key: parse_string(vars, &["DUR_API_KEY"], ""),
            dur_ingredient_api_url: parse_string(
                vars,
                &["DUR_INGREDIENT_API_URL"],
                "https://apis.data.go.kr/1471000/DURIrdntInfoService03",
            ),
            pill_id_api_url: parse_string(
                vars,
                &["PILL_ID_API_URL"],
                "https://apis.data.go.kr/1471000/MdcinGrnIdntfcInfoService03",
            ),
            pill_id_api_key: parse_string(vars, &["PILL_ID_API_KEY"], ""),
            animal_api_url: parse_string(vars, &["ANIMAL_API_URL"], ""),
            animal_api_path: parse_string(vars, &["ANIMAL_API_PATH"], ""),
            animal_api_key: parse_string(vars, &["ANIMAL_API_KEY"], ""),

            pharmacy_api_key: parse_string(vars, &["PHARMACY_API_KEY"], ""),
            pharmacy_api_url: parse_string(
                vars,
                &["PHARMACY_API_URL"],
                "https://apis.data.go.kr/B552657/ErmctInsttInfoInqireService",
            ),
            pharmacy_timeout_seconds: parse_num(
                vars,
                &["PHARMACY_TIMEOUT_SECONDS"],
                "PHARMACY_TIMEOUT_SECONDS",
                20.0,
            )?,
            hospital_api_key: parse_string(vars, &["HOSPITAL_API_KEY"], ""),
            hospital_api_url: parse_string(
                vars,
                &["HOSPITAL_API_URL"],
                "https://apis.data.go.kr/B552657/HsptlAsembySearchService",
            ),

            jwt_secret_key,
            jwt_expire_minutes: parse_num(vars, &["JWT_EXPIRE_MINUTES"], "JWT_EXPIRE_MINUTES", 60)?,
            jwt_absolute_lifetime_hours: parse_num(
                vars,
                &["JWT_ABSOLUTE_LIFETIME_HOURS"],
                "JWT_ABSOLUTE_LIFETIME_HOURS",
                24,
            )?,

            request_timeout_seconds,
            trusted_proxies: parse_string(vars, &["TRUSTED_PROXIES"], "")
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
            drug_label_timeout_seconds: parse_num(
                vars,
                &["DRUG_LABEL_TIMEOUT_SECONDS"],
                "DRUG_LABEL_TIMEOUT_SECONDS",
                30.0,
            )?,
            log_level: parse_string(vars, &["LOG_LEVEL"], "INFO"),
            enable_plant: parse_bool(vars, &["ENABLE_PLANT"], "ENABLE_PLANT", false)?,
            enable_docs: parse_bool(vars, &["ENABLE_DOCS"], "ENABLE_DOCS", false)?,
        })
    }

    /// 부분별 mock 여부. 적지 않으면 실제(`false`)다.
    /// 임베딩은 따로 정하지 않았으면 `MOCK_LLM`을 따른다 (같은 라우터 서버라서).
    pub fn is_mock(&self, part: &str) -> bool {
        match part {
            "llm" => self.mock_llm,
            "embedding" => self.mock_embedding.unwrap_or(self.mock_llm),
            "drug_db" => self.mock_drug_db,
            "web" => self.mock_web,
            "ocr" => self.mock_ocr,
            "vision" => self.mock_vision,
            "pharmacy" => self.mock_pharmacy,
            _ => false,
        }
    }

    /// 지금 mock으로 도는 부분 이름 (health 응답·화면 표시용).
    pub fn mock_parts(&self) -> Vec<&'static str> {
        MOCK_PARTS
            .iter()
            .copied()
            .filter(|p| self.is_mock(p))
            .collect()
    }
}

/// 시작 때 알려 줄 것 (없으면 빈 목록). 없으면 기능이 조용히 줄어드는 외부 키만 경고한다.
/// Python `main.startup_warnings`와 조건·문구가 같다.
pub fn startup_warnings(settings: &Settings) -> Vec<String> {
    let mut warnings = Vec::new();
    if !settings.is_mock("web") {
        if settings.data_go_kr_api_key.is_empty() {
            warnings.push(
                "DATA_GO_KR_API_KEY이 비어 있어 약 설명서 실시간 조회(e약은요·허가정보)를 \
                 건너뛰고 로컬 DB로만 답합니다"
                    .to_string(),
            );
        }
        if settings.web_search_provider == "naver" {
            if settings.naver_api_key_id.is_empty() || settings.naver_api_key.is_empty() {
                warnings.push(
                    "NAVER_API_KEY_ID/NAVER_API_KEY가 비어 있어 네이버 백과사전 검색이 동작하지 않습니다"
                        .to_string(),
                );
            }
        } else if settings.wiki_user_agent.is_empty() {
            warnings.push("WIKI_USER_AGENT이 비어 있어 위키백과 검색을 하지 않습니다".to_string());
        }
    }
    if !settings.is_mock("drug_db") {
        if settings.dur_api_url.is_empty() || settings.dur_api_key.is_empty() {
            warnings.push(
                "DUR_API_URL/DUR_API_KEY가 비어 있어 DUR(병용금기·효능군) 실시간 조회를 건너뜁니다"
                    .to_string(),
            );
        }
        if settings.animal_api_url.is_empty()
            || settings.animal_api_path.is_empty()
            || settings.animal_api_key.is_empty()
        {
            warnings.push(
                "ANIMAL_API_URL/ANIMAL_API_PATH/ANIMAL_API_KEY가 비어 있어 동물의약품 실시간 조회를 건너뜁니다"
                    .to_string(),
            );
        }
    }
    warnings
}

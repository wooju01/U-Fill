//! MCP(stdio 위 JSON-RPC 2.0) 클라이언트 + 서버 공용 도구 호출부 (5-2 MCP 포팅).
//!
//! `rmcp` 상자가 오프라인 캐시에 없으므로 tokio 프로세스(`process` 기능)와
//! `serde_json`으로 직접 구현한다. 새 의존성은 없다.
//! 전송은 개행 구분 JSON-RPC 2.0 한 줄 한 메시지다 (Python `mcp` SDK stdio 전송과 같은 형식).
//!
//! - 클라이언트(`McpClient`): 기존 Python MCP 서버를 자식 프로세스로 띄워
//!   `initialize` → `tools/list` → `tools/call` 순서로 부른다.
//! - 서버 공용부: Rust MCP 서버 바이너리(`src/bin/*_server.rs`)와 테스트가 같이 쓰는
//!   도구 이름·입출력 모양. 실제 자료 함수는 `providers::web_search`·`providers::pharmacy`를
//!   그대로 쓰므로 입출력이 서로 일치한다.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::errors::AppError;
use crate::providers::pharmacy::{DayHours, McpPharmacyFinder, Pharmacy, PharmacyDetail};
use crate::providers::web_search::WebSearchProvider;

// 아래부터 클라이언트 오류·실행 (`mcp_client.py` 자리)

// MCP 호출 실패. 화면에 키·주소가 남지 않도록 짧은 사유만 담는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpError {
    /// 서버 프로세스를 띄우지 못함.
    Startup(String),
    /// 주고받는 중 끊김.
    Io(String),
    /// 제한 시간 초과 (서버 실행·도구 호출).
    Timeout(String),
    /// JSON-RPC 오류 응답 (`{code, message}`).
    Rpc { code: i64, message: String },
    /// 도구가 오류로 답함 (`isError: true`).
    Tool(String),
    /// 응답 모양이 JSON-RPC가 아님.
    Protocol(String),
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Startup(reason) => write!(f, "MCP 서버를 실행하지 못했습니다: {reason}"),
            Self::Io(reason) => write!(f, "MCP 서버와 주고받지 못했습니다: {reason}"),
            Self::Timeout(what) => write!(f, "MCP 서버 응답이 늦습니다 ({what})"),
            Self::Rpc { code, message } => {
                write!(f, "MCP 서버 오류입니다 (코드 {code}): {message}")
            }
            Self::Tool(message) => write!(f, "MCP 도구 오류입니다: {message}"),
            Self::Protocol(reason) => write!(f, "MCP 응답이 올바르지 않습니다: {reason}"),
        }
    }
}

impl std::error::Error for McpError {}

// 띄울 서버 한 곳. Python 서버는 `backend/`에서 실행해야 `backend/.env`를 읽는다.
#[derive(Debug, Clone)]
pub struct SpawnSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// 한 요청(실행·초기화·도구 호출)당 제한 시간(초).
    pub timeout_secs: f64,
}

// 도구 하나. `tools/list` 응답 한 항목과 같다.
#[derive(Debug, Clone)]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
}

// stdio 위 JSON-RPC 2.0 클라이언트. 다 쓰면 자식 프로세스도 함께 끝낸다.
pub struct McpClient {
    // 실행 중인 자식을 붙잡아 둔다 (`kill_on_drop`이라 버리면 함께 끝난다).
    child: Child,
    stdin: ChildStdin,
    lines: tokio::io::Lines<BufReader<ChildStdout>>,
    next_id: u64,
    timeout: Duration,
}

impl McpClient {
    // 자식 프로세스로 서버를 띄운다. 아직 `initialize` 전이다.
    pub async fn spawn(spec: &SpawnSpec) -> Result<Self, McpError> {
        let mut child = Command::new(&spec.program)
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| McpError::Startup(e.to_string()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| McpError::Startup("표준 입력 파이프가 없습니다".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| McpError::Startup("표준 출력 파이프가 없습니다".to_string()))?;
        Ok(Self {
            child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            next_id: 1,
            timeout: Duration::from_secs_f64(spec.timeout_secs.max(1.0)),
        })
    }

    // 실행 중인 서버 프로세스 ID. 이미 끝났으면 `None`이다.
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    // 한 줄(`\n`까지) 보낸다.
    async fn send_line(&mut self, text: &str) -> Result<(), McpError> {
        tokio::time::timeout(self.timeout, self.stdin.write_all(text.as_bytes()))
            .await
            .map_err(|_| McpError::Timeout("보내기".to_string()))?
            .map_err(|e| McpError::Io(e.to_string()))?;
        tokio::time::timeout(self.timeout, self.stdin.flush())
            .await
            .map_err(|_| McpError::Timeout("보내기".to_string()))?
            .map_err(|e| McpError::Io(e.to_string()))
    }

    // 요청 한 건을 보내고 같은 `id`의 응답을 기다린다. 빈 줄·남의 알림은 건너뛴다.
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, McpError> {
        let id = self.next_id;
        self.next_id += 1;
        let mut text = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .map_err(|e| McpError::Protocol(e.to_string()))?;
        text.push('\n');
        self.send_line(&text).await?;
        loop {
            let line = tokio::time::timeout(self.timeout, self.lines.next_line())
                .await
                .map_err(|_| McpError::Timeout(method.to_string()))?
                .map_err(|e| McpError::Io(e.to_string()))?;
            let line = match line {
                Some(line) if !line.trim().is_empty() => line,
                Some(_) => continue,
                None => {
                    return Err(McpError::Io("서버 출력이 끊겼습니다".to_string()));
                }
            };
            let message: Value = match serde_json::from_str(&line) {
                Ok(message) => message,
                Err(_) => continue, // 로그 섞임 등 JSON이 아니면 건너뛴다
            };
            if message.get("id") != Some(&json!(id)) {
                continue; // 남의 알림·응답은 건너뛴다
            }
            if let Some(error) = message.get("error") {
                let code = error.get("code").and_then(Value::as_i64).unwrap_or(-32603);
                let detail = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("알 수 없는 오류")
                    .to_string();
                return Err(McpError::Rpc {
                    code,
                    message: detail,
                });
            }
            return Ok(message.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    // 답이 없는 알림 한 건을 보낸다.
    async fn notify(&mut self, method: &str) -> Result<(), McpError> {
        let mut text = serde_json::to_string(&json!({"jsonrpc": "2.0", "method": method}))
            .map_err(|e| McpError::Protocol(e.to_string()))?;
        text.push('\n');
        self.send_line(&text).await
    }

    // `initialize` 후 `notifications/initialized`까지 마친다.
    pub async fn initialize(&mut self) -> Result<Value, McpError> {
        let result = self
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {"name": "ufill", "version": "0.1.0"},
                }),
            )
            .await?;
        self.notify("notifications/initialized").await?;
        Ok(result)
    }

    // 서버가 가진 도구 목록.
    pub async fn list_tools(&mut self) -> Result<Vec<ToolInfo>, McpError> {
        let result = self.request("tools/list", json!({})).await?;
        let mut tools = Vec::new();
        if let Some(items) = result.get("tools").and_then(Value::as_array) {
            for item in items {
                let name = item.get("name").and_then(Value::as_str).unwrap_or("");
                if name.is_empty() {
                    continue;
                }
                tools.push(ToolInfo {
                    name: name.to_string(),
                    description: item
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                });
            }
        }
        Ok(tools)
    }

    // 도구 한 개를 불러 구조화 결과(`structuredContent`)를 돌려준다.
    // 도구가 오류(`isError`)로 답하면 `McpError::Tool`이다.
    pub async fn call_tool(&mut self, name: &str, args: Value) -> Result<Value, McpError> {
        let result = self
            .request("tools/call", json!({"name": name, "arguments": args}))
            .await?;
        if result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let texts: Vec<String> = result
                .get("content")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.get("text").and_then(Value::as_str))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let message = texts.join("\n");
            let message = message.trim();
            return Err(McpError::Tool(if message.is_empty() {
                format!("{name} 도구가 실패했습니다")
            } else {
                message.to_string()
            }));
        }
        if let Some(structured) = result.get("structuredContent") {
            return Ok(structured.clone());
        }
        // 구조화 결과가 없으면 글자 결과를 JSON으로 읽어 대신 쓴다.
        let fallback = result
            .get("content")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .and_then(|item| item.get("text").and_then(Value::as_str))
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or(Value::Null);
        Ok(fallback)
    }
}

// 아래부터 서버 공용부 (도구 이름·입출력 모양 동결)

// 주고받을 프로토콜 버전. Python `mcp` SDK 악수 목록에 있는 값이다.
pub const PROTOCOL_VERSION: &str = "2024-11-05";

// 백과사전 도구 2개. Python `TOOL_NAME`·`SUGGEST_TOOL_NAME`과 같다.
pub const TOOL_SEARCH: &str = "search_encyclopedia";
pub const TOOL_SUGGEST: &str = "suggest_drug_names";

// 약국·병원 도구 6개. Python `TOOL_NAMES`과 순서까지 같다.
pub const TOOL_PHARMACY_NEARBY: &str = "search_nearby_pharmacies";
pub const TOOL_PHARMACY_AREA: &str = "list_pharmacies_in_area";
pub const TOOL_PHARMACY_DETAIL: &str = "get_pharmacy_detail";
pub const TOOL_HOSPITAL_NEARBY: &str = "search_nearby_hospitals";
pub const TOOL_HOSPITAL_AREA: &str = "list_hospitals_in_area";
pub const TOOL_HOSPITAL_DETAIL: &str = "get_hospital_detail";

// 도구 하나와 그 입력 모양. `tools/list` 응답 한 항목과 같다.
pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
}

// 글자 입력 하나 (필수면 `required`에 든다).
fn text_field(required: bool) -> (Value, bool) {
    (json!({"type": "string"}), required)
}

fn schema(fields: &[(&str, Value, bool)]) -> Value {
    let mut properties = serde_json::Map::new();
    let mut required = Vec::new();
    for (name, field, must) in fields {
        properties.insert((*name).to_string(), (*field).clone());
        if *must {
            required.push((*name).to_string());
        }
    }
    let mut schema = serde_json::Map::new();
    schema.insert("type".to_string(), Value::String("object".to_string()));
    schema.insert("properties".to_string(), Value::Object(properties));
    if !required.is_empty() {
        schema.insert(
            "required".to_string(),
            Value::Array(required.into_iter().map(Value::String).collect()),
        );
    }
    Value::Object(schema)
}

// 백과사전 도구 2개의 목록. 설명·입력 모양은 Python 데코레이터와 같다.
pub fn encyclopedia_tools() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: TOOL_SEARCH,
            description: "약 이름·성분 이름이 들어간 질문으로 백과사전 요약을 찾는다. 약 관련 항목만 돌려준다.",
            input_schema: schema(&[
                ("query", text_field(true).0, true),
                (
                    "max_results",
                    json!({"type": "integer", "default": 3}),
                    false,
                ),
            ]),
        },
        ToolDef {
            name: TOOL_SUGGEST,
            description: "질문의 약 이름이 오타로 보일 때 글자가 비슷한 실제 약 이름을 찾는다. 답이 아니라 '혹시 이 약?' 제안용이다.",
            input_schema: schema(&[
                ("query", text_field(true).0, true),
                ("limit", json!({"type": "integer", "default": 3}), false),
            ]),
        },
    ]
}

// 약국·병원 도구 6개의 목록. 설명·입력 모양은 Python 데코레이터와 같다.
pub fn pharmacy_tools() -> Vec<ToolDef> {
    let nearby_schema = || {
        schema(&[
            ("lat", json!({"type": "number"}), true),
            ("lng", json!({"type": "number"}), true),
            ("limit", json!({"type": "integer", "default": 30}), false),
        ])
    };
    let area_schema = || {
        schema(&[
            ("sido", text_field(true).0, true),
            ("sigungu", json!({"type": "string", "default": ""}), false),
        ])
    };
    let detail_schema = || schema(&[("place_id", text_field(true).0, true)]);
    vec![
        ToolDef {
            name: TOOL_PHARMACY_NEARBY,
            description: "위도(lat)·경도(lng)에서 가까운, 지금 문을 연 약국을 찾는다. 이름·주소·전화·좌표·오늘 운영 시간(HHMM)을 돌려준다.",
            input_schema: nearby_schema(),
        },
        ToolDef {
            name: TOOL_PHARMACY_AREA,
            description: "시·도(sido, 예: 경기도)와 시·군·구(sigungu, 예: 화성시·강남구, 세종처럼 없으면 빈 글자) 안의 모든 약국을 문 닫은 곳까지 찾는다. 좌표와 요일별 운영 시간(day 1=월 … 7=일, 8=공휴일)을 돌려준다.",
            input_schema: area_schema(),
        },
        ToolDef {
            name: TOOL_PHARMACY_DETAIL,
            description: "약국 번호(place_id)로 요일별 운영 시간을 찾는다. day는 1=월 … 7=일, 8=공휴일.",
            input_schema: detail_schema(),
        },
        ToolDef {
            name: TOOL_HOSPITAL_NEARBY,
            description: "위도(lat)·경도(lng)에서 가까운, 지금 진료 중인 병원·의원을 찾는다. 이름·종류·주소·전화·좌표·오늘 진료 시간(HHMM)을 돌려준다.",
            input_schema: nearby_schema(),
        },
        ToolDef {
            name: TOOL_HOSPITAL_AREA,
            description: "시·도(sido)와 시·군·구(sigungu) 안의 모든 병원·의원을 진료가 끝난 곳까지 찾는다. 종류·좌표·요일별 진료 시간(day 1=월 … 7=일, 8=공휴일)을 돌려준다.",
            input_schema: area_schema(),
        },
        ToolDef {
            name: TOOL_HOSPITAL_DETAIL,
            description: "병원 번호(place_id)로 진료과목과 요일별 진료 시간을 찾는다. day는 1=월 … 7=일, 8=공휴일.",
            input_schema: detail_schema(),
        },
    ]
}

// `tools/list` 응답 본문.
pub fn tools_list_body(tools: &[ToolDef]) -> Value {
    json!({"tools": tools.iter().map(|tool| {
        json!({"name": tool.name, "description": tool.description, "inputSchema": tool.input_schema})
    }).collect::<Vec<_>>()})
}

// `tools/call` 성공 응답. 구조화 결과와 글자 결과를 함께 담는다 (Python FastMCP와 같은 모양).
pub fn tool_result(body: Value) -> Value {
    let text = serde_json::to_string(&body).unwrap_or_else(|_| "{}".to_string());
    json!({"content": [{"type": "text", "text": text}], "structuredContent": body, "isError": false})
}

// JSON-RPC 성공·오류 봉투 (`id`는 그대로 돌려준다).
pub fn rpc_ok(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

// JSON-RPC 오류 봉투.
pub fn rpc_err(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

// 백과사전 도구 호출 → 구조화 결과 본문. 목록 반환은 Python처럼 `{"result": [...]}`로 감싼다.
pub fn encyclopedia_call(
    search: &impl WebSearchProvider,
    tool: &str,
    args: &Value,
) -> Result<Value, String> {
    match tool {
        TOOL_SEARCH => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .ok_or_else(|| "query(문자열)가 필요합니다".to_string())?;
            let max_results = args
                .get("max_results")
                .and_then(Value::as_i64)
                .unwrap_or(3)
                .max(0) as usize;
            Ok(json!({"result": search.search(query, max_results)}))
        }
        TOOL_SUGGEST => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .ok_or_else(|| "query(문자열)가 필요합니다".to_string())?;
            let limit = args
                .get("limit")
                .and_then(Value::as_i64)
                .unwrap_or(3)
                .max(0) as usize;
            Ok(json!({"result": search.suggest(query, limit)}))
        }
        _ => Err(format!("알 수 없는 도구입니다: {tool}")),
    }
}

// 요일별 운영 시간 한 줄. 키는 Python `DayHours`와 같다.
fn day_hours_json(hours: &DayHours) -> Value {
    json!({"day": hours.day, "open_time": hours.open_time, "close_time": hours.close_time})
}

// 약국·병원 한 곳. 키는 Python `Pharmacy`와 같다.
fn pharmacy_json(place: &Pharmacy) -> Value {
    json!({
        "id": place.id,
        "name": place.name,
        "address": place.address,
        "tel": place.tel,
        "lat": place.lat,
        "lng": place.lng,
        "open_time": place.open_time,
        "close_time": place.close_time,
        "kind_name": place.kind_name,
        "hours": place.hours.iter().map(day_hours_json).collect::<Vec<_>>(),
    })
}

// 약국·병원 한 곳의 자세히. 키는 Python `PharmacyDetail`과 같다.
fn detail_json(detail: &PharmacyDetail) -> Value {
    json!({
        "id": detail.id,
        "name": detail.name,
        "address": detail.address,
        "tel": detail.tel,
        "hours": detail.hours.iter().map(day_hours_json).collect::<Vec<_>>(),
        "departments": detail.departments,
    })
}

// 오류 한 건. 키는 Python `{"code", "message", "status"}`와 같다.
fn app_error_json(error: &AppError) -> Value {
    json!({"code": error.code, "message": error.message, "status": error.status})
}

// 주변 조회 입력 (`lat`·`lng` 필수, `limit` 기본 30). 상한·하한은 찾기에서 잡는다.
fn nearby_args(args: &Value) -> Result<(f64, f64, i64), String> {
    let lat = args
        .get("lat")
        .and_then(Value::as_f64)
        .ok_or_else(|| "lat(숫자)가 필요합니다".to_string())?;
    let lng = args
        .get("lng")
        .and_then(Value::as_f64)
        .ok_or_else(|| "lng(숫자)가 필요합니다".to_string())?;
    let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(30);
    Ok((lat, lng, limit))
}

// 약국·병원 도구 호출 → 구조화 결과 본문 (`{"is_sample", "items"|"item", "error"}`).
// 조회 실패는 예시로 대신하지 않고 `error`에 담는다 (Python `_run`과 같다).
pub async fn pharmacy_call(
    pharmacy: &McpPharmacyFinder,
    hospital: &McpPharmacyFinder,
    tool: &str,
    args: &Value,
) -> Result<Value, String> {
    match tool {
        TOOL_PHARMACY_NEARBY | TOOL_HOSPITAL_NEARBY => {
            let finder = if tool == TOOL_PHARMACY_NEARBY {
                pharmacy
            } else {
                hospital
            };
            let (lat, lng, limit) = nearby_args(args)?;
            match finder.nearby(lat, lng, limit, &[]).await {
                Ok(found) => Ok(json!({
                    "is_sample": found.is_sample,
                    "items": found.items.iter().map(pharmacy_json).collect::<Vec<_>>(),
                    "error": Value::Null,
                })),
                Err(error) => Ok(json!({
                    "is_sample": false, "items": [], "error": app_error_json(&error),
                })),
            }
        }
        TOOL_PHARMACY_AREA | TOOL_HOSPITAL_AREA => {
            let finder = if tool == TOOL_PHARMACY_AREA {
                pharmacy
            } else {
                hospital
            };
            let sido = args
                .get("sido")
                .and_then(Value::as_str)
                .ok_or_else(|| "sido(문자열)가 필요합니다".to_string())?;
            let sigungu = args.get("sigungu").and_then(Value::as_str).unwrap_or("");
            let area = (sido.trim().to_string(), sigungu.trim().to_string());
            match finder.area_places(&area).await {
                Ok(Some(items)) => Ok(json!({
                    "is_sample": false,
                    "items": items.iter().map(pharmacy_json).collect::<Vec<_>>(),
                    "error": Value::Null,
                })),
                Ok(None) => Ok(json!({"is_sample": true, "items": [], "error": Value::Null})),
                Err(error) => Ok(json!({
                    "is_sample": false, "items": [], "error": app_error_json(&error),
                })),
            }
        }
        TOOL_PHARMACY_DETAIL | TOOL_HOSPITAL_DETAIL => {
            let finder = if tool == TOOL_PHARMACY_DETAIL {
                pharmacy
            } else {
                hospital
            };
            let place_id = args
                .get("place_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "place_id(문자열)가 필요합니다".to_string())?;
            match finder.detail(place_id).await {
                Ok(found) => Ok(json!({
                    "is_sample": found.is_sample,
                    "item": found.item.as_ref().map(detail_json),
                    "error": Value::Null,
                })),
                Err(error) => Ok(json!({
                    "is_sample": false, "item": Value::Null, "error": app_error_json(&error),
                })),
            }
        }
        _ => Err(format!("알 수 없는 도구입니다: {tool}")),
    }
}

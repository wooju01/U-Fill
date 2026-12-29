//! 약국·병원 MCP 서버. Python `app/mcp_servers/pharmacy.py`의 Rust 대응이다.
//!
//! stdio로 줄바꿈 구분 JSON-RPC 2.0을 주고받는다 (`initialize`·`tools/list`·`tools/call`).
//! 도구 이름 6개·입출력은 `ufill::mcp` 공용부와 같고, 자료 함수는 라우터와 같은
//! `providers::pharmacy` 찾기(`make_pharmacy`·`make_hospital`)를 쓰므로 입출력이 일치한다.
//! 설정은 `backend/.env`에서 읽는다 (실행 디렉터리에 따라 `backend-rs/../backend/.env`).

use std::io::{BufRead, Write};

use serde_json::Value;
use ufill::config::Settings;
use ufill::mcp::{
    PROTOCOL_VERSION, pharmacy_call, pharmacy_tools, rpc_err, rpc_ok, tool_result, tools_list_body,
};
use ufill::providers::pharmacy::{McpPharmacyFinder, make_hospital, make_pharmacy};

// 요청 한 줄을 처리한다. 알림(답이 필요 없음)이면 `None`이다.
async fn handle(
    pharmacy: &McpPharmacyFinder,
    hospital: &McpPharmacyFinder,
    line: &str,
) -> Option<Value> {
    let message: Value = match serde_json::from_str(line) {
        Ok(message) => message,
        Err(_) => return Some(rpc_err(&Value::Null, -32700, "JSON이 아닙니다")),
    };
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    let is_notification = message.get("id").is_none();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    if method.starts_with("notifications/") {
        return None;
    }
    if is_notification {
        return None;
    }
    match method {
        "initialize" => Some(rpc_ok(
            &id,
            serde_json::json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "ufill-pharmacy", "version": "0.1.0"},
            }),
        )),
        "tools/list" => Some(rpc_ok(&id, tools_list_body(&pharmacy_tools()))),
        "tools/call" => {
            let params = message.get("params");
            let name = params
                .and_then(|params| params.get("name"))
                .and_then(Value::as_str);
            let args = params
                .and_then(|params| params.get("arguments"))
                .cloned()
                .unwrap_or(Value::Null);
            match name {
                Some(name) => match pharmacy_call(pharmacy, hospital, name, &args).await {
                    Ok(body) => Some(rpc_ok(&id, tool_result(body))),
                    Err(reason) => Some(rpc_err(&id, -32602, &reason)),
                },
                None => Some(rpc_err(&id, -32602, "name(문자열)가 필요합니다")),
            }
        }
        "ping" => Some(rpc_ok(&id, serde_json::json!({}))),
        _ => Some(rpc_err(&id, -32601, "알 수 없는 메서드입니다")),
    }
}

fn run() -> i32 {
    let settings = match Settings::from_env() {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("설정을 읽지 못했습니다: {error}");
            return 1;
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("실행기를 만들지 못했습니다: {error}");
            return 1;
        }
    };
    let pharmacy = make_pharmacy(&settings);
    let hospital = make_hospital(&settings);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(line) => line,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = runtime.block_on(handle(&pharmacy, &hospital, &line)) {
            let mut text = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".to_string());
            text.push('\n');
            if stdout.write_all(text.as_bytes()).is_err() {
                break;
            }
            let _ = stdout.flush();
        }
    }
    0
}

fn main() {
    std::process::exit(run());
}

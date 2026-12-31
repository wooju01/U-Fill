//! llama 계열 제공자 (채팅·임베딩·OCR·vision) mock 경로 단위 테스트 + 실서버 라이브 테스트.
//!
//! mock 테스트는 항상 돈다. 라이브 테스트 2개는 `#[ignore]`라서 일반 실행에서는 건너뛰고,
//! 실서버가 켜져 있을 때만 `LIVE_LLM=1`과 함께 명시적으로 돈다.
//! 모델 로드·언로드 같은 서버 상태 변경은 하지 않고, 짧은 타임아웃으로 채팅 1회·임베딩 1회만 부른다.

use std::collections::HashMap;

use serde_json::json;
use ufill::{
    config::Settings,
    providers::{embedding, http, llm, ocr, vision},
};

/// 전부 mock 켠 최소 설정.
fn mock_vars() -> HashMap<String, String> {
    [
        (
            "DATABASE_URL",
            "postgresql+psycopg://test:test@localhost:5432/test",
        ),
        ("LLM_BASE_URL", "http://localhost:8080/v1"),
        ("JWT_SECRET_KEY", "test-only-secret"),
        ("EMBEDDING_DIM", "8"),
        ("REQUEST_TIMEOUT_SECONDS", "1"),
        ("MOCK_LLM", "true"),
        ("MOCK_EMBEDDING", "true"),
        ("MOCK_OCR", "true"),
        ("MOCK_VISION", "true"),
        ("USE_MOCK_DB", "true"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

fn mock_settings() -> Settings {
    Settings::from_map(&mock_vars(), false).expect("mock 설정")
}

/// 실서버용 짧은 타임아웃 설정. 모델 상태 변경은 하지 않는다.
fn live_settings() -> Settings {
    let mut vars = mock_vars();
    for key in ["MOCK_LLM", "MOCK_EMBEDDING", "MOCK_OCR", "MOCK_VISION"] {
        vars.insert(key.to_string(), "false".to_string());
    }
    vars.insert(
        "LLM_BASE_URL".to_string(),
        "http://127.0.0.1:8080/v1".to_string(),
    );
    vars.insert("REQUEST_TIMEOUT_SECONDS".to_string(), "20".to_string());
    vars.insert("EMBEDDING_DIM".to_string(), "1024".to_string());
    Settings::from_map(&vars, false).expect("라이브 설정")
}

#[tokio::test]
async fn mock_chat_returns_mock_answer() {
    let provider = llm::make_llm(&mock_settings(), None);
    let got = provider
        .chat("체계", &[llm::ChatTurn::user("두통약 알려줘")])
        .await
        .expect("mock 채팅");
    assert!(got.contains("[mock 답변]"), "got: {got}");
    assert!(got.contains("두통약 알려줘"), "got: {got}");
    assert!(got.contains("첫 질문"), "got: {got}");
}

#[tokio::test]
async fn mock_chat_marks_follow_up_turn() {
    let provider = llm::make_llm(&mock_settings(), None);
    let got = provider
        .chat(
            "체계",
            &[
                llm::ChatTurn::user("첫 질문이야"),
                llm::ChatTurn::assistant("첫 답이야"),
                llm::ChatTurn::user("뒤에 물은 거야"),
            ],
        )
        .await
        .expect("mock 채팅");
    assert!(got.contains("지난 대화 참고"), "got: {got}");
}

#[tokio::test]
async fn mock_generate_keeps_user_head() {
    let provider = llm::make_llm(&mock_settings(), None);
    let got = provider
        .generate("체계", "사용자 질문 본문")
        .await
        .expect("mock 생성");
    assert_eq!(got, "[mock 설명] 사용자 질문 본문");
}

#[tokio::test]
async fn mock_embedding_dim_and_deterministic() {
    let provider = embedding::make_embedding(&mock_settings());
    assert!(provider.is_mock());
    let texts = vec!["해열진통정".to_string(), "항응고정".to_string()];
    let first = provider.embed(&texts).await.expect("mock 임베딩");
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|v| v.len() == 8), "8차원");
    let second = provider.embed(&texts).await.expect("mock 임베딩");
    assert_eq!(first, second, "같은 문장은 같은 벡터");
    assert_ne!(first[0], first[1], "다른 문장은 다른 벡터");
}

#[tokio::test]
async fn mock_ocr_returns_fixed_lines() {
    let provider = ocr::make_ocr(&mock_settings());
    let lines = provider
        .extract_lines("가짜 사진".as_bytes())
        .await
        .expect("mock OCR");
    assert!(
        lines.iter().any(|l| l.contains("예시약국")),
        "lines: {lines:?}"
    );
    let envelope = ocr::make_envelope_ocr(&mock_settings());
    let lines = envelope
        .extract_lines("가짜 사진".as_bytes())
        .await
        .expect("mock 봉투 OCR");
    assert!(
        lines.iter().any(|l| l.contains("복약안내")),
        "lines: {lines:?}"
    );
}

#[tokio::test]
async fn mock_vision_returns_example_pill() {
    let provider = vision::make_vision(&mock_settings());
    let look = provider
        .read_pill("가짜 사진".as_bytes())
        .await
        .expect("mock vision");
    assert_eq!(look.imprint, "EX");
    assert_eq!(look.shape, "장방형");
    assert_eq!(look.form, "정제");
}

#[test]
fn status_error_marks_context_full() {
    let err = http::status_error(
        "http://127.0.0.1:8080/v1/chat/completions",
        Some("medgemma2"),
        400,
        "prompt too long for context window n_ctx",
    );
    assert_eq!(err.code, "LLM_CONTEXT_FULL");
    assert_eq!(err.status, 502);
}

#[test]
fn with_stage_adds_stage_once() {
    let err = http::status_error("http://x/v1", Some("m"), 500, "boom");
    let staged = http::with_stage(err, "2단계 계획");
    assert_eq!(
        staged.details.as_ref().expect("details")["stage"],
        json!("2단계 계획")
    );
    assert!(staged.message.contains("2단계 계획"), "{}", staged.message);
    // 이미 있는 단계는 바꾸지 않는다.
    let again = http::with_stage(staged, "다른 단계");
    assert_eq!(
        again.details.as_ref().expect("details")["stage"],
        json!("2단계 계획")
    );
}

#[test]
fn html_to_lines_joins_table_cells() {
    let lines = ocr::html_to_lines(
        "<div>해열진통정</div><table><tr><td>아침</td><td>1정</td></tr></table>",
    );
    assert_eq!(lines, vec!["해열진통정", "아침 | 1정"]);
}

#[test]
fn to_look_maps_english_to_korean() {
    let look = vision::to_look(&json!({
        "form": "tablet",
        "shape": "oblong",
        "colors": ["white", "white"],
        "imprint": " EX ",
        "score_line": "single",
        "unknown_extra": true,
    }));
    assert_eq!(look.imprint, "EX");
    assert_eq!(look.shape, "장방형");
    assert_eq!(look.color, "하양");
    assert_eq!(look.line, "-");
    assert_eq!(look.form, "정제");
    // 모르는 값은 버린다.
    let look = vision::to_look(&json!({
        "form": "syrup",
        "shape": "star",
        "colors": [],
        "imprint": "",
        "score_line": "diagonal",
    }));
    assert_eq!(look.form, "");
    assert_eq!(look.shape, "");
}

/// 실서버 채팅 1회. `LIVE_LLM=1 cargo test -- --ignored live_`로만 돈다.
#[tokio::test]
#[ignore]
async fn live_chat_once() {
    if std::env::var("LIVE_LLM").as_deref() != Ok("1") {
        return;
    }
    let provider = llm::make_llm(&live_settings(), None);
    let got = provider
        .chat("한 줄로 답하세요.", &[llm::ChatTurn::user("안녕")])
        .await
        .expect("실서버 채팅 1회");
    assert!(!got.is_empty(), "빈 답");
}

/// 실서버 임베딩 1회. `LIVE_LLM=1 cargo test -- --ignored live_`로만 돈다.
#[tokio::test]
#[ignore]
async fn live_embedding_once() {
    if std::env::var("LIVE_LLM").as_deref() != Ok("1") {
        return;
    }
    let provider = embedding::make_embedding(&live_settings());
    let vectors = provider
        .embed(&["해열진통정".to_string()])
        .await
        .expect("실서버 임베딩 1회");
    assert_eq!(vectors.len(), 1);
    assert_eq!(vectors[0].len(), 1024);
}

#[tokio::test]
async fn mock_chat_json_stream_matches_base_fallback() {
    // enum 노출: mock은 chat_json(None) → 빈 조각 하나 (Python base와 같음).
    let provider = llm::make_llm(&mock_settings(), None);
    let turns = [llm::ChatTurn::user("계획")];
    let schema = json!({"type": "object"});
    assert_eq!(
        provider
            .chat_json("s", &turns, &schema, None, false)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        provider
            .chat_json_stream("s", &turns, &schema, None)
            .await
            .unwrap(),
        vec![String::new()]
    );
    assert_eq!(
        provider
            .chat_json_stream_parts("s", &turns, &schema, None)
            .await
            .unwrap(),
        vec![("answer".to_string(), String::new())]
    );
}

#[tokio::test]
async fn live_chat_json_no_think_sends_zero_budget() {
    // no_think 공개 인자: 생각을 켜고 예산 0을 붙여 보낸다. 스텁이 받은 본문으로 확인한다.
    use std::io::{Read, Write};
    let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let seen_in = seen.clone();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("스텁 서버");
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().take(2) {
            let mut stream = match stream {
                Ok(s) => s,
                Err(_) => continue,
            };
            let mut buf = vec![0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let raw = String::from_utf8_lossy(&buf[..n]).to_string();
            if let Some(pos) = raw.find("\r\n\r\n") {
                *seen_in.lock().unwrap() = raw[pos + 4..].to_string();
            }
            let body = r#"{"choices": [{"message": {"content": "{\"a\": 1}"}}]}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body,
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    let live = llm::LlamaCppLlm::new(&url, "", 5.0, 192, 0, 0, 0.0);
    let turns = [llm::ChatTurn::user("계획")];
    let schema = json!({"type": "object"});
    let got = live
        .chat_json("s", &turns, &schema, None, true)
        .await
        .unwrap();
    assert_eq!(got, Some(json!({"a": 1})));
    let sent: serde_json::Value = serde_json::from_str(&seen.lock().unwrap()).unwrap();
    assert_eq!(sent["thinking_budget_tokens"], json!(0));
    assert_eq!(sent["chat_template_kwargs"]["enable_thinking"], json!(true));
    // no_think 없으면 예산 키를 붙이지 않는다.
    live.chat_json("s", &turns, &schema, None, false)
        .await
        .unwrap();
    let sent: serde_json::Value = serde_json::from_str(&seen.lock().unwrap()).unwrap();
    assert!(sent.get("thinking_budget_tokens").is_none(), "{sent}");
}

/// B 묶음: 업스트림 오류 본문은 클라이언트에 내보내지 않고 상태만 남긴다.
#[test]
fn status_error_hides_body_keeps_status() {
    let err = http::status_error("http://x/v1?key=비밀키", Some("m"), 500, "boom");
    let details = err.details.as_ref().expect("details");
    assert_eq!(details["http_status"], json!(500));
    assert!(details.get("body").is_none(), "{details}");
}

/// CRC32 (ISO 3309). 테이블 없이 비트 연산으로.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if crc & 1 == 1 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    crc ^ 0xFFFF_FFFF
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut s) = (1u32, 0u32);
    for &b in data {
        a = (a + u32::from(b)) % 65521;
        s = (s + a) % 65521;
    }
    (s << 16) | a
}

/// 단색 RGB PNG를 만든다 (무압축 저장 블록).
fn solid_png(width: u32, height: u32, shade: u8) -> Vec<u8> {
    let mut row = vec![0];
    for _ in 0..width {
        row.extend_from_slice(&[shade, shade, shade]);
    }
    let mut raw = Vec::new();
    for _ in 0..height {
        raw.extend_from_slice(&row);
    }
    let checksum = adler32(&raw);
    let mut stream = vec![0x78, 0x01];
    let pieces: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, piece) in pieces.iter().enumerate() {
        stream.push(u8::from(i + 1 == pieces.len()));
        stream.extend_from_slice(&(piece.len() as u16).to_le_bytes());
        stream.extend_from_slice(&(!(piece.len() as u16)).to_le_bytes());
        stream.extend_from_slice(piece);
    }
    stream.extend_from_slice(&checksum.to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        png.extend_from_slice(kind);
        png.extend_from_slice(data);
        let mut covered = Vec::with_capacity(4 + data.len());
        covered.extend_from_slice(kind);
        covered.extend_from_slice(data);
        png.extend_from_slice(&crc32(&covered).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &stream);
    chunk(b"IEND", &[]);
    png
}

/// base64을 푼다 (스텁이 받은 사진 크기 확인용).
fn b64_decode(text: &str) -> Vec<u8> {
    let mut vals = Vec::new();
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        vals.push(v);
    }
    let mut out = Vec::new();
    for quad in vals.chunks(4) {
        let mut n = 0u32;
        for &v in quad {
            n = (n << 6) | u32::from(v);
        }
        n <<= 6 * (4 - quad.len());
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..quad.len().saturating_sub(1)]);
    }
    out
}

fn png_size(png: &[u8]) -> (u32, u32) {
    let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
    (w, h)
}

/// 스텁 OCR 서버: 받은 요청 본문을 모아 두고 고정 답을 돌려준다.
fn stub_ocr() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_in = seen.clone();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("스텁 서버");
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().take(8) {
            let mut stream = match stream {
                Ok(s) => s,
                Err(_) => continue,
            };
            let mut buf = vec![0u8; 1024 * 1024];
            let n = stream.read(&mut buf).unwrap_or(0);
            let raw = String::from_utf8_lossy(&buf[..n]).to_string();
            if let Some(pos) = raw.find("\r\n\r\n") {
                seen_in.lock().unwrap().push(raw[pos + 4..].to_string());
            }
            let body = r#"{"choices": [{"message": {"content": "타이레놀정 500mg|1정|3회|3일|식후 30분"}}]}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body,
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    (url, seen)
}

fn sent_png_width(bodies: &std::sync::MutexGuard<Vec<String>>, index: usize) -> (u32, u32) {
    let sent: serde_json::Value = serde_json::from_str(&bodies[index]).unwrap();
    let url = sent["messages"][0]["content"][0]["image_url"]["url"]
        .as_str()
        .unwrap();
    let png = b64_decode(url.strip_prefix("data:image/png;base64,").unwrap());
    assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n");
    png_size(&png)
}

#[tokio::test]
async fn live_ocr_uses_lora_prompt_for_envelope_model() {
    // A5: qwen35-envelope면 LoRA 지시문, 아니면 Surya 지시문 (스텁 실경로).
    let (url, seen) = stub_ocr();
    let lora = ocr::SuryaOcr::new(&url, "qwen35-envelope", 5.0);
    lora.read(&solid_png(100, 80, 200), None).await.unwrap();
    {
        let bodies = seen.lock().unwrap();
        let sent: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
        assert_eq!(
            sent["messages"][0]["content"][1]["text"],
            json!(ocr::ENVELOPE_LORA_PROMPT),
        );
        assert_eq!(sent["model"], json!("qwen35-envelope"));
    }
    let surya = ocr::SuryaOcr::new(&url, "datalab-to/surya-ocr-2.5", 5.0);
    surya.read(&solid_png(100, 80, 200), None).await.unwrap();
    let bodies = seen.lock().unwrap();
    let sent: serde_json::Value = serde_json::from_str(&bodies[1]).unwrap();
    assert_eq!(
        sent["messages"][0]["content"][1]["text"],
        json!(ocr::PROMPT)
    );
}

#[tokio::test]
async fn live_ocr_prepares_and_rereads_larger() {
    // A6: 작은 사진은 1440으로 키워 보내고, 다시 읽기는 2000으로 (스텁 실경로).
    let (url, seen) = stub_ocr();
    let live = ocr::SuryaOcr::new(&url, "datalab-to/surya-ocr-2.5", 10.0);
    let reading = live.read(&solid_png(100, 80, 200), None).await.unwrap();
    assert!(reading.lines.iter().any(|l| l.contains("타이레놀정")));
    // 1440 → 28칸 맞춤 1428 (Python과 같은 식).
    assert_eq!(sent_png_width(&seen.lock().unwrap(), 0).0, 1428);
    // 작은 사진은 다시 읽기가 돈다 (시작 알림 + 두 번째 호출은 2000).
    let started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started_in = started.clone();
    let reread = live
        .read_larger(
            &solid_png(100, 80, 200),
            Some(&|| {
                started_in.store(true, std::sync::atomic::Ordering::SeqCst);
            }),
        )
        .await
        .unwrap();
    assert!(reread.is_some());
    assert!(started.load(std::sync::atomic::Ordering::SeqCst));
    let bodies = seen.lock().unwrap();
    assert_eq!(bodies.len(), 2);
    // 2000 → 28칸 맞춤 1988 (Python과 같은 식).
    assert_eq!(sent_png_width(&bodies, 1).0, 1988);
}

#[tokio::test]
async fn live_ocr_skips_reread_for_large_photo() {
    // 원래 큰 사진은 다시 읽어도 같아서 서버를 부르지 않는다.
    let (url, seen) = stub_ocr();
    let live = ocr::SuryaOcr::new(&url, "datalab-to/surya-ocr-2.5", 10.0);
    let started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started_in = started.clone();
    let reread = live
        .read_larger(
            &solid_png(2200, 1000, 200),
            Some(&|| {
                started_in.store(true, std::sync::atomic::Ordering::SeqCst);
            }),
        )
        .await
        .unwrap();
    assert!(reread.is_none());
    assert!(!started.load(std::sync::atomic::Ordering::SeqCst));
    assert!(seen.lock().unwrap().is_empty());
}

// ---------- 묶음 5 A11: 공용 HTTP 클라이언트는 리다이렉트를 따라가지 않는다 ----------

/// 302를 주는 스텁. 따라가면 닫힌 포트로 가서 연결 오류가 나고,
/// 안 따라가면 본문 파싱 오류(BAD_RESPONSE)가 난다. 요청 횟수로도 확인한다.
fn stub_redirect() -> (String, std::sync::Arc<std::sync::Mutex<usize>>) {
    use std::io::{Read, Write};
    let count: std::sync::Arc<std::sync::Mutex<usize>> = Default::default();
    let count_in = count.clone();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("스텁 서버");
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().take(4) {
            let mut stream = match stream {
                Ok(s) => s,
                Err(_) => continue,
            };
            let mut buf = vec![0u8; 4096];
            let Ok(n) = stream.read(&mut buf) else {
                continue;
            };
            if n == 0 {
                continue;
            }
            *count_in.lock().unwrap() += 1;
            let body = "redirect";
            let response = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/unreachable\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body,
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    (url, count)
}

#[tokio::test]
async fn get_json_does_not_follow_redirect() {
    // Python httpx 기본값(미추적)과 같다. SearXNG 전용이 아니라 공용 경로다.
    let (url, count) = stub_redirect();
    let err = http::get_json(&format!("{url}/x"), &[], &[], 5.0)
        .await
        .expect_err("302는 따라가지 않고 오류여야 한다");
    assert_eq!(err.code, "BAD_RESPONSE", "{err:?}");
    assert_eq!(*count.lock().unwrap(), 1, "요청은 한 번만 나가야 한다");
}

// ---------- 묶음 5 A12: 스트리밍은 조각 사이마다 시간 제한을 건다 ----------

/// SSE 조각을 끊어 보내거나 멈추는 스텁. `script` 한 줄마다 (보낼 바이트, 그 뒤 쉴 시간).
fn stub_stream(script: Vec<(Vec<u8>, std::time::Duration)>) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("스텁 서버");
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut buf = vec![0u8; 8192];
        let Ok(n) = stream.read(&mut buf) else {
            return;
        };
        if n == 0 {
            return;
        }
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        );
        for (bytes, wait) in script {
            let _ = stream.write_all(&bytes);
            let _ = stream.flush();
            std::thread::sleep(wait);
        }
    });
    url
}

fn sse_data(content: &str) -> Vec<u8> {
    format!("data: {{\"choices\": [{{\"delta\": {{\"content\": \"{content}\"}}}}]}}\n").into_bytes()
}

#[tokio::test]
async fn stream_deltas_parses_lines_split_across_chunks() {
    // 줄이 조각 중간에 끊겨도 이어 붙여 읽는다.
    let url = stub_stream(vec![
        (sse_data("안")[..20].to_vec(), std::time::Duration::ZERO),
        (
            sse_data("안")[20..].to_vec(),
            std::time::Duration::from_millis(50),
        ),
        (
            b"data: [DONE]\n".to_vec(),
            std::time::Duration::from_millis(50),
        ),
    ]);
    let deltas = http::stream_deltas(&url, &json!({"model": "m"}), 5.0, None)
        .await
        .expect("스트림을 읽어야 한다");
    assert_eq!(deltas.len(), 1);
    assert_eq!(deltas[0].content, "안");
}

#[tokio::test]
async fn stream_deltas_slow_start_before_first_chars() {
    // 첫 글자 전 시간 초과는 '읽는 데 오래 걸림'.
    let url = stub_stream(vec![(Vec::new(), std::time::Duration::from_secs(5))]);
    let err = http::stream_deltas(&url, &json!({"model": "m"}), 0.5, None)
        .await
        .expect_err("첫 글자 없이 멈추면 오류여야 한다");
    assert_eq!(err.code, "LLM_SLOW_START", "{err:?}");
}

#[tokio::test]
async fn stream_deltas_stalled_after_chars() {
    // 글자를 받다가 멈추면 '쓰다가 멈춤'. 받은 글자 수를 details에 남긴다.
    let url = stub_stream(vec![
        (sse_data("가나"), std::time::Duration::ZERO),
        (Vec::new(), std::time::Duration::from_secs(5)),
    ]);
    let err = http::stream_deltas(&url, &json!({"model": "m"}), 0.5, None)
        .await
        .expect_err("받다가 멈추면 오류여야 한다");
    assert_eq!(err.code, "LLM_STALLED", "{err:?}");
    assert_eq!(err.details.as_ref().unwrap()["received_chars"], json!(2));
}

#[tokio::test]
async fn stream_deltas_counts_reasoning_as_received() {
    // 생각 글도 받은 글자로 센다 — 생각하는 동안 멈추면 '첫 글자 전'이 아니다.
    let reasoning = "data: {\"choices\": [{\"delta\": {\"reasoning_content\": \"생각중\"}}]}\n"
        .as_bytes()
        .to_vec();
    let url = stub_stream(vec![
        (reasoning, std::time::Duration::ZERO),
        (Vec::new(), std::time::Duration::from_secs(5)),
    ]);
    let err = http::stream_deltas(&url, &json!({"model": "m"}), 0.5, None)
        .await
        .expect_err("생각 글 뒤 멈춤은 오류여야 한다");
    assert_eq!(err.code, "LLM_STALLED", "{err:?}");
    assert_eq!(err.details.as_ref().unwrap()["received_chars"], json!(3));
}

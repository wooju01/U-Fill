//! 사진 경로 패리티: 픽스처 8종을 실제 HTTP로 재생한다.
//!
//! `backend-rs/parity/fixtures.json`의 사진 8종을 mock 앱에 그대로 보내
//! 상태·본문(줄 순서·형식 포함)이 Python 캡처와 같은지 확인한다.
//! 비교 제외 규칙은 기존과 같다 (`request_id` 제거·`<VOLATILE>` 가림).

mod common;

use axum::{body::Body, extract::Request};
use tower::ServiceExt;

/// 흰 100x100 PNG (사진 준비를 통과하는 입력용).
const PNG: [u8; 287] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 100, 0, 0, 0, 100, 8, 2,
    0, 0, 0, 255, 128, 2, 3, 0, 0, 0, 230, 73, 68, 65, 84, 120, 156, 237, 210, 177, 17, 0, 32, 12,
    3, 49, 96, 255, 157, 195, 10, 249, 94, 170, 93, 253, 249, 206, 204, 97, 231, 45, 119, 136, 213,
    120, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 214, 217, 251, 207, 241, 3, 197, 177, 156, 151, 206, 0, 0, 0, 0, 73, 69, 78, 68, 174,
    66, 96, 130,
];

/// multipart 한 파트. 파일이면 `(이름, 파일명, 종류, 바이트)`, 글이면 `(이름, 바이트)`.
enum Part<'a> {
    File {
        name: &'a str,
        filename: &'a str,
        content_type: &'a str,
        data: &'a [u8],
    },
    Text {
        name: &'a str,
        data: &'a [u8],
    },
}

fn multipart_body(boundary: &str, parts: &[Part<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in parts {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match part {
            Part::File {
                name,
                filename,
                content_type,
                data,
            } => {
                out.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
                    )
                    .as_bytes(),
                );
                out.extend_from_slice(data);
            }
            Part::Text { name, data } => {
                out.extend_from_slice(
                    format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
                );
                out.extend_from_slice(data);
            }
        }
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

async fn post_multipart(
    app: &axum::Router,
    uri: &str,
    auth: &str,
    parts: &[Part<'_>],
) -> (axum::http::StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let boundary = "parity-boundary";
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("authorization", auth)
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(multipart_body(boundary, parts)))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap()
        .to_vec();
    (status, headers, bytes)
}

/// 로그인 + 건강정보 동의를 마친 헤더 (사진 분석은 동의가 있어야 한다).
async fn agreed_header(state: &ufill::state::AppState, app: &axum::Router) -> String {
    let auth = common::login_header(state, app, "photo").await;
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/consents/health_info")
        .header("authorization", &auth)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"version": "2026-12-29"}"#))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    auth
}

fn photo_part() -> Part<'static> {
    Part::File {
        name: "image",
        filename: "envelope.png",
        content_type: "image/png",
        data: &PNG,
    }
}

#[tokio::test]
async fn envelope_matches_fixture_over_http() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let (status, _, bytes) =
        post_multipart(&app, "/api/v1/ocr/envelope", &auth, &[photo_part()]).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let got: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON이어야 한다");
    assert_eq!(
        common::scrub_request_id(got),
        common::expected("ocr_envelope"),
        "약 봉투 분석"
    );
}

#[tokio::test]
async fn envelope_saves_shrunk_photo_and_withdraw_clears_it() {
    // 봉투 분석이 끝나면 줄인 사진을 남기고, 동의 철회·탈퇴 때 함께 지운다.
    use ufill::repositories::analysis_photos::AnalysisPhotosRepository;
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let (status, _, _) = post_multipart(&app, "/api/v1/ocr/envelope", &auth, &[photo_part()]).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    {
        let repo = state.mem.analysis_photos.lock().expect("잠금");
        assert_eq!(repo.count_user(1), 1, "분석 사진이 1장 남아야 한다");
    }
    // 동의 철회하면 지워지고 개수가 응답에 담긴다.
    let (status, body) = common::call(
        &app,
        "DELETE",
        "/api/v1/consents/health_info",
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(body["deleted_analysis_photos"], serde_json::json!(1));
    let repo = state.mem.analysis_photos.lock().expect("잠금");
    assert_eq!(repo.count_user(1), 0, "철회 뒤에는 없어야 한다");
}

#[tokio::test]
async fn analysis_needs_consent_and_withdraw_account_clears_photos() {
    // 동의 없이는 봉투·알약을 읽지 않는다. 탈퇴하면 분석 사진도 함께 지운다 (Python과 같음).
    use ufill::repositories::analysis_photos::AnalysisPhotosRepository;
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let bare = common::login_header(&state, &app, "bare").await;
    for uri in ["/api/v1/ocr/envelope", "/api/v1/ocr/envelope/stream"] {
        let (status, _, raw) = post_multipart(&app, uri, &bare, &[photo_part()]).await;
        assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{uri}");
        let body: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(body["code"], serde_json::json!("CONSENT_REQUIRED"));
    }
    let front = Part::File {
        name: "front",
        filename: "front.png",
        content_type: "image/png",
        data: &PNG,
    };
    let (status, _, raw) = post_multipart(&app, "/api/v1/pills/look", &bare, &[front]).await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
    let body: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(body["code"], serde_json::json!("CONSENT_REQUIRED"));
    // 동의 뒤 분석하면 남고, 탈퇴 응답에 지운 개수가 담긴다.
    let auth = agreed_header(&state, &app).await;
    let (status, _, _) = post_multipart(&app, "/api/v1/ocr/envelope", &auth, &[photo_part()]).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    {
        let repo = state.mem.analysis_photos.lock().expect("잠금");
        assert_eq!(repo.count_user(2), 1);
    }
    let (status, body) = common::call(&app, "DELETE", "/api/v1/auth/me", Some(&auth), None).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(body["deleted_analysis_photos"], serde_json::json!(1));
    let repo = state.mem.analysis_photos.lock().expect("잠금");
    assert_eq!(repo.count_user(2), 0, "탈퇴 뒤에는 없어야 한다");
}

#[tokio::test]
async fn envelope_record_saves_card_and_validates() {
    // 모달 분석 결과를 그대로 대화에 남긴다 (multipart 카드 JSON + 선택 사진 + 질문).
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "recorder").await;
    // 건강정보 동의가 있어야 한다.
    let (status, _) = common::call(
        &app,
        "POST",
        "/api/v1/consents/health_info",
        Some(&auth),
        Some(serde_json::json!({"version": "2026-12-29"})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let card = serde_json::json!({
        "kind": "envelope",
        "drugs": [{"name": "타이레놀정", "amount": "1", "unit": "정", "times_per_day": 3}],
        "dispense_date": "20261201",
    })
    .to_string();
    let (status, _, raw) = post_multipart(
        &app,
        "/api/v1/chat/envelope-record",
        &auth,
        &[
            Part::Text {
                name: "card",
                data: card.as_bytes(),
            },
            Part::File {
                name: "image",
                filename: "pill.png",
                content_type: "image/png",
                data: &PNG,
            },
            Part::Text {
                name: "question",
                data: "이 약 부작용 알려줘".as_bytes(),
            },
        ],
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert!(body["conversation_id"].as_i64().unwrap() > 0);
    assert!(body["message_id"].as_i64().unwrap() > 0);
    assert!(body.get("disclaimer").is_some());
    // 다시 읽으면 사진 표시·모달 출처·조제일자·질문 제목이 남는다 (Python과 같음).
    let (status, detail) = common::call(
        &app,
        "GET",
        &format!("/api/v1/chat/conversations/{}", body["conversation_id"]),
        Some(&auth),
        None,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let asked = &detail["messages"][0];
    let card_msg = &detail["messages"][1];
    assert_eq!(asked["extra"]["photo"], serde_json::json!(true));
    assert_eq!(asked["extra"]["photo_stored"], serde_json::json!(true));
    assert_eq!(card_msg["id"], body["message_id"]);
    assert_eq!(
        card_msg["extra"]["photo_card"]["source"],
        serde_json::json!("envelope_modal")
    );
    assert_eq!(
        card_msg["extra"]["photo_card"]["dispense_date"],
        serde_json::json!("20261201")
    );
    assert_eq!(
        detail["conversation"]["title"],
        serde_json::json!("이 약 부작용 알려줘")
    );
    // 동의 없으면 403이다.
    let auth2 = common::login_header(&state, &app, "recorder2").await;
    let (status, _, _) = post_multipart(
        &app,
        "/api/v1/chat/envelope-record",
        &auth2,
        &[Part::Text {
            name: "card",
            data: card.as_bytes(),
        }],
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
    // 빈 약 목록·틀린 종류·깨진 JSON·알약 2개·틀린 날짜·틀린 횟수는 422다.
    let bads = [
        r#"{"drugs": []}"#.to_string(),
        r#"{"kind": "pillow", "drugs": [{"name": "x"}]}"#.to_string(),
        r#"{"drugs": "#.to_string(),
        r#"{"kind": "pill", "drugs": [{"name": "a"}, {"name": "b"}]}"#.to_string(),
        r#"{"drugs": [{"name": "x"}], "dispense_date": "2026-1-1"}"#.to_string(),
        r#"{"drugs": [{"name": "x", "times_per_day": 99}]}"#.to_string(),
    ];
    for bad in &bads {
        let (status, _, raw) = post_multipart(
            &app,
            "/api/v1/chat/envelope-record",
            &auth,
            &[Part::Text {
                name: "card",
                data: bad.as_bytes(),
            }],
        )
        .await;
        let body: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(
            status,
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "{bad}: {body}"
        );
        assert_eq!(body["code"], serde_json::json!("VALIDATION_ERROR"));
        // 카드 내용 오류는 {"errors": [...]}에 입력을 담지 않는다 (Python과 같음).
        if !bad.contains("\"pill\"") {
            let errors = body["details"]["errors"].as_array().expect("errors");
            assert!(!errors.is_empty());
            assert!(errors.iter().all(|e| e.get("input").is_none()), "{body}");
        }
    }
    // 빈 목록 오류 한 줄이 pydantic 실측과 똑같다.
    let (status, _, raw) = post_multipart(
        &app,
        "/api/v1/chat/envelope-record",
        &auth,
        &[Part::Text {
            name: "card",
            data: bads[0].as_bytes(),
        }],
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    let body: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(
        body["details"]["errors"],
        serde_json::json!([{
            "type": "too_short",
            "loc": ["drugs"],
            "msg": "List should have at least 1 item after validation, not 0",
            "ctx": {"field_type": "List", "min_length": 1, "actual_length": 0},
        }]),
        "{body}"
    );
}

#[tokio::test]
async fn envelope_stream_matches_fixture_lines() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let (status, headers, bytes) =
        post_multipart(&app, "/api/v1/ocr/envelope/stream", &auth, &[photo_part()]).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(
        headers.get("content-type").and_then(|v| v.to_str().ok()),
        Some("application/x-ndjson")
    );
    let text = String::from_utf8(bytes).expect("UTF-8이어야 한다");
    let got: Vec<serde_json::Value> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let line: serde_json::Value = serde_json::from_str(l).expect("NDJSON 한 줄이어야 한다");
            common::scrub_request_id(line)
        })
        .collect();
    assert_eq!(
        serde_json::to_value(&got).expect("직렬화돼야 한다"),
        common::fixture("ocr_envelope_stream")["response"]["lines"].clone(),
        "줄 순서·형식"
    );
}

#[tokio::test]
async fn check_name_matches_fixture_over_http() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let body = serde_json::json!({"name": "타이레놀정500밀리그람"});
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/ocr/envelope/check-name")
        .header("authorization", &auth)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 64)
        .await
        .unwrap();
    let got: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON이어야 한다");
    assert_eq!(
        common::scrub_request_id(got),
        common::expected("ocr_check_name"),
        "고친 이름 확인"
    );
}

#[tokio::test]
async fn check_name_empty_is_422() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let body = serde_json::json!({"name": ""});
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/ocr/envelope/check-name")
        .header("authorization", &auth)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 64)
        .await
        .unwrap();
    let got: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON이어야 한다");
    assert_eq!(
        common::scrub_request_id(got),
        common::expected("ocr_check_name_422"),
        "빈 이름 422"
    );
}

#[tokio::test]
/// 알약 3단계(look → imprint → candidates)를 실제 HTTP로 한 번에 돈다 (mock 비전).
/// 구 `/identify`는 dev에서 삭제되어 라우터도 없앰. 픽스처 대신 인라인 기대값을 쓴다.
async fn pill_three_steps_over_http() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let front = Part::File {
        name: "front",
        filename: "front.png",
        content_type: "image/png",
        data: &PNG,
    };

    // ① 겉모습: 각인 칸은 비고 밝힘 없음 (mock).
    let (status, _, bytes) = post_multipart(&app, "/api/v1/pills/look", &auth, &[front]).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let look: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON이어야 한다");
    assert_eq!(look["front"]["shape"], serde_json::json!("장방형"));
    assert_eq!(look["front"]["imprint"], serde_json::json!(""));
    assert_eq!(look["brightened"], serde_json::json!(false));
    // ①이 끝나면 앞면 사진을 줄여 저장한다 (뒷면 없음 → 1장).
    {
        use ufill::repositories::analysis_photos::AnalysisPhotosRepository;
        let repo = state.mem.analysis_photos.lock().expect("잠금");
        assert_eq!(repo.count_user(1), 1, "앞면 1장이 남아야 한다");
    }

    // ② 각인: mock 예시 각인.
    let (status, _, bytes) = post_multipart(
        &app,
        "/api/v1/pills/imprint",
        &auth,
        &[Part::File {
            name: "front",
            filename: "front.png",
            content_type: "image/png",
            data: &PNG,
        }],
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let imprint: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON이어야 한다");
    assert_eq!(imprint["front"], serde_json::json!("EX"));

    // ③ 찾기: 읽은 겉모습 그대로 보내 후보를 받는다.
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/pills/candidates")
        .header("authorization", &auth)
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::json!({"front": look["front"]}).to_string(),
        ))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::OK);
}

/// 채팅 사진 한 번 올리고 카드 번호를 돌려준다 (새 상태라 대화 1번·질문 1번·답 2번).
async fn post_photo(app: &axum::Router, auth: &str) -> serde_json::Value {
    let (status, _, bytes) = post_multipart(
        app,
        "/api/v1/chat/photo",
        auth,
        &[
            photo_part(),
            Part::Text {
                name: "question",
                data: "이 약 뭐야?".as_bytes(),
            },
        ],
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    serde_json::from_slice(&bytes).expect("JSON이어야 한다")
}

#[tokio::test]
async fn chat_photo_matches_fixture_over_http() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let got = post_photo(&app, &auth).await;
    assert_eq!(
        common::scrub_request_id(got),
        common::expected("chat_photo"),
        "채팅 사진 카드"
    );
}

#[tokio::test]
async fn chat_photo_card_mark_matches_fixture_over_http() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let posted = post_photo(&app, &auth).await;
    let message_id = posted["message_id"]
        .as_i64()
        .expect("카드 번호가 있어야 한다");
    let body = serde_json::json!({"used": true, "added": false});
    let req = Request::builder()
        .method("PATCH")
        .uri(format!("/api/v1/chat/photo-cards/{message_id}"))
        .header("authorization", &auth)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 64)
        .await
        .unwrap();
    let got: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON이어야 한다");
    assert_eq!(
        common::scrub_request_id(got),
        common::expected("chat_photo_cards"),
        "카드 표시"
    );
}

#[tokio::test]
async fn chat_photos_unknown_is_404() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let req = Request::builder()
        .method("GET")
        .uri("/api/v1/chat/photos/999999")
        .header("authorization", &auth)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::NOT_FOUND);
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 64)
        .await
        .unwrap();
    let got: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON이어야 한다");
    assert_eq!(
        common::scrub_request_id(got),
        common::expected("chat_photos_404"),
        "없는 사진 404"
    );
}

/// 동의 없이 사진을 올리면 건강정보 동의 403이다 (읽기 전).
#[tokio::test]
async fn chat_photo_without_consent_is_403() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = common::login_header(&state, &app, "nobody").await;
    let (status, _, bytes) =
        post_multipart(&app, "/api/v1/chat/photo", &auth, &[photo_part()]).await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
    let got: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON이어야 한다");
    assert_eq!(
        common::scrub_request_id(got),
        common::expected("chat_photo_403"),
        "동의 403"
    );
}

/// 그림이 아닌 파일을 올리면 400이다.
#[tokio::test]
async fn chat_photo_non_image_is_400() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let (status, _, bytes) = post_multipart(
        &app,
        "/api/v1/chat/photo",
        &auth,
        &[Part::File {
            name: "image",
            filename: "e.json",
            content_type: "application/json",
            data: b"{}",
        }],
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);
    let got: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON이어야 한다");
    assert_eq!(
        common::scrub_request_id(got),
        common::expected("chat_photo_400"),
        "가짜 파일 400"
    );
}

/// 카드가 없는 번호에 표시하면 404다.
#[tokio::test]
async fn chat_photo_card_missing_is_404() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    let body = serde_json::json!({"used": true});
    let req = Request::builder()
        .method("PATCH")
        .uri("/api/v1/chat/photo-cards/999999")
        .header("authorization", &auth)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::NOT_FOUND);
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 64)
        .await
        .unwrap();
    let got: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON이어야 한다");
    assert_eq!(
        common::scrub_request_id(got),
        common::expected("chat_photo_cards_404"),
        "없는 카드 404"
    );
}

#[tokio::test]
async fn chat_photo_bytes_are_served_as_jpeg() {
    let state = common::mock_state();
    let app = ufill::app::build_router(state.clone());
    let auth = agreed_header(&state, &app).await;
    post_photo(&app, &auth).await;
    // 새 상태라 사용자 말이 1번이다 (질문 1번·답 2번).
    let req = Request::builder()
        .method("GET")
        .uri("/api/v1/chat/photos/1")
        .header("authorization", &auth)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    assert_eq!(
        res.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/jpeg")
    );
    let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    assert!(!bytes.is_empty(), "줄인 사진이 있어야 한다");
}

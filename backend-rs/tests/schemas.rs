//! 스키마 19종 이식 테스트. Python `backend/app/schemas/` 정의와 대조한다.
//!
//! 파일마다 최소 1개씩: 정상 JSON 직렬화(키 이름·기본값 확인) + 검증 실패 케이스 1개.
//! 검증은 각 구조체의 `validate()` 손 검사로 둔다.
//! `cargo` 실행은 이 작업에서 금지되어 있어, 이 파일은 실행하지 않고 눈으로만 맞췄다.

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{from_value, json, to_value};

use ufill::config::DISCLAIMER;
use ufill::schemas::auth::{LoginRequest, SignupRequest};
use ufill::schemas::care_visits::{CareVisitCreate, CareVisitImportRow};
use ufill::schemas::chat::{ChatEvent, ChatMessage, ChatRequest};
use ufill::schemas::chat_history::{ConversationRename, StoredMessage};
use ufill::schemas::common::{ApiResponse, clean_days_total, clean_dispense_date};
use ufill::schemas::consents::ConsentAgreeRequest;
use ufill::schemas::date_memos::DateMemoUpsertRequest;
use ufill::schemas::drugs::{DrugIdsRequest, DrugResolveRequest, DrugSummary};
use ufill::schemas::foods::FoodsResponse;
use ufill::schemas::health::HealthResponse;
use ufill::schemas::interactions::InteractionRequest;
use ufill::schemas::medication_cautions::Caution;
use ufill::schemas::medications::{MedicationCreate, MedicationImportPdfRequest};
use ufill::schemas::ocr::{EnvelopeNameCheckRequest, OcrEnvelopeResponse};
use ufill::schemas::pharmacies::NearbyRequest;
use ufill::schemas::pill::PillIdentifyResponse;
use ufill::schemas::schedule::ScheduleRequest;
use ufill::schemas::search::{SearchHit, SearchResponse};
use ufill::schemas::summary::SummaryResponse;

#[test]
fn common_disclaimer_기본값과_날짜검사() {
    // `ApiResponse` 기본 disclaimer는 설정 문구와 한 글자도 같아야 한다.
    let body: ApiResponse = from_value(json!({})).unwrap();
    assert_eq!(body.disclaimer, DISCLAIMER);
    assert_eq!(clean_dispense_date("20260102").unwrap(), "20260102");
    assert_eq!(clean_dispense_date("").unwrap(), "");
    assert_eq!(
        clean_dispense_date("20261301").unwrap_err(),
        "존재하지 않는 날짜입니다."
    );
    assert_eq!(clean_days_total("30").unwrap(), "30");
    assert_eq!(
        clean_days_total("0").unwrap_err(),
        "총 투약일수는 1~3650 사이 숫자로 입력하세요."
    );
}

#[test]
fn auth_직렬화키와_비밀번호정책() {
    let req = SignupRequest {
        login_id: "user1".to_string(),
        password: "복잡한-비밀번호-1234!".to_string(),
        nickname: None,
    };
    req.validate().unwrap();
    let v = to_value(&req).unwrap();
    assert_eq!(v["login_id"], "user1");
    assert!(v.get("nickname").is_some());

    // 흔한 비밀번호는 길이와 별개로 막는다 (Python과 같은 문구).
    let bad = SignupRequest {
        login_id: "user1".to_string(),
        password: "password123".to_string(),
        nickname: None,
    };
    assert_eq!(
        bad.validate().unwrap_err(),
        "너무 흔한 비밀번호입니다. 다른 비밀번호를 사용하세요."
    );
    // 짧은 아이디도 막는다.
    let short = LoginRequest {
        login_id: "".to_string(),
        password: "x".to_string(),
    };
    assert!(short.validate().is_err());
}

#[test]
fn care_visits_방문일자검사() {
    // PDF 대시형 날짜는 숫자만 남기고 검사를 탄다.
    let row: CareVisitImportRow = from_value(json!({"visit_date": "2026-01-02"})).unwrap();
    row.validate().unwrap();
    let v = to_value(&row).unwrap();
    assert_eq!(v["visit_date"], "2026-01-02");
    assert_eq!(v["institution"], "");

    let bad: CareVisitImportRow = from_value(json!({"visit_date": "20261301"})).unwrap();
    assert!(bad.validate().is_err());
    // 직접 등록은 날짜가 비면 전용 문구로 막는다.
    let empty = CareVisitCreate {
        visit_date: "".to_string(),
        institution: String::new(),
        department: String::new(),
        visit_type: String::new(),
        disease_code: String::new(),
        disease_name: String::new(),
        visit_days: String::new(),
    };
    assert_eq!(empty.validate().unwrap_err(), "진찰일자를 입력하세요.");
}

#[test]
fn chat_history_제목정리와_말선택지() {
    let rename = ConversationRename {
        title: "  복용   상담 ".to_string(),
    };
    rename.validate().unwrap();
    // 비어 있으면 전용 문구로 막는다.
    let blank = ConversationRename {
        title: "   ".to_string(),
    };
    assert_eq!(blank.validate().unwrap_err(), "제목을 입력해 주세요.");

    let msg: StoredMessage = from_value(json!({
        "id": 1, "conversation_id": 2, "role": "user",
        "content": "안녕", "status": "done",
        "created_at": "2026-01-02T03:04:05"
    }))
    .unwrap();
    msg.validate().unwrap();
    let bad_role = StoredMessage {
        role: "system".to_string(),
        ..msg_clone(&msg)
    };
    assert!(bad_role.validate().is_err());
}

fn msg_clone(m: &StoredMessage) -> StoredMessage {
    m.clone()
}

#[test]
fn chat_마지막말은_사용자질문() {
    let req = ChatRequest {
        messages: vec![
            ChatMessage {
                role: "user".to_string(),
                content: "이 약 뭐야?".to_string(),
            },
            ChatMessage {
                role: "assistant".to_string(),
                content: "설명입니다.".to_string(),
            },
        ],
        drug_names: vec![],
        model: None,
    };
    assert_eq!(
        req.validate().unwrap_err(),
        "마지막 메시지는 사용자 질문이어야 합니다."
    );
    // 약 이름 20개 상한을 넘기면 막는다.
    let many = ChatRequest {
        messages: vec![ChatMessage {
            role: "user".to_string(),
            content: "질문".to_string(),
        }],
        drug_names: (0..21).map(|i| format!("약{i}")).collect(),
        model: None,
    };
    assert!(many.validate().is_err());
    // 스트림 종류 선택지도 검사한다.
    let event = ChatEvent {
        event_type: "weird".to_string(),
        message: String::new(),
        step: None,
        text: None,
        response: None,
        error: None,
    };
    assert!(event.validate().is_err());
}

#[test]
fn consents_버전길이와_기본값() {
    ConsentAgreeRequest {
        version: "v1".to_string(),
    }
    .validate()
    .unwrap();
    let bad = ConsentAgreeRequest {
        version: "".to_string(),
    };
    assert!(bad.validate().is_err());
    // 철회 응답의 `agreed` 기본값은 거짓이다.
    let v: ufill::schemas::consents::ConsentWithdrawResponse =
        from_value(json!({"key": "privacy"})).unwrap();
    assert!(!v.agreed);
    assert_eq!(v.disclaimer, DISCLAIMER);
}

#[test]
fn date_memos_본문500자상한() {
    ufill::schemas::date_memos::DateMemoUpsertRequest {
        text: "메모".to_string(),
    }
    .validate()
    .unwrap();
    let bad = DateMemoUpsertRequest {
        text: "가".repeat(501),
    };
    assert!(bad.validate().is_err());
    // 저장 응답은 `item` 없이도 열린다.
    let v: ufill::schemas::date_memos::DateMemoResponse = from_value(json!({})).unwrap();
    assert!(v.item.is_none());
    assert_eq!(v.disclaimer, DISCLAIMER);
}

#[test]
fn drugs_이름개수와_종류선택지() {
    DrugIdsRequest {
        names: vec!["타이레놀".to_string()],
    }
    .validate()
    .unwrap();
    let empty = DrugIdsRequest { names: vec![] };
    assert!(empty.validate().is_err());
    let bad_name = DrugResolveRequest {
        name: "".to_string(),
    };
    assert!(bad_name.validate().is_err());
    // 요약의 `kind` 선택지와 기본값(`ingredients` 빈 목록)을 확인한다.
    let summary: DrugSummary = from_value(json!({
        "id": 1, "kind": "human", "product_name": "예시약"
    }))
    .unwrap();
    summary.validate().unwrap();
    assert!(summary.ingredients.is_empty());
    let bad_kind = DrugSummary {
        kind: "robot".to_string(),
        ..drug_summary_rest()
    };
    assert!(bad_kind.validate().is_err());
}

fn drug_summary_rest() -> DrugSummary {
    from_value(json!({"id": 1, "kind": "human", "product_name": "예시약"})).unwrap()
}

#[test]
fn foods_키이름과_필수값() {
    let v: FoodsResponse = from_value(json!({
        "drug_id": 7,
        "items": [{"food": "술", "caution": "같이 마시지 마세요.", "source": "라벨"}]
    }))
    .unwrap();
    v.validate().unwrap();
    let out = to_value(&v).unwrap();
    assert_eq!(out["items"][0]["food"], "술");
    assert_eq!(out["disclaimer"], DISCLAIMER);
    // 필수값이 빠지면 열기 자체가 실패한다 (규칙이 없는 파일의 실패 케이스).
    assert!(from_value::<FoodsResponse>(json!({})).is_err());
}

#[test]
fn health_상태선택지() {
    let v: HealthResponse = from_value(json!({"db": "down"})).unwrap();
    v.validate().unwrap();
    assert_eq!(v.api, "up");
    assert!(v.mock_parts.is_empty());
    let bad = HealthResponse {
        disclaimer: DISCLAIMER.to_string(),
        api: "up".to_string(),
        db: "unknown".to_string(),
        mock_parts: vec![],
    };
    assert!(bad.validate().is_err());
}

#[test]
fn interactions_약2개이상() {
    InteractionRequest {
        drug_ids: vec![1, 2],
        explain: true,
    }
    .validate()
    .unwrap();
    // 기본값 `explain`은 참이다.
    let v: InteractionRequest = from_value(json!({"drug_ids": [1, 2]})).unwrap();
    assert!(v.explain);
    let one = InteractionRequest {
        drug_ids: vec![1],
        explain: true,
    };
    assert!(one.validate().is_err());
}

#[test]
fn medication_cautions_주의종류와_날짜형식() {
    let v: ufill::schemas::medication_cautions::MedicationCautionsResponse = from_value(json!({
        "first_date": "2026-01-01",
        "last_date": "2026-01-31",
        "med_count": 2,
        "cautions": [{
            "type": "same_ingredient", "title": "같은 성분",
            "cases": [{"drugs": ["약A"], "first_date": null, "last_date": null}],
            "message": "주의하세요.", "source": "DUR"
        }]
    }))
    .unwrap();
    v.validate().unwrap();
    // `date`는 Python과 같은 `YYYY-MM-DD`로 나간다.
    let out = to_value(&v).unwrap();
    assert_eq!(out["first_date"], "2026-01-01");

    let bad = Caution {
        caution_type: "weird".to_string(),
        title: String::new(),
        cases: vec![],
        message: String::new(),
        basis: String::new(),
        source: String::new(),
    };
    assert!(bad.validate().is_err());
}

#[test]
fn medications_등록조건과_pdf동의() {
    // 카탈로그 번호가 있으면 이름 없이도 된다.
    MedicationCreate {
        drug_id: Some(3),
        product_name: String::new(),
        time_slots: vec!["아침".to_string()],
        memo: None,
        dispense_date: "20260102".to_string(),
        days_total: "30".to_string(),
    }
    .validate()
    .unwrap();
    // 둘 다 없으면 전용 문구로 막는다.
    let neither = MedicationCreate {
        drug_id: None,
        product_name: "   ".to_string(),
        time_slots: vec!["아침".to_string()],
        memo: None,
        dispense_date: String::new(),
        days_total: String::new(),
    };
    assert_eq!(
        neither.validate().unwrap_err(),
        "약을 고르거나 이름을 직접 입력하세요."
    );
    // PDF 가져오기는 저장할 행과 동의가 둘 다 있어야 한다.
    let no_consent = MedicationImportPdfRequest {
        doses: vec![],
        visits: vec![],
        consent_version: String::new(),
    };
    assert_eq!(no_consent.validate().unwrap_err(), "저장할 행이 없습니다.");
}

#[test]
fn ocr_이름길이와_상태선택지() {
    EnvelopeNameCheckRequest {
        name: "타이레놀".to_string(),
    }
    .validate()
    .unwrap();
    let empty = EnvelopeNameCheckRequest {
        name: "".to_string(),
    };
    assert!(empty.validate().is_err());
    let v: OcrEnvelopeResponse = from_value(json!({
        "job_id": "abc", "status": "done", "extracted_names": ["타이레놀"]
    }))
    .unwrap();
    v.validate().unwrap();
    assert!(v.drugs.is_empty());
    assert!(v.dispense_date.is_none());
    let bad_status = OcrEnvelopeResponse {
        status: "working".to_string(),
        ..ocr_rest()
    };
    assert!(bad_status.validate().is_err());
}

fn ocr_rest() -> OcrEnvelopeResponse {
    from_value(json!({
        "job_id": "abc", "status": "done", "extracted_names": []
    }))
    .unwrap()
}

#[test]
fn pharmacies_좌표범위() {
    NearbyRequest {
        lat: 37.5,
        lng: 127.0,
        areas: vec![],
    }
    .validate()
    .unwrap();
    let out = NearbyRequest {
        lat: 0.0,
        lng: 127.0,
        areas: vec![],
    };
    assert!(out.validate().is_err());
    // 지역 12개 상한을 넘기면 막는다.
    let areas = NearbyRequest {
        lat: 37.5,
        lng: 127.0,
        areas: (0..13)
            .map(|_| ufill::schemas::pharmacies::NearbyArea {
                sido: "경기도".to_string(),
                sigungu: String::new(),
            })
            .collect(),
    };
    assert!(areas.validate().is_err());
}

#[test]
fn pill_앞면필수와_기본값() {
    let v: PillIdentifyResponse = from_value(json!({"front": {}})).unwrap();
    v.validate().unwrap();
    let out = to_value(&v).unwrap();
    assert_eq!(out["front"]["imprint"], "");
    assert!(!out["no_imprint"].as_bool().unwrap());
    // 앞면 없이는 열기 자체가 실패한다 (규칙이 없는 파일의 실패 케이스).
    assert!(from_value::<PillIdentifyResponse>(json!({})).is_err());
}

#[test]
fn schedule_약개수와_시간대() {
    assert!(ScheduleRequest { items: vec![] }.validate().is_err());
    let bad_slot = ufill::schemas::schedule::ScheduleItemInput {
        drug_name: "약".to_string(),
        time_slots: vec!["새벽".to_string()],
        dose: None,
    };
    assert!(bad_slot.validate().is_err());
    let ok = ufill::schemas::schedule::ScheduleItemInput {
        drug_name: "약".to_string(),
        time_slots: vec!["저녁".to_string()],
        dose: None,
    };
    ok.validate().unwrap();
}

#[test]
fn search_선택지와_기본맞춤방식() {
    let hit: SearchHit = from_value(json!({
        "drug_id": 1, "kind": "human", "product_name": "약",
        "section_type": "효능", "snippet": "요약", "score": 1.5, "source": "라벨"
    }))
    .unwrap();
    hit.validate().unwrap();
    // JSON 키는 Python과 같은 `match`다.
    let out = to_value(&hit).unwrap();
    assert_eq!(out["match"], "semantic");
    let bad = SearchHit {
        kind: "robot".to_string(),
        ..search_hit_rest()
    };
    assert!(bad.validate().is_err());
    // 검색 응답도 통째로 열린다.
    let resp: SearchResponse = from_value(json!({
        "query": "두통", "answer": "설명", "hits": []
    }))
    .unwrap();
    resp.validate().unwrap();
}

fn search_hit_rest() -> SearchHit {
    from_value(json!({
        "drug_id": 1, "kind": "human", "product_name": "약",
        "section_type": "효능", "snippet": "요약", "score": 1.5, "source": "라벨"
    }))
    .unwrap()
}

#[test]
fn summary_요약문1부터3줄() {
    SummaryResponse {
        disclaimer: DISCLAIMER.to_string(),
        user_id: "u".to_string(),
        med_count: 1,
        lines: vec!["잘 챙겨 드셨어요.".to_string()],
    }
    .validate()
    .unwrap();
    let empty = SummaryResponse {
        disclaimer: DISCLAIMER.to_string(),
        user_id: "u".to_string(),
        med_count: 0,
        lines: vec![],
    };
    assert!(empty.validate().is_err());
}

#[test]
fn datetime_파이썬과_같은나이브형식() {
    // Python `model_dump_json()`은 naive 일시를 `2026-01-02T03:04:05`로 낸다.
    // (`uv run python`으로 `User` 모델에서 직접 뽑아 확인함.)
    let at: DateTime<Utc> = DateTime::parse_from_rfc3339("2026-01-02T03:04:05+00:00")
        .unwrap()
        .with_timezone(&Utc);
    let memo = ufill::schemas::date_memos::DateMemo {
        id: 1,
        user_id: "u".to_string(),
        memo_date: "20260102".to_string(),
        text: "메모".to_string(),
        created_at: Some(at),
    };
    let out = to_value(&memo).unwrap();
    assert_eq!(out["created_at"], "2026-01-02T03:04:05");
    // 마이크로초가 있으면 6자리로 붙는다.
    let micro = at.with_nanosecond(123456000).expect("유효한 나노초");
    let memo2 = ufill::schemas::date_memos::DateMemo {
        created_at: Some(micro),
        ..memo_clone(&memo)
    };
    assert_eq!(
        to_value(&memo2).unwrap()["created_at"],
        "2026-01-02T03:04:05.123456"
    );
    // `date`는 양쪽 다 `YYYY-MM-DD`다.
    let day: NaiveDate = "2026-01-15".parse().unwrap();
    assert_eq!(to_value(day).unwrap(), "2026-01-15");
}

fn memo_clone(m: &ufill::schemas::date_memos::DateMemo) -> ufill::schemas::date_memos::DateMemo {
    m.clone()
}

use chrono::Timelike as _;

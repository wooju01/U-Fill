//! 공공 API 제공자 mock 경로 단위 테스트.
//!
//! 실키가 없어 실호출은 하지 않는다. mock 경로만 확인한다:
//! - 약 설명서 조회 순서·키 없을 때 건너뜀·캐시·예시 폴백.
//! - `unwrap`·`expect`는 테스트에서만 쓴다.

use std::collections::HashMap;

use ufill::config::Settings;
use ufill::providers::{drug_label, drug_safety, pharmacy, public_data};

fn mock_settings(pairs: &[(&str, &str)]) -> Settings {
    let mut vars: HashMap<String, String> = [
        (
            "DATABASE_URL",
            "postgresql+psycopg://test:test@localhost:5432/test",
        ),
        ("LLM_BASE_URL", "http://localhost:8080/v1"),
        ("JWT_SECRET_KEY", "test-only-secret"),
        ("EMBEDDING_DIM", "8"),
        ("REQUEST_TIMEOUT_SECONDS", "1"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    for (k, v) in pairs {
        vars.insert(k.to_string(), v.to_string());
    }
    Settings::from_map(&vars, false).unwrap()
}

fn all_mock() -> Settings {
    mock_settings(&[
        ("MOCK_WEB", "true"),
        ("MOCK_DRUG_DB", "true"),
        ("MOCK_PHARMACY", "true"),
    ])
}

#[test]
fn drug_label_mock_lookup_order() {
    // '감기약'이면 첫 단계에서 예시 약 하나. 앞에서 찾으면 뒤 단계는 부르지 않는다.
    let found = drug_label::MockDrugLabel::lookup("감기약 먹어도 돼?", 3, &[]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].product_name, "종합감기정 (예시)");
    assert_eq!(found[0].source, "mock 식약처");
    assert!(!found[0].section("효능").is_empty());

    // 약 이름 질문이 아니면 빈 목록 (증상 찾기로 넘어간다).
    let empty = drug_label::MockDrugLabel::lookup("두통에 먹는 약 알려줘", 3, &[]);
    assert!(empty.is_empty());

    // `max_results`를 지킨다.
    let one = drug_label::MockDrugLabel::lookup("종합감기정", 1, &[]);
    assert_eq!(one.len(), 1);
}

#[test]
fn drug_label_mock_find_by_efficacy() {
    let found = drug_label::MockDrugLabel::find_by_efficacy("졸음", 100);
    assert_eq!(found.len(), 1);
    assert!(found[0].section("효능").contains("졸음"));

    let many = drug_label::MockDrugLabel::find_by_efficacy("통", 1);
    assert_eq!(many.len(), 1);

    let none = drug_label::MockDrugLabel::find_by_efficacy("없는증상", 100);
    assert!(none.is_empty());
}

#[test]
fn drug_label_make_mock_without_key() {
    // 키가 없어도 mock 선택이면 예시를 돌려준다.
    let settings = all_mock();
    let provider = drug_label::make_drug_label(&settings);
    assert!(provider.is_mock());
}

#[tokio::test]
async fn drug_label_provider_mock_lookup() {
    let settings = all_mock();
    let provider = drug_label::make_drug_label(&settings);
    let found = provider.lookup("감기약", 3, &[]).await;
    assert!(!found.failed);
    assert_eq!(found.labels.len(), 1);

    let efficacy = provider.find_by_efficacy("두통", 100).await;
    assert_eq!(efficacy.len(), 1);
}

#[test]
fn drug_label_name_candidates_and_rank() {
    // 함량이 붙은 이름은 함량을 뺀 이름도 뒤에 넣는다.
    let candidates = drug_label::name_candidates("타이레놀정500밀리그램 먹어도 돼?");
    assert!(candidates.iter().any(|c| c.contains("타이레놀")));

    // 이름이 검색어로 시작하는 제품이 먼저 온다.
    let labels = vec![
        drug_label::DrugLabel {
            product_name: "어린이타이레놀정".to_string(),
            company_name: String::new(),
            source: String::new(),
            url: String::new(),
            sections: Vec::new(),
            prescription: false,
            item_code: String::new(),
            image_url: None,
            etc_otc: String::new(),
            narcotic: None,
            ingredients: Vec::new(),
            updated_at: None,
            cancelled: String::new(),
            cancelled_date: None,
        },
        drug_label::DrugLabel {
            product_name: "타이레놀정".to_string(),
            company_name: String::new(),
            source: String::new(),
            url: String::new(),
            sections: Vec::new(),
            prescription: false,
            item_code: String::new(),
            image_url: None,
            etc_otc: String::new(),
            narcotic: None,
            ingredients: Vec::new(),
            updated_at: None,
            cancelled: String::new(),
            cancelled_date: None,
        },
    ];
    let ranked = drug_label::rank(labels, "타이레놀");
    assert_eq!(ranked[0].product_name, "타이레놀정");
}

#[test]
fn drug_label_parse_helpers() {
    // 허가정보 성분 문자열 → 주성분 이름들.
    let names = drug_label::permit_ingredients(Some(
        "총량 : 1정 중|성분명 : 아세트아미노펜|분량 : 300|단위 : 밀리그램;총량 : 1정 중|성분명 : 카페인무첨물|분량 : 50|단위 : 밀리그램",
    ));
    assert_eq!(names, vec!["아세트아미노펜", "카페인무첨물"]);

    // e약은요 파싱: 이름·항목이 있어야 약으로 친다.
    let data = serde_json::json!({
        "body": {
            "items": [
                {
                    "itemSeq": "12345",
                    "itemName": "예시정",
                    "entpName": "예시제약",
                    "efcyQesitm": "<p>열을 내린다.</p>",
                    "seQesitm": "졸음이 올 수 있다.",
                    "updateDe": "20260101"
                },
                {"itemSeq": "999", "itemName": "", "efcyQesitm": "이름 없음"}
            ]
        }
    });
    let labels = drug_label::parse_e_drug(&data);
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].item_code, "12345");
    assert!(!labels[0].section("효능").is_empty());
    assert!(!labels[0].section("부작용").is_empty());
    assert!(labels[0].updated_at.is_some());

    // 허가정보 파싱: 허가가 끝난 약도 찾은 것으로 본다.
    let permit = serde_json::json!({
        "body": {
            "items": [
                {
                    "ITEM_NAME": "끝난정",
                    "ENTP_NAME": "예시제약",
                    "ITEM_SEQ": "777",
                    "CANCEL_NAME": "취하",
                    "CANCEL_DATE": "2024-02-07",
                    "EE_DOC_DATA": "<ARTICLE title=\"효능\">열을 내린다.</ARTICLE>"
                }
            ]
        }
    });
    let all = drug_label::parse_permit(&permit, false);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].cancelled, "취하");
    assert_eq!(all[0].cancelled_date.as_deref(), Some("20240207"));
    let alive_only = drug_label::parse_permit(&permit, true);
    assert!(alive_only.is_empty());
    let cancelled = drug_label::parse_cancelled(&permit);
    assert_eq!(cancelled.len(), 1);
    assert_eq!(cancelled[0].state, "취하");
}

#[test]
fn drug_safety_mock_paths() {
    // mock 예시 자료: 품목코드·제품명으로 찾는다.
    let found = drug_safety::MockDrugSafety::find("", "MOCK00001", "다른 이름");
    assert!(found.is_some());
    let (fact, _) = found.unwrap();
    assert_eq!(fact.product_name, "해열진통정 500mg (예시)");
    assert!(!fact.is_narcotic());

    let sleep = drug_safety::MockDrugSafety::find("", "MOCK00005", "");
    assert!(sleep.unwrap().0.is_narcotic());

    let none = drug_safety::MockDrugSafety::find("", "없음", "없는 약");
    assert!(none.is_none());

    // 기준·병용금기·효능군.
    let limits = drug_safety::MockDrugSafety::limits();
    assert_eq!(limits.len(), 2);
    assert!(limits.iter().any(|l| l.ingredient == "아세트아미노펜"));
    let taboos = drug_safety::MockDrugSafety::combo_taboos("MOCK00003");
    assert_eq!(taboos.len(), 1);
    assert!(drug_safety::MockDrugSafety::combo_taboos("MOCK00001").is_empty());
    let groups = drug_safety::MockDrugSafety::efficacy_groups("MOCK00001");
    assert_eq!(groups, vec!["해열진통제 (예시)".to_string()]);
}

#[test]
fn drug_safety_make_mock_and_missing_keys() {
    // 약 데이터가 mock이면 예시 제공자.
    let provider = drug_safety::make_drug_safety(&all_mock()).unwrap();
    assert!(provider.is_mock());

    // 실키가 없으면 501 + 기존 메시지 (실호출 아님).
    let real = mock_settings(&[]);
    let err = drug_safety::make_drug_safety(&real).unwrap_err();
    assert_eq!(err.code, "NOT_IMPLEMENTED");
    assert_eq!(err.status, 501);
    assert!(err.message.contains("DUR_API_URL"));
}

#[test]
fn drug_safety_parse_limits() {
    // 삭제된 기준은 뺀다.
    let dose = vec![serde_json::json!({
        "DEL_YN": "삭제",
        "INGR_NAME": "지운성분",
        "MAX_QTY": "100밀리그램"
    })];
    assert!(drug_safety::parse_limits(&dose, &[]).is_empty());

    // 투여기간 기준: '28일' → 28.
    let period = vec![serde_json::json!({
        "DEL_YN": "정상",
        "INGR_NAME": "예시수면성분",
        "MAX_DOSAGE_TERM": "28일"
    })];
    let limits = drug_safety::parse_limits(&[], &period);
    assert_eq!(limits.len(), 1);
    assert_eq!(limits[0].days, 28);
}

#[test]
fn public_data_mock_catalog() {
    // 건강기능식품은 예시 데이터만 쓴다 (실제 공공 API 연동 없음).
    let settings = all_mock();
    let catalog = public_data::make_public_data(&settings);
    assert_eq!(catalog.search_drugs("supplement", "").len(), 2);
    assert!(catalog.get_drug(21).is_some());
    assert!(catalog.get_drug(999).is_none());
    assert_eq!(catalog.get_dur_rules().len(), 2);
}

#[test]
fn public_data_pill_id_mock() {
    // 낱알식별 mock: 예시 알약 4개를 한 페이지로 준다.
    let client = public_data::pill_id::make_pill_id_client(&all_mock());
    assert!(client.is_mock());
}

#[tokio::test]
async fn public_data_pill_id_mock_fetch() {
    let client = public_data::pill_id::make_pill_id_client(&all_mock());
    let (total, first) = client.fetch_page(1, 500).await.unwrap();
    assert_eq!(total, 4);
    assert_eq!(first.len(), 4);
    let (_, second) = client.fetch_page(2, 500).await.unwrap();
    assert!(second.is_empty());
}

#[test]
fn public_data_pill_id_needs_key_without_mock() {
    // mock이 꺼져도 키가 없으면 예시 알약.
    let settings = mock_settings(&[("MOCK_DRUG_DB", "false")]);
    assert!(public_data::pill_id::make_pill_id_client(&settings).is_mock());
}

#[test]
fn public_data_animal_helpers() {
    // odik 최신 자료인지 가른다.
    let latest = public_data::animal::AnimalApiClient::new(
        "https://api.odcloud.kr/api",
        "15112723/v1/uddi:xxx",
        "키",
        1.0,
    );
    assert!(latest.is_latest());
    let old =
        public_data::animal::AnimalApiClient::new("https://api.odcloud.kr/api", "", "키", 1.0);
    assert!(!old.is_latest());

    // CSV 한 행 → 약. 의료기기는 버린다.
    let row: HashMap<String, String> = [
        ("용도", "동물용의약품"),
        ("허가번호", "002-003"),
        ("업종", "수입"),
        ("품목명", "예시구충정"),
        ("성분명(국문)", "이버멕틴"),
        ("성분명(영문)", "Ivermectin"),
        ("허가일", "2023-01-15"),
        ("업체명", "예시제약"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let drug = public_data::animal::parse_row(&row).unwrap();
    assert_eq!(drug.item_code, "AN-P-I-002-003");
    assert_eq!(drug.ingredients, vec!["이버멕틴(Ivermectin)".to_string()]);

    let device: HashMap<String, String> = [
        ("용도", "동물용의료기기"),
        ("품목명", "엑스선"),
        ("허가번호", "1"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    assert!(public_data::animal::parse_row(&device).is_none());

    // 같은 코드가 두 번 나오면 앞의 것을 쓴다.
    let csv = "용도,허가번호,업종,품목명,성분명(국문),성분명(영문),허가일,업체명\n\
               동물용의약품,001,제조,첫약,성분A,,2023-01-01,A\n\
               동물용의약품,001,제조,둘약,성분B,,2023-01-02,B\n";
    let drugs = public_data::animal::parse_csv_text(csv, Some(public_data::animal::LISTED));
    assert_eq!(drugs.len(), 1);
    assert_eq!(drugs[0].product_name, "첫약");
    assert_eq!(
        drugs[0].permit_status.as_deref(),
        Some(public_data::animal::LISTED)
    );
}

#[test]
fn public_data_dur_helpers() {
    // 품목 문자열 → 성분 이름들.
    let names = public_data::dur::parse_ingredients(
        "에페드린염산염,,40,밀리그램,KP/카페인,,50,밀리그램,KP/에페드린염산염,,40,밀리그램,KP",
    );
    assert_eq!(names, vec!["에페드린염산염", "카페인"]);

    // 약효 분류 번호를 뗀다.
    assert_eq!(
        public_data::dur::parse_class_name("[222]진해거담제").as_deref(),
        Some("진해거담제")
    );
    assert!(public_data::dur::parse_class_name("").is_none());

    // 병용금기는 상대 성분·사유별로 묶는다.
    let rows = vec![
        serde_json::json!({"MIXTURE_INGR_KOR_NAME": "아스피린", "MIXTURE_INGR_ENG_NAME": "Aspirin", "PROHBT_CONTENT": "출혈", "MIXTURE_ITEM_NAME": "제품A"}),
        serde_json::json!({"MIXTURE_INGR_KOR_NAME": "아스피린", "MIXTURE_INGR_ENG_NAME": "Aspirin", "PROHBT_CONTENT": "출혈", "MIXTURE_ITEM_NAME": "제품B"}),
        serde_json::json!({"MIXTURE_INGR_KOR_NAME": "", "PROHBT_CONTENT": "이름 없음", "MIXTURE_ITEM_NAME": "제품C"}),
    ];
    let grouped = public_data::dur::group_combo_taboos(&rows);
    assert_eq!(grouped.len(), 1);
    assert_eq!(grouped[0].products.len(), 2);
}

#[test]
fn public_data_make_clients_need_keys() {
    // 실키가 없으면 만들 때 501·500 오류로 알린다 (호출하지 않는다).
    let settings = mock_settings(&[]);
    assert!(public_data::e_drug::make_e_drug_client(&settings).is_err());
    assert!(public_data::dur::make_dur_client(&settings).is_err());
}

#[test]
fn pharmacy_parse_helpers() {
    // 시각 '900' → '0900', 이상하면 빈 글자.
    assert_eq!(pharmacy::hhmm("900"), "0900");
    assert_eq!(pharmacy::hhmm("1900"), "1900");
    assert_eq!(pharmacy::hhmm(""), "");
    assert_eq!(pharmacy::hhmm("1960"), "");

    // 정상 XML → item 목록.
    let xml = "<response><body><items>\
        <item><hpid>P1</hpid><dutyName>열린약국</dutyName><dutyAddr>서울</dutyAddr>\
        <dutyTel1>02-1</dutyTel1><latitude>37.5</latitude><longitude>127.0</longitude>\
        <startTime>900</startTime><endTime>1900</endTime></item>\
        <item><hpid></hpid><dutyName>이름없음</dutyName></item>\
        </items><resultCode>00</resultCode></body></response>";
    let items = pharmacy::parse_items(xml, "약국").unwrap();
    assert_eq!(items.len(), 2);
    let place = pharmacy::to_pharmacy(&items[0]).unwrap();
    assert_eq!(place.open_time, "0900");
    assert_eq!(place.close_time, "1900");
    // 번호가 없으면 버린다.
    assert!(pharmacy::to_pharmacy(&items[1]).is_none());

    // 활용신청 전 키(20)는 예시 폴백 신호.
    let denied = "<response><returnReasonCode>20</returnReasonCode></response>";
    assert_eq!(
        pharmacy::parse_items(denied, "약국").unwrap_err().code,
        "PHARMACY_KEY_NOT_READY"
    );

    // 지역 목록 → 요일별 시간 포함.
    let mut row: HashMap<String, String> = HashMap::new();
    row.insert("hpid".to_string(), "A1".to_string());
    row.insert("dutyName".to_string(), "지역약국".to_string());
    row.insert("wgs84Lat".to_string(), "37.5".to_string());
    row.insert("wgs84Lon".to_string(), "127.0".to_string());
    row.insert("dutyTime1s".to_string(), "0900".to_string());
    row.insert("dutyTime1c".to_string(), "1900".to_string());
    let area = pharmacy::to_area_place(&row).unwrap();
    assert_eq!(area.hours.len(), 1);
    assert_eq!(area.hours[0].day, 1);
}

#[tokio::test]
async fn pharmacy_mock_finder_and_cache() {
    // mock이면 늘 예시. 같은 좌표 조회는 캐시에서 같이 쓴다 (TTL 300초).
    let settings = all_mock();
    let finder = pharmacy::make_pharmacy_finder(&settings, pharmacy::PlaceKind::Pharmacy);
    assert!(finder.is_mock());

    let first = finder.nearby(37.5, 127.0, 3, &[]).await.unwrap();
    assert!(first.is_sample);
    assert_eq!(first.items.len(), 3);
    assert!(first.items.iter().all(|p| p.name.contains("(예시)")));

    let second = finder.nearby(37.5004, 127.0004, 3, &[]).await.unwrap();
    assert_eq!(second.items.len(), first.items.len());
    assert_eq!(second.items[0].id, first.items[0].id);

    // 예시 번호는 예시 상세로 (활용신청 전에도 화면이 동작하게).
    let detail = finder.detail("MOCK0001").await.unwrap();
    assert!(detail.is_sample);
    assert!(detail.item.is_some());
    let missing = finder.detail("MOCK9999").await.unwrap();
    assert!(missing.item.is_none());

    // 병원은 다른 예시 번호를 쓴다.
    let hospital = pharmacy::make_pharmacy_finder(&settings, pharmacy::PlaceKind::Hospital);
    let found = hospital.nearby(37.5, 127.0, 10, &[]).await.unwrap();
    assert!(found.is_sample);
    assert!(found.items.iter().all(|p| p.id.starts_with("MOCKH")));
}

#[tokio::test]
async fn pharmacy_areas_fallback_to_nearby_sample() {
    // 예시는 지역 목록을 모르므로 위치 둘레 예시로 대신한다.
    let settings = all_mock();
    let finder = pharmacy::make_pharmacy_finder(&settings, pharmacy::PlaceKind::Pharmacy);
    let areas = vec![("경기도".to_string(), "화성시".to_string())];
    let found = finder.nearby(37.5, 127.0, 3, &areas).await.unwrap();
    assert!(found.is_sample);
    assert_eq!(found.items.len(), 3);
}

#[test]
fn pharmacy_cache_ttl_and_limit() {
    // 같은 키는 TTL 안에 기억하고, 개수가 넘치면 앞에서부터 버린다.
    let cache: pharmacy::PharmacyCache<Vec<String>> = pharmacy::PharmacyCache::new(300.0, 2);
    assert!(cache.get("없음").is_none());
    cache.put("a".to_string(), vec!["1".to_string()]);
    cache.put("b".to_string(), vec!["2".to_string()]);
    assert!(cache.get("a").is_some());
    cache.put("c".to_string(), vec!["3".to_string()]);
    assert_eq!(cache.get("a"), None);
    assert!(cache.get("c").is_some());

    // 지역 캐시는 6시간·40개.
    assert_eq!(pharmacy::AREA_TTL_SECONDS, 6.0 * 3600.0);
    assert_eq!(pharmacy::AREA_CACHE_MAX_ITEMS, 40);
}

// 스텁 공공 API: 받는 요청을 세고 정해진 본문을 돌려준다 (loopback만, 외부망 없음).
fn stub_api(body: String) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{Read, Write};
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls_in = calls.clone();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("스텁 서버를 열어야 한다");
    let url = format!(
        "http://{}",
        listener.local_addr().expect("주소가 있어야 한다")
    );
    std::thread::spawn(move || {
        for stream in listener.incoming().take(8) {
            let mut stream = match stream {
                Ok(s) => s,
                Err(_) => continue,
            };
            let mut buf = vec![0u8; 4096];
            if stream.read(&mut buf).is_err() {
                continue;
            }
            calls_in.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body,
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    (url, calls)
}

fn dur_client(url: &str) -> public_data::dur::DurApiClient {
    public_data::dur::DurApiClient::new(url, "k", 5.0, 1).expect("DUR 클라이언트")
}

#[tokio::test]
async fn etc_otc_prefers_permit_then_dur() {
    // Python test_etc_otc_fill.py와 같은 계약: 허가정보 → 없으면 DUR, 둘 다 없으면 None.
    let (permit_url, permit_calls) = stub_api(
        r#"{"body": {"items": [{"ITEM_SEQ": "1", "ETC_OTC_CODE": "일반의약품"}]}}"#.to_string(),
    );
    let (dur_url, dur_calls) = stub_api(
        r#"{"header": {"resultCode": "00"}, "body": {"totalCount": 1, "items": [{"ITEM_SEQ": "1", "ETC_OTC_CODE": "전문의약품"}]}}"#
            .to_string(),
    );
    let label = drug_label::MfdsDrugLabel::new(
        "http://e",
        &permit_url,
        "key",
        5.0,
        Some(dur_client(&dur_url)),
    );
    // 허가정보에서 찾으면 DUR은 부르지 않는다.
    assert_eq!(label.etc_otc_of("1").await.as_deref(), Some("일반의약품"));
    assert_eq!(dur_calls.load(std::sync::atomic::Ordering::SeqCst), 0);

    // 허가정보에 없으면 DUR에서 찾는다.
    let (empty_url, _) = stub_api(r#"{"body": {"items": []}}"#.to_string());
    let label = drug_label::MfdsDrugLabel::new(
        "http://e",
        &empty_url,
        "key",
        5.0,
        Some(dur_client(&dur_url)),
    );
    assert_eq!(label.etc_otc_of("1").await.as_deref(), Some("전문의약품"));

    // 다른 품목번호 행은 무시하고 DUR로 넘어간다.
    let (other_url, _) = stub_api(
        r#"{"body": {"items": [{"ITEM_SEQ": "2", "ETC_OTC_CODE": "전문의약품"}]}}"#.to_string(),
    );
    let label = drug_label::MfdsDrugLabel::new(
        "http://e",
        &other_url,
        "key",
        5.0,
        Some(dur_client(&dur_url)),
    );
    assert_eq!(label.etc_otc_of("1").await.as_deref(), Some("전문의약품"));

    // 둘 다 없으면 None (짐작하지 않음).
    let (dur_empty_url, _) = stub_api(
        r#"{"header": {"resultCode": "00"}, "body": {"totalCount": 0, "items": []}}"#.to_string(),
    );
    let label = drug_label::MfdsDrugLabel::new(
        "http://e",
        &empty_url,
        "key",
        5.0,
        Some(dur_client(&dur_empty_url)),
    );
    assert_eq!(label.etc_otc_of("1").await, None);
    // DUR 없이도 None.
    let label = drug_label::MfdsDrugLabel::new("http://e", &empty_url, "key", 5.0, None);
    assert_eq!(label.etc_otc_of("1").await, None);
    // 키·번호 없으면 호출 없이 None.
    let label = drug_label::MfdsDrugLabel::new("http://e", &permit_url, "", 5.0, None);
    assert_eq!(label.etc_otc_of("1").await, None);
    assert_eq!(label.etc_otc_of("").await, None);
    assert!(
        permit_calls.load(std::sync::atomic::Ordering::SeqCst) >= 1,
        "허가정보를 실제로 불렀어야 한다"
    );
}

#[tokio::test]
async fn dur_fetch_etc_otc_matches_empty_seq_rule() {
    // 품목번호가 비어 있는 행도 일치로 본다 (Python과 같음).
    let (url, _) = stub_api(
        r#"{"header": {"resultCode": "00"}, "body": {"totalCount": 1, "items": [{"ITEM_SEQ": "", "ETC_OTC_CODE": "일반의약품"}]}}"#
            .to_string(),
    );
    assert_eq!(
        dur_client(&url).fetch_etc_otc("9").await.unwrap(),
        "일반의약품"
    );
}

//! 7단계 알약·채팅사진 서비스 테스트: `test_pill_photo.py`·`test_chat_photo.py` 케이스 이식.
//!
//! 점수·후보·재수집 판단·이름 후보·제형 판정을 서비스 수준에서 확인한다.
//! API 라우터·실제 HTTP·이미지 크기 맞추기는 8단계 이후 통합 때 확인한다 (아래 보고 참조).

use std::collections::HashMap;

use chrono::{TimeZone, Utc};
use serde_json::json;

use ufill::errors::AppError;
use ufill::providers::public_data::pill_id::{MockPillIdClient, to_identity};
use ufill::providers::vision::{Vision, to_look};
use ufill::repositories::pill_identities::InMemoryPillIdentitiesRepository;
use ufill::rules::pill_match::{Look, Pill, needs_refresh, score_pill};
use ufill::schemas::ocr::{EnvelopeDrug, OcrEnvelopeResponse};
use ufill::schemas::pill::{PillIdentity, PillLook};
use ufill::services::chat_photo::{
    ask_name, drug_name_candidates, find_photo_drugs, from_envelope,
};
use ufill::services::pill_photo::{
    LOOK_LIMIT, PAGE_ROWS, PillIdFetch, PillPhotoRepo, TOP_N, build_response, find_candidates,
    identify_pill, refresh_all,
};

// ---------- 시험용 만들기 ----------

/// 시험용 낱알식별 정보 한 건 (빈칸은 빈 글).
fn pill(
    seq: &str,
    name: &str,
    print_front: &str,
    shape: &str,
    color: &str,
    form: &str,
) -> PillIdentity {
    PillIdentity {
        item_seq: seq.to_string(),
        item_name: name.to_string(),
        entp_name: String::new(),
        print_front: print_front.to_string(),
        print_back: String::new(),
        drug_shape: shape.to_string(),
        color_front: color.to_string(),
        color_back: String::new(),
        line_front: String::new(),
        line_back: String::new(),
        form_name: form.to_string(),
        chart: String::new(),
        image_url: String::new(),
        etc_otc: String::new(),
        class_name: String::new(),
        change_date: String::new(),
    }
}

fn lines(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// 시험용 봉투 분석 결과 (약들만).
fn envelope(drugs: Vec<EnvelopeDrug>) -> OcrEnvelopeResponse {
    OcrEnvelopeResponse {
        disclaimer: String::new(),
        job_id: "j".to_string(),
        status: "done".to_string(),
        extracted_names: Vec::new(),
        drugs,
        lines: Vec::new(),
        line_marks: Vec::new(),
        dispense_date: None,
    }
}

// ---------- 규칙 (test_pill_photo.py의 점수 케이스) ----------

#[test]
fn score_full_match_is_100() {
    let pill = Pill {
        print_front: "YH".to_string(),
        print_back: "LT".to_string(),
        drug_shape: "원형".to_string(),
        color_front: "노랑".to_string(),
        form_name: "필름코팅정".to_string(),
        ..Default::default()
    };
    let m = score_pill(
        &Look {
            imprint: "YH".to_string(),
            shape: "원형".to_string(),
            color: "노랑".to_string(),
            line: "없음".to_string(),
            form: "정제".to_string(),
        },
        Some(&Look {
            imprint: "LT".to_string(),
            shape: "원형".to_string(),
            color: "노랑".to_string(),
            line: "없음".to_string(),
            form: "정제".to_string(),
        }),
        &pill,
    );
    assert_eq!(m.score, 100);
    assert!(m.matched.contains(&"각인".to_string()));
}

#[test]
fn score_handles_flipped_sides() {
    // 앞뒤를 바꿔 찍어도 각인이 맞는다.
    let pill = Pill {
        print_front: "YH".to_string(),
        print_back: "LT".to_string(),
        ..Default::default()
    };
    let m = score_pill(
        &Look {
            imprint: "LT".to_string(),
            ..Default::default()
        },
        Some(&Look {
            imprint: "YH".to_string(),
            ..Default::default()
        }),
        &pill,
    );
    assert_eq!(m.matched, vec!["각인".to_string()]);
    // 한 면만 찍었으면 앞·뒤 중 닮은 쪽
    let one = score_pill(
        &Look {
            imprint: "LT".to_string(),
            ..Default::default()
        },
        None,
        &pill,
    );
    assert_eq!(one.score, 60);
}

#[test]
fn score_unread_fields_are_not_different() {
    let m = score_pill(
        &Look {
            imprint: "YH".to_string(),
            ..Default::default()
        },
        None,
        &Pill {
            print_front: "YH".to_string(),
            drug_shape: "원형".to_string(),
            color_front: "노랑".to_string(),
            ..Default::default()
        },
    );
    assert!(m.different.is_empty());
}

#[test]
fn wrong_shape_lowers_score_but_keeps_candidate() {
    let m = score_pill(
        &Look {
            imprint: "YH".to_string(),
            shape: "타원형".to_string(),
            color: "노랑".to_string(),
            ..Default::default()
        },
        None,
        &Pill {
            print_front: "YH".to_string(),
            drug_shape: "원형".to_string(),
            color_front: "노랑".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(m.score, 75);
    assert!(m.different.contains(&"모양".to_string()));
}

#[test]
fn capsule_kind_and_oval_oblong_are_not_told_apart() {
    // AI가 연질캡슐을 경질캡슐·장방형으로 읽어도 모양·제형이 맞는다 (실측: 맥시부펜콜드연질캡슐 MXD).
    let pill = Pill {
        print_front: "MXD".to_string(),
        drug_shape: "타원형".to_string(),
        color_front: "주황, 투명".to_string(),
        form_name: "연질캡슐제, 액상".to_string(),
        ..Default::default()
    };
    let m = score_pill(
        &Look {
            imprint: "MXD".to_string(),
            shape: "장방형".to_string(),
            color: "주황".to_string(),
            line: "없음".to_string(),
            form: "경질캡슐".to_string(),
        },
        None,
        &pill,
    );
    assert_eq!(m.score, 100);
    assert!(m.different.is_empty());
    // 정제끼리 타원형·장방형은 '비슷한 모양'으로 모양 점수 절반 (각인 60 + 절반 7.5 + 제형 5 = 72).
    let tablet = Pill {
        print_front: "MXD".to_string(),
        drug_shape: "장방형".to_string(),
        form_name: "필름코팅정".to_string(),
        ..Default::default()
    };
    let near = score_pill(
        &Look {
            imprint: "MXD".to_string(),
            shape: "타원형".to_string(),
            form: "정제".to_string(),
            ..Default::default()
        },
        None,
        &tablet,
    );
    assert_eq!(near.score, 72);
    assert!(!near.matched.contains(&"모양".to_string()));
    assert!(!near.different.contains(&"모양".to_string()));
    // 원형은 여전히 다른 모양이다.
    let strict = score_pill(
        &Look {
            imprint: "MXD".to_string(),
            shape: "원형".to_string(),
            form: "정제".to_string(),
            ..Default::default()
        },
        None,
        &tablet,
    );
    assert!(strict.different.contains(&"모양".to_string()));
    // 캡슐 사진이 정제와 견줘지면 타원형·장방형을 같게 보지 않는다
    let oval_tablet = Pill {
        print_front: "MXD".to_string(),
        drug_shape: "타원형".to_string(),
        form_name: "필름코팅정".to_string(),
        ..Default::default()
    };
    let mixed = score_pill(
        &Look {
            imprint: "MXD".to_string(),
            shape: "장방형".to_string(),
            form: "연질캡슐".to_string(),
            ..Default::default()
        },
        None,
        &oval_tablet,
    );
    assert!(mixed.different.contains(&"모양".to_string()));
}

#[test]
fn no_imprint_photo_gets_no_imprint_points() {
    // 각인을 못 읽은 사진은 각인 없는 약이라도 각인 점수를 주지 않는다 (최고 40점).
    let m = score_pill(
        &Look {
            shape: "원형".to_string(),
            color: "하양".to_string(),
            ..Default::default()
        },
        None,
        &Pill {
            drug_shape: "원형".to_string(),
            color_front: "하양".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(m.score, 30);
    assert!(!m.matched.contains(&"각인".to_string()));
    assert!(!m.different.contains(&"각인".to_string()));
}

#[test]
fn needs_refresh_cases() {
    assert!(needs_refresh(None, None, true)); // 후보 없음, 받은 적 없음
    assert!(needs_refresh(Some(50), Some(8.0), true));
    assert!(!needs_refresh(Some(50), Some(3.0), true)); // 7일 안
    assert!(!needs_refresh(Some(80), Some(30.0), true)); // 점수 높음
    assert!(!needs_refresh(Some(30), Some(30.0), false)); // 각인 없는 사진은 자료가 있으면 다시 받지 않음
    assert!(needs_refresh(Some(30), None, false));
}

// ---------- 후보 찾기 ----------

#[test]
fn find_candidates_by_imprint_ignores_shape_filter() {
    // 각인을 읽었으면 모양이 틀려도 후보에 남는다 (사용자 결정: 점수만).
    let repo = InMemoryPillIdentitiesRepository::with_seed(vec![
        pill("1", "가", "AB", "원형", "하양", ""),
        pill("2", "나", "ZZ", "타원형", "하양", ""),
    ]);
    let (found, no_imprint) = find_candidates(
        &repo,
        &PillLook {
            imprint: "AB".to_string(),
            shape: "타원형".to_string(),
            color: "하양".to_string(),
            ..Default::default()
        },
        None,
    );
    assert!(!no_imprint);
    assert_eq!(
        found
            .iter()
            .map(|c| c.item_seq.as_str())
            .collect::<Vec<_>>(),
        vec!["1"]
    );
}

#[test]
fn find_candidates_without_imprint_filters_by_look() {
    let repo = InMemoryPillIdentitiesRepository::with_seed(vec![
        pill("1", "가", "", "원형", "하양", ""),
        pill("2", "나", "", "원형", "노랑", ""),
    ]);
    let (found, no_imprint) = find_candidates(
        &repo,
        &PillLook {
            shape: "원형".to_string(),
            color: "하양".to_string(),
            ..Default::default()
        },
        None,
    );
    assert!(no_imprint);
    assert_eq!(
        found
            .iter()
            .map(|c| c.item_seq.as_str())
            .collect::<Vec<_>>(),
        vec!["1"]
    );
    // 모양도 색도 못 읽으면 후보 없음
    assert!(
        find_candidates(&repo, &PillLook::default(), None)
            .0
            .is_empty()
    );
}

#[test]
fn find_candidates_without_imprint_capsule_includes_both_shapes() {
    let repo = InMemoryPillIdentitiesRepository::with_seed(vec![
        pill("1", "가", "", "타원형", "주황", "연질캡슐제"),
        pill("2", "나", "", "장방형", "주황", "경질캡슐제"),
        pill("3", "다", "", "원형", "주황", "연질캡슐제"),
    ]);
    let (found, _) = find_candidates(
        &repo,
        &PillLook {
            shape: "장방형".to_string(),
            color: "주황".to_string(),
            form: "경질캡슐".to_string(),
            ..Default::default()
        },
        None,
    );
    let mut seqs: Vec<&str> = found.iter().map(|c| c.item_seq.as_str()).collect();
    seqs.sort();
    assert_eq!(seqs, vec!["1", "2"]);
}

#[test]
fn candidates_are_top_five_by_score_then_name() {
    // 후보는 점수 내림차순·이름 오름차순으로 5개까지.
    assert_eq!(TOP_N, 5);
    assert_eq!(LOOK_LIMIT, 6000);
    assert_eq!(PAGE_ROWS, 500);
    let repo = InMemoryPillIdentitiesRepository::with_seed(
        (0..8)
            .map(|i| {
                pill(
                    &format!("{i}"),
                    &format!("약{i:02}"),
                    "같은각인",
                    "원형",
                    "하양",
                    "나정",
                )
            })
            .collect(),
    );
    let (found, _) = find_candidates(
        &repo,
        &PillLook {
            imprint: "같은각인".to_string(),
            shape: "원형".to_string(),
            color: "하양".to_string(),
            ..Default::default()
        },
        None,
    );
    assert_eq!(found.len(), 5);
    let names: Vec<&str> = found.iter().map(|c| c.item_name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
}

// ---------- 재수집 판단·전체 받기 ----------

#[test]
fn build_response_sets_refreshing_and_empty() {
    let now = Utc.with_ymd_and_hms(2026, 12, 21, 12, 0, 0).unwrap();
    let old = Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap();
    // 점수가 낮고 7일이 지났으면 뒤에서 다시 받는다.
    let res = build_response(
        PillLook::default(),
        None,
        Vec::new(),
        false,
        10,
        Some(old),
        now,
        true,
    );
    assert!(res.refreshing);
    assert!(!res.empty_data);
    // 부른 쪽이 막으면 다시 받지 않는다.
    let blocked = build_response(
        PillLook::default(),
        None,
        Vec::new(),
        false,
        10,
        Some(old),
        now,
        false,
    );
    assert!(!blocked.refreshing);
    // 자료가 하나도 없으면 비어 있다고 알린다.
    let empty = build_response(
        PillLook::default(),
        None,
        Vec::new(),
        true,
        0,
        None,
        now,
        true,
    );
    assert!(empty.empty_data);
    assert!(empty.refreshing);
}

#[tokio::test]
async fn identify_mock_vision_finds_example_pill() {
    // 예시 알약 4개에 mock 비전(해열진통정 앞면)을 견준다.
    let (_, seed) = MockPillIdClient::fetch_page(1, 100);
    let repo = InMemoryPillIdentitiesRepository::with_seed(seed);
    let now = Utc.with_ymd_and_hms(2026, 12, 21, 12, 0, 0).unwrap();
    let res = identify_pill(&Vision::Mock, &repo, b"fake-front", None, now, false)
        .await
        .expect("판별 실패");
    assert_eq!(res.front.imprint, "EX");
    assert!(res.back.is_none());
    assert!(!res.no_imprint);
    assert_eq!(res.candidates[0].item_name, "해열진통정 500mg (예시)");
    assert_eq!(res.candidates[0].score, 100);
    assert!(!res.refreshing); // mock이면 다시 받지 않는다
    assert!(!res.empty_data);
}

/// 시험용 낱알식별 클라이언트 (쪽마다 정한 약을 준다).
struct FakePillId {
    total: i64,
    pages: HashMap<i64, Vec<PillIdentity>>,
}

impl PillIdFetch for FakePillId {
    async fn fetch_pill_page(
        &self,
        page: i64,
        _rows: i64,
    ) -> Result<(i64, Vec<PillIdentity>), AppError> {
        Ok((
            self.total,
            self.pages.get(&page).cloned().unwrap_or_default(),
        ))
    }
}

#[tokio::test]
async fn refresh_all_pages_and_upserts() {
    let mut pages = HashMap::new();
    pages.insert(
        1,
        vec![
            pill("1", "가", "", "", "", ""),
            pill("2", "나", "", "", "", ""),
        ],
    );
    pages.insert(2, vec![pill("2", "나 바뀜", "", "", "", "")]);
    let repo = InMemoryPillIdentitiesRepository::new();
    let saved = refresh_all(&FakePillId { total: 3, pages }, &repo, 2, 1)
        .await
        .expect("전체 받기 실패");
    assert_eq!(saved, 3);
    assert_eq!(repo.stored_count(), 2);
    assert!(repo.refreshed_at().is_some());
    let names: Vec<String> = repo
        .look_candidates(&[], &[], i64::MAX)
        .iter()
        .map(|p| p.item_name.clone())
        .collect();
    assert!(names.contains(&"가".to_string()));
    assert!(names.contains(&"나 바뀜".to_string()));
}

// ---------- 식약처·비전 JSON 읽기 (test_pill_photo.py 외부 연동 케이스 중 순수 부분) ----------

#[test]
fn pill_id_to_identity_drops_missing_seq() {
    let item = json!({"ITEM_SEQ": "200808877", "ITEM_NAME": "예시정", "PRINT_FRONT": "YH", "PRINT_BACK": None::<&str>,
            "DRUG_SHAPE": "원형", "COLOR_CLASS1": "노랑", "FORM_CODE_NAME": "필름코팅정"});
    let pill = to_identity(&item).expect("식별 정보 없음");
    assert_eq!(pill.print_front, "YH");
    assert_eq!(pill.print_back, "");
    assert!(to_identity(&json!({"ITEM_NAME": "번호 없음"})).is_none());
}

#[test]
fn qwen_to_look_maps_english_and_drops_unknown_values() {
    // 영어 값을 식약처 한국어 이름으로 바꾸고, 목록 밖 값(gold)은 버린다.
    let look = to_look(&json!({"form": "soft capsule", "shape": "oval",
        "colors": ["yellow", "gold"], "imprint": " MODC ", "score_line": "none"}));
    assert_eq!(look.imprint, "MODC");
    assert_eq!(look.shape, "타원형");
    assert_eq!(look.color, "노랑");
    assert_eq!(look.line, "없음");
    assert_eq!(look.form, "연질캡슐");
    assert_eq!(to_look(&json!({"shape": "star"})).shape, "");
    // AI가 읽은 모양을 덮어쓰지 않는다 (캡슐 모양은 점수 매길 때 맞춤).
    assert_eq!(
        to_look(&json!({"form": "hard capsule", "shape": "oval"})).shape,
        "타원형"
    );
}

// ---------- 채팅 사진 글자 규칙 (test_chat_photo.py) ----------

#[test]
fn candidates_cut_dose_and_skip_non_drug_lines() {
    let found = drug_name_candidates(&lines(&[
        "예시약국 복약안내",
        "환자 성명 홍길동",
        "타이레놀정500mg 1일 3회",
        "판콜에이내복액 30ml",
        "프라네어캡슐(프란루카스트수화물) 1일 2회",
        "식후 30분",
        "아침 저녁",
        "타이레놀정500mg 1일 3회", // 같은 약은 한 번만
    ]));
    assert_eq!(
        found,
        vec!["타이레놀정500mg", "판콜에이내복액", "프라네어캡슐"]
    );
}

#[test]
fn candidates_read_envelope_table_cells() {
    // Surya는 표 칸을 ' | '로 잇고, 그림을 보고 영어 설명 줄을 지어내기도 한다.
    let found = drug_name_candidates(&lines(&[
        "환자정보 : 홍길동",
        "약품명 | 투약량 | 횟수 | 일수",
        "세브론캡슐 | 1 | 3 | 5",
        "레보프라이드정 | 1 | 3 | 5",
        "An illustration showing a white round tablet",
    ]));
    assert_eq!(found, vec!["세브론캡슐", "레보프라이드정"]);
}

#[test]
fn candidates_prefer_strength_name_over_plain_name() {
    // 약 상자에는 같은 이름이 여러 번 있다: 함량이 붙은 이름이 있으면 함량 없는 같은 이름은 뺀다.
    let found = drug_name_candidates(&lines(&["타이레놀정 500mg", "타이레놀정"]));
    assert_eq!(found, vec!["타이레놀정500mg"]);
}

#[test]
fn ask_name_drops_ingredient_in_parentheses() {
    assert_eq!(ask_name("프라네어캡슐(프란루카스트수화물)"), "프라네어캡슐");
}

#[test]
fn photo_uses_envelope_analysis_result() {
    // 약 봉투 분석(F05) 결과를 채팅 확인 카드로: 확인됨·제안·흐린 글자·잘린 이름.
    let result = envelope(vec![
        EnvelopeDrug {
            name: Some("탁센400이부프로펜연질캡슐".to_string()),
            verified: true,
            ..Default::default()
        },
        EnvelopeDrug {
            name: Some("타이레놀정500밀리그람".to_string()),
            suggestions: vec![
                "타이레놀정500밀리그람(아세트아미노펜)".to_string(),
                "우먼스타이레놀정".to_string(),
            ],
            ..Default::default()
        },
        EnvelopeDrug {
            unclear: true,
            read_text: Some("자?토정10밀리그램".to_string()),
            suggestions: vec!["자렐토정10밀리그램(리바록사반)".to_string()],
            ..Default::default()
        },
        EnvelopeDrug {
            name: Some("울트라셋이알세미".to_string()),
            truncated: true,
            verified: true,
            ..Default::default()
        },
    ]);
    let drugs = find_photo_drugs(b"x", |_| result.clone());
    assert!(drugs[0].confirmed && drugs[0].source.as_deref() == Some("우리 약 정보"));
    assert_eq!(drugs[0].name.as_deref(), Some("탁센400이부프로펜연질캡슐"));
    assert!(!drugs[1].confirmed);
    assert_eq!(
        drugs[1].suggestions,
        vec![
            "타이레놀정500밀리그람(아세트아미노펜)".to_string(),
            "우먼스타이레놀정".to_string(),
        ]
    );
    assert!(drugs[2].unclear);
    assert_eq!(drugs[2].text, "자?토정10밀리그램");
    assert_eq!(
        drugs[2].suggestion.as_deref(),
        Some("자렐토정10밀리그램(리바록사반)")
    );
    // 잘린 이름은 똑같은 약이 있어도 확인됨으로 보지 않는다 (약 봉투 분석과 같음).
    assert!(!drugs[3].confirmed);
    assert_eq!(drugs[3].text, "울트라셋이알세미…");
    assert!(
        from_envelope(&EnvelopeDrug {
            unclear: true,
            ..Default::default()
        })
        .text
            == "읽을 수 없는 글자"
    );
    // 복용방법도 그대로 넘긴다 (흐린 값은 비우고 unclear_fields로).
    let dosed = from_envelope(&EnvelopeDrug {
        name: Some("타론캡슐".to_string()),
        verified: true,
        amount: Some("1".to_string()),
        unit: Some("캡슐".to_string()),
        times_per_day: Some(3),
        unclear_fields: vec!["days".to_string()],
        timing: Some("식후 30분".to_string()),
        ..Default::default()
    });
    assert_eq!(
        (
            dosed.amount.as_deref(),
            dosed.unit.as_deref(),
            dosed.times_per_day,
            dosed.days,
            dosed.timing.as_deref(),
        ),
        (Some("1"), Some("캡슐"), Some(3), None, Some("식후 30분"))
    );
    assert_eq!(dosed.unclear_fields, vec!["days".to_string()]);
    // 이름이 잘림·허가 목록에 없음도 약 봉투 화면처럼 알린다.
    assert!(drugs[3].truncated && !drugs[3].not_found);
    assert!(
        from_envelope(&EnvelopeDrug {
            name: Some("없는약정".to_string()),
            not_found: true,
            ..Default::default()
        })
        .not_found
    );
}

#[test]
fn photo_drugs_keep_one_per_confirmed_product() {
    // 서로 다른 글자가 같은 제품으로 확인되면 하나만 남긴다.
    let twice = envelope(vec![
        EnvelopeDrug {
            name: Some("타이레놀정500밀리그람".to_string()),
            verified: true,
            ..Default::default()
        },
        EnvelopeDrug {
            name: Some("타이레놀정500밀리그람".to_string()),
            verified: true,
            ..Default::default()
        },
    ]);
    let drugs = find_photo_drugs(b"x", |_| twice.clone());
    assert_eq!(drugs.len(), 1);
}

// 고정 정규식이 항상 성공하는지 (서비스 파일의 `expect` 자리).
#[test]
fn photo_regexes_compile() {
    assert_eq!(ask_name("약(성분)"), "약");
    assert!(!drug_name_candidates(&lines(&["몸살정 500mg"])).is_empty());
}

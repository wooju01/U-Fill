//! 3단계 알약 사진 흐름 시험: 겉모습 → 각인 → 약 찾기.
//!
//! mock 비전(`VisionProvider` 스크립트)으로 3단계를 돌리고, 밝기 판정·부분 일치 점수·
//! 비슷한 모양 절반·낮은 점수/다시 받기 표시·세운 사진 뒤집기 재시도를 확인한다.
//! 사진 바이트는 쓰지 않아 항상 같은 결과가 나온다.

use std::collections::{HashMap, VecDeque};
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

use chrono::Utc;

use ufill::errors::AppError;
use ufill::providers::vision::{Vision, VisionProvider};
use ufill::repositories::pill_identities::{
    InMemoryPillIdentitiesRepository, PillIdentitiesRepository,
};
use ufill::rules::pill_match::{self, Look, Pill};
use ufill::schemas::pill::{PillIdentity, PillLook};
use ufill::services::pill_photo::{
    IMPRINT_LIMIT, LOOK_LIMIT, TOP_N, read_imprint, read_look, search,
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

/// 겉모습·각인을 정한 순서대로 돌려주는 mock 비전. 사진 바이트는 보지 않는다.
struct ScriptVision {
    looks: Mutex<VecDeque<(PillLook, bool)>>,
    imprints: Mutex<VecDeque<String>>,
    look_calls: AtomicUsize,
    imprint_calls: AtomicUsize,
}

impl ScriptVision {
    fn new(looks: Vec<(PillLook, bool)>, imprints: Vec<&str>) -> Self {
        Self {
            looks: Mutex::new(looks.into_iter().collect()),
            imprints: Mutex::new(imprints.into_iter().map(str::to_string).collect()),
            look_calls: AtomicUsize::new(0),
            imprint_calls: AtomicUsize::new(0),
        }
    }

    fn look(imprint: &str, shape: &str, color: &str, line: &str, form: &str) -> PillLook {
        PillLook {
            imprint: imprint.to_string(),
            shape: shape.to_string(),
            color: color.to_string(),
            line: line.to_string(),
            form: form.to_string(),
        }
    }
}

impl VisionProvider for ScriptVision {
    async fn read_look(&self, _image: &[u8]) -> Result<(PillLook, bool), AppError> {
        self.look_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .looks
            .lock()
            .expect("잠금 오류")
            .pop_front()
            .unwrap_or_default())
    }

    async fn read_imprint(&self, _image: &[u8], _turned: bool) -> Result<String, AppError> {
        self.imprint_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .imprints
            .lock()
            .expect("잠금 오류")
            .pop_front()
            .unwrap_or_default())
    }
}

// ---------- 상수 ----------

#[test]
fn stage_limits_match_dev() {
    assert_eq!(TOP_N, 5);
    assert_eq!(LOOK_LIMIT, 6000);
    assert_eq!(IMPRINT_LIMIT, 1000);
}

// ---------- ① 겉모습 ----------

#[tokio::test]
async fn look_stage_returns_front_back_and_brightened() {
    let vision = ScriptVision::new(
        vec![
            (ScriptVision::look("", "장방형", "하양", "-", "정제"), false),
            (ScriptVision::look("", "장방형", "하양", "", "정제"), true),
        ],
        vec![],
    );
    let res = read_look(&vision, b"fake-front", Some(b"fake-back".as_slice()))
        .await
        .expect("겉모습 읽기 실패");
    assert_eq!(res.front.shape, "장방형");
    // 겉모습의 각인 칸은 비어 있다.
    assert_eq!(res.front.imprint, "");
    assert!(res.back.is_some());
    // 앞면·뒷면 중 하나라도 밝기를 올렸으면 참이다.
    assert!(res.brightened);
    assert_eq!(vision.look_calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn look_stage_mock_vision_has_empty_imprint() {
    let res = read_look(&Vision::Mock, b"fake", None)
        .await
        .expect("겉모습 읽기 실패");
    assert_eq!(res.front.shape, "장방형");
    assert_eq!(res.front.imprint, "");
    assert!(res.back.is_none());
    assert!(!res.brightened);
}

// ---------- ② 각인 + 세운 사진 뒤집기 재시도 ----------

#[tokio::test]
async fn imprint_stage_returns_front_and_back() {
    let vision = ScriptVision::new(vec![], vec!["쿨넥신", "LT"]);
    let res = read_imprint(
        &vision,
        b"fake-front",
        Some(b"fake-back".as_slice()),
        false,
        false,
    )
    .await
    .expect("각인 읽기 실패");
    assert_eq!(res.front, "쿨넥신");
    assert_eq!(res.back.as_deref(), Some("LT"));
}

#[tokio::test]
async fn turned_empty_imprint_retries_flipped_once() {
    // 세워 보낸 앞면: 처음엔 못 읽고 뒤집어서 읽는다.
    let vision = ScriptVision::new(vec![], vec!["", "EX"]);
    let res = read_imprint(&vision, b"fake-front", None, true, false)
        .await
        .expect("각인 읽기 실패");
    assert_eq!(res.front, "EX");
    assert_eq!(vision.imprint_calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn not_turned_empty_imprint_does_not_retry() {
    let vision = ScriptVision::new(vec![], vec![""]);
    let res = read_imprint(&vision, b"fake-front", None, false, false)
        .await
        .expect("각인 읽기 실패");
    assert_eq!(res.front, "");
    assert_eq!(vision.imprint_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn back_turned_retries_only_back() {
    let vision = ScriptVision::new(vec![], vec!["A", "", "B"]);
    let res = read_imprint(
        &vision,
        b"fake-front",
        Some(b"fake-back".as_slice()),
        false,
        true,
    )
    .await
    .expect("각인 읽기 실패");
    assert_eq!(res.front, "A");
    assert_eq!(res.back.as_deref(), Some("B"));
    assert_eq!(vision.imprint_calls.load(Ordering::SeqCst), 3);
}

// ---------- 밝기 판정 ----------

#[test]
fn light_plan_thresholds() {
    // 밝으면 그대로, 이 값 이상이면 그대로 둔다.
    assert_eq!(pill_match::light_plan(200.0, 50.0), ("ok", 1.0));
    assert_eq!(pill_match::light_plan(90.0, 50.0), ("ok", 1.0));
    // 어둡지만 살릴 수 있으면 밝기를 올려 읽는다.
    let (action, gain) = pill_match::light_plan(89.9, 50.0);
    assert_eq!(action, "brighten");
    assert!(gain > 1.0);
    let (action, _) = pill_match::light_plan(50.0, 50.0);
    assert_eq!(action, "brighten");
    // 너무 어두우면 다시 찍기 안내.
    assert_eq!(pill_match::light_plan(49.9, 50.0), ("too_dark", 1.0));
    // 빛 배수는 위아래로 묶는다.
    let (action, gain) = pill_match::light_plan(80.0, 1.0);
    assert_eq!(action, "brighten");
    assert_eq!(gain, pill_match::LIGHT_MAX_GAIN);
    let (_, gain) = pill_match::light_plan(80.0, 200.0);
    assert_eq!(gain, 1.0);
}

// ---------- 부분 일치 ----------

#[test]
fn part_score_maps_count_to_score() {
    assert_eq!(pill_match::part_score(0), 0.0);
    assert_eq!(pill_match::part_score(1), 0.9);
    assert_eq!(pill_match::part_score(2), 0.85);
    assert_eq!(pill_match::part_score(3), 0.8);
    assert_eq!(pill_match::part_score(4), 0.0);
    assert_eq!(pill_match::part_score(-1), 0.0);
}

#[test]
fn variants_drops_first_or_last_char() {
    assert_eq!(
        pill_match::variants("풀넥신"),
        vec!["넥신".to_string(), "풀넥".to_string()]
    );
    // 2글자보다 짧아지면 뺀다.
    assert!(pill_match::variants("AB").is_empty());
    assert!(pill_match::variants("가").is_empty());
    assert_eq!(
        pill_match::variants("ABC"),
        vec!["BC".to_string(), "AB".to_string()]
    );
}

#[test]
fn imprint_similarity_applies_rare_parts() {
    let mut rare = HashMap::new();
    rare.insert("쿨넥신".to_string(), vec![("쿨넥신".to_string(), 0.9)]);
    // 드문 글자가 식약처 각인에 들어 있으면 그 점수까지 올린다.
    assert_eq!(
        pill_match::imprint_similarity("쿨넥신", "쿨넥신쿨넥신", Some(&rare)),
        0.9
    );
    // 없으면 글자 비교만이라 '맞음'(0.8)보다 낮다.
    assert!(pill_match::imprint_similarity("쿨넥신", "쿨넥신쿨넥신", None) < 0.8);
    // 똑같은 글자는 그대로 1이다.
    assert_eq!(
        pill_match::imprint_similarity("쿨넥신", "쿨넥신", Some(&rare)),
        1.0
    );
}

#[test]
fn count_containing_counts_both_sides() {
    let mut back = pill("2", "나", "", "원형", "하양", "나정");
    back.print_back = "ab".to_string();
    let repo = InMemoryPillIdentitiesRepository::with_seed(vec![
        pill("1", "가", "ab", "원형", "하양", "나정"),
        back,
        pill("3", "다", "xxabyy", "원형", "하양", "나정"),
    ]);
    assert_eq!(repo.count_containing("AB"), 3);
    assert_eq!(repo.count_containing("Q"), 0);
    assert_eq!(repo.count_containing(""), 0);
}

// ---------- 비슷한 모양 절반 ----------

#[test]
fn near_shape_gives_half_shape_points() {
    // 정제끼리 타원형·장방형이면 모양 점수 절반 (15/2=7.5), 제형(+5)만 맞음에 든다.
    let m = pill_match::score_pill_with_rare(
        &Look {
            shape: "타원형".to_string(),
            form: "정제".to_string(),
            ..Default::default()
        },
        None,
        &Pill {
            drug_shape: "장방형".to_string(),
            form_name: "나정".to_string(),
            ..Default::default()
        },
        None,
    );
    assert_eq!(m.score, 12);
    assert_eq!(m.matched, vec!["제형".to_string()]);
    assert!(m.different.is_empty());
}

#[test]
fn capsule_shapes_still_match_fully() {
    // 캡슐끼리 타원형·장방형은 같은 모양으로 본다 (절반이 아님).
    assert!(pill_match::near_shape("타원형", "정제", "장방형", "나정"));
    assert!(!pill_match::near_shape(
        "타원형",
        "경질캡슐",
        "장방형",
        "경질캡슐제"
    ));
    assert!(!pill_match::near_shape("원형", "정제", "장방형", "나정"));
}

// ---------- ③ 약 찾기 ----------

#[tokio::test]
async fn search_finds_exact_imprint_first() {
    let repo = InMemoryPillIdentitiesRepository::with_seed(vec![
        pill(
            "1",
            "쿨넥신캡슐",
            "쿨넥신 쿨넥신",
            "장방형",
            "하양",
            "경질캡슐제",
        ),
        pill("2", "다른정", "ABCD", "원형", "노랑", "나정"),
    ]);
    let front = PillLook {
        imprint: "쿨넥신".to_string(),
        shape: "장방형".to_string(),
        color: "하양".to_string(),
        line: String::new(),
        form: "경질캡슐".to_string(),
    };
    let res = search(&repo, &front, None, Utc::now(), false)
        .await
        .expect("약 찾기 실패");
    assert!(!res.no_imprint);
    assert!(!res.low_score);
    assert_eq!(res.candidates[0].item_seq, "1");
    // 각인 0.9·54 + 모양 15 + 색 15 + 제형 5 = 89.
    assert_eq!(res.candidates[0].score, 89);
    for name in ["각인", "모양", "색", "제형"] {
        assert!(
            res.candidates[0].matched.contains(&name.to_string()),
            "맞음: {:?}",
            res.candidates[0].matched
        );
    }
}

#[tokio::test]
async fn search_misread_imprint_still_finds_by_variant() {
    // '풀넥신'으로 틀리게 읽어도 한 글자 뺀 '넥신'으로 정답이 남는다.
    let repo = InMemoryPillIdentitiesRepository::with_seed(vec![pill(
        "1",
        "쿨넥신캡슐",
        "쿨넥신 쿨넥신",
        "장방형",
        "하양",
        "경질캡슐제",
    )]);
    let front = PillLook {
        imprint: "풀넥신".to_string(),
        ..Default::default()
    };
    let res = search(&repo, &front, None, Utc::now(), false)
        .await
        .expect("약 찾기 실패");
    assert!(!res.no_imprint);
    assert_eq!(res.candidates[0].item_seq, "1");
    assert!(res.candidates[0].matched.contains(&"각인".to_string()));
    // 0.85·60 = 51.
    assert_eq!(res.candidates[0].score, 51);
}

#[tokio::test]
async fn search_mixes_look_candidates_with_imprint() {
    // 각인이 맞아 점수가 높은 약 + 각인은 달라도 생김새가 같은 약이 함께 나온다.
    let repo = InMemoryPillIdentitiesRepository::with_seed(vec![
        pill("1", "쿨넥신캡슐", "쿨넥신 쿨넥신", "원형", "노랑", "나정"),
        pill("2", "같은생김새정", "XXXX", "장방형", "하양", "경질캡슐제"),
    ]);
    let front = PillLook {
        imprint: "쿨넥신".to_string(),
        shape: "장방형".to_string(),
        color: "하양".to_string(),
        line: String::new(),
        form: "경질캡슐".to_string(),
    };
    let (found, no_imprint) = ufill::services::pill_photo::search_candidates(&repo, &front, None)
        .await
        .expect("후보 찾기 실패");
    assert!(!no_imprint);
    let seqs: Vec<&str> = found.iter().map(|c| c.item_seq.as_str()).collect();
    assert!(seqs.contains(&"1"), "각인 후보: {seqs:?}");
    assert!(seqs.contains(&"2"), "생김새 후보: {seqs:?}");
    assert_eq!(found[0].item_seq, "1");
}

#[tokio::test]
async fn search_without_imprint_uses_look_only() {
    let repo = InMemoryPillIdentitiesRepository::with_seed(vec![
        pill("1", "가", "", "원형", "하양", ""),
        pill("2", "나", "", "원형", "노랑", ""),
    ]);
    let front = PillLook {
        shape: "원형".to_string(),
        color: "하양".to_string(),
        ..Default::default()
    };
    let res = search(&repo, &front, None, Utc::now(), false)
        .await
        .expect("약 찾기 실패");
    assert!(res.no_imprint);
    assert_eq!(
        res.candidates
            .iter()
            .map(|c| c.item_seq.as_str())
            .collect::<Vec<_>>(),
        vec!["1"]
    );
    // 각인 없이 최고 40점이라 낮은 점수로 뜬다.
    assert!(res.low_score);
}

// ---------- 낮은 점수·다시 받기 표시 ----------

#[test]
fn refresh_flags_follow_days_only() {
    assert!(pill_match::needs_refresh_days(None));
    assert!(pill_match::needs_refresh_days(Some(8.0)));
    assert!(!pill_match::needs_refresh_days(Some(7.0)));
    assert!(!pill_match::needs_refresh_days(Some(3.0)));
}

#[tokio::test]
async fn search_sets_low_score_refreshing_empty_data() {
    let repo = InMemoryPillIdentitiesRepository::new();
    let front = PillLook {
        imprint: "ZZZ".to_string(),
        ..Default::default()
    };
    // 받은 적 없고 막지 않았으면 뒤에서 다시 받는다.
    let res = search(&repo, &front, None, Utc::now(), true)
        .await
        .expect("약 찾기 실패");
    assert!(res.candidates.is_empty());
    assert!(!res.no_imprint);
    assert!(res.low_score);
    assert!(res.refreshing);
    assert!(res.empty_data);
    // 부른 쪽이 막으면 다시 받지 않는다.
    let blocked = search(&repo, &front, None, Utc::now(), false)
        .await
        .expect("약 찾기 실패");
    assert!(!blocked.refreshing);
    // 막 받았으면 다시 받지 않는다.
    repo.record_refresh(0);
    let fresh = search(&repo, &front, None, Utc::now(), true)
        .await
        .expect("약 찾기 실패");
    assert!(!fresh.refreshing);
    assert!(fresh.empty_data);
}

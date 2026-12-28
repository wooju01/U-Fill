//! F06 검색 스트림 포팅(dev 9be0cb1) 테스트. mock 자리로만 돌린다.
//!
//! - 단어 단계 순서: 효능 글 일치(word)가 의미 검색보다 먼저 오고 의미 목록에 합쳐진다
//! - 증상 fast path: 증상 낱말은 공공 API를 부르지 않는다
//! - LATE·실패 구분: 늦음 안내와 실패 안내가 다르다
//! - 한 번만 다시 시도한다, 답 사건은 없다, `match: "word"` 검증을 통과한다

use std::sync::atomic::{AtomicUsize, Ordering};

use ufill::{
    errors::AppError,
    schemas::search::{SEARCH_MATCHES, SearchHit},
    services::search::log_semantic_scores,
    services::search_stream::{
        LATE, StreamDeps, api_warning, efficacy_word, is_symptom_word, mock_stream_deps,
        quick_search_with_retry, symptom_words, unified_search_stream,
    },
};

/// 시험용 약 한 건.
fn test_hit(drug_id: i64, match_: &str, score: f64) -> SearchHit {
    SearchHit {
        drug_id,
        kind: "human".to_string(),
        product_name: "속쓰림완화정 100mg (예시)".to_string(),
        section_type: "효능".to_string(),
        snippet: "속쓰림에 쓰는 약의 효능 설명 자리입니다.".to_string(),
        score,
        source: "식약처 e약은요".to_string(),
        match_: match_.to_string(),
        permit_status: None,
    }
}

/// 사건들의 `type`만 뽑는다 (줄 종류 순서 단언용).
fn types(events: &[serde_json::Value]) -> Vec<&str> {
    events
        .iter()
        .map(|e| e["type"].as_str().expect("type이 있어야 한다"))
        .collect()
}

/// 답 사건이 하나도 없는지 (AI 설명을 내보내지 않는다).
fn assert_no_answer(events: &[serde_json::Value]) {
    assert!(
        !types(events).contains(&"answer"),
        "답 사건이 있으면 안 된다: {events:?}"
    );
    assert_eq!(events.last().expect("사건이 있어야 한다")["type"], "done");
}

/// 효능 글 일치는 의미 검색보다 먼저 오고, 의미 목록에는 합쳐져서 나온다.
#[test]
fn 단어_단계가_의미보다_먼저_오고_합쳐진다() {
    let deps = StreamDeps {
        search_by_name: |_, _, _| Ok(vec![]),
        search_semantic: |_, _, _| {
            Ok(vec![
                test_hit(101, "word", 1.0),
                test_hit(102, "semantic", 0.5),
            ])
        },
        generate_answer: |_, _| panic!("스트림은 설명을 만들지 않는다"),
        api_search: None,
    };
    // "속쓰림"은 증상 낱말이라 제품명 API 자리를 건너뛰고 바로 단어·의미 검색으로 간다.
    let events = unified_search_stream("속쓰림", Some("human"), 5, &deps);
    assert_eq!(types(&events), vec!["hits", "hits", "done"]);
    assert_eq!(events[0]["stage"], "word");
    assert_eq!(events[1]["stage"], "semantic");
    // 의미 목록에는 글에 적힌 약이 먼저 합쳐져 있다 (이름만 비슷한 약은 없음).
    let merged = events[1]["hits"].as_array().expect("목록이어야 한다");
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0]["match"], "word");
    assert_eq!(merged[1]["match"], "semantic");
    assert_no_answer(&events);
}

/// 자리가 다 찼으면 의미 검색 없이 단어 결과만 보내고 끝난다.
#[test]
fn 자리가_다_차면_word만_보내고_끝난다() {
    let deps = StreamDeps {
        search_by_name: |_, _, _| Ok(vec![]),
        search_semantic: |_, _, _| {
            Ok(vec![
                test_hit(101, "word", 1.0),
                test_hit(102, "semantic", 0.5),
            ])
        },
        generate_answer: |_, _| panic!("스트림은 설명을 만들지 않는다"),
        api_search: None,
    };
    let events = unified_search_stream("속쓰림", Some("human"), 1, &deps);
    assert_eq!(types(&events), vec!["hits", "done"]);
    assert_eq!(events[0]["stage"], "word");
    assert_no_answer(&events);
}

/// 증상 낱말 검색은 공공 API를 부르지 않는다 (약 이름이 아니라서).
static SYMPTOM_API_CALLS: AtomicUsize = AtomicUsize::new(0);

#[test]
fn 증상_검색은_API를_부르지_않는다() {
    SYMPTOM_API_CALLS.store(0, Ordering::SeqCst);
    let deps = StreamDeps {
        search_by_name: |_, _, _| Ok(vec![]),
        search_semantic: |_, _, _| Ok(vec![test_hit(102, "semantic", 0.5)]),
        generate_answer: |_, _| panic!("스트림은 설명을 만들지 않는다"),
        api_search: Some(|_, _, _| {
            SYMPTOM_API_CALLS.fetch_add(1, Ordering::SeqCst);
            vec![]
        }),
    };
    let events = unified_search_stream("속쓰림", Some("human"), 5, &deps);
    assert_eq!(SYMPTOM_API_CALLS.load(Ordering::SeqCst), 0);
    assert!(
        events
            .iter()
            .all(|e| e.get("source").is_none() || e["stage"] != "api")
    );
    assert_eq!(types(&events), vec!["hits", "done"]);
    assert_eq!(events[0]["stage"], "semantic");
    assert_no_answer(&events);
}

/// 실패한 API는 실패 안내를 내고 나머지는 그대로 둔다.
#[test]
fn 실패한_API는_실패_안내를_낸다() {
    let deps = StreamDeps {
        search_by_name: |_, _, _| Ok(vec![]),
        search_semantic: |_, _, _| Ok(vec![]),
        generate_answer: |_, _| panic!("스트림은 설명을 만들지 않는다"),
        api_search: Some(|_, _, _| vec![("식약처 e약은요".to_string(), None)]),
    };
    // 띄어쓰기가 있는 문장 검색이라 제품명 API 자리를 거친다.
    let events = unified_search_stream("머리 아플 때 먹는 약", Some("human"), 5, &deps);
    assert_eq!(types(&events), vec!["warning", "hits", "done"]);
    assert_eq!(
        serde_json::to_string(&events[0]).expect("직렬화"),
        "{\"type\":\"warning\",\"source\":\"식약처 e약은요\",\
         \"message\":\"식약처 e약은요에서 한 번 더 시도했지만 답을 받지 못했어요.\"}",
    );
    assert_no_answer(&events);
}

/// 늦음 안내와 실패 안내는 다르다. 늦음 표시는 비동기 실시간 조회(5단계 연결)에서 붙인다.
#[test]
fn 늦은_API_안내와_실패_안내는_다르다() {
    assert_eq!(LATE, "late");
    let late = api_warning("식약처 e약은요", true);
    let failed = api_warning("식약처 e약은요", false);
    assert_eq!(late["type"], "warning");
    assert_eq!(
        late["message"],
        "식약처 e약은요 서버의 답이 늦어지고 있어요. 조금 더 기다려 보고, 실패하면 한 번 더 시도할게요. \
         약을 찾으면 다음 검색부터 보여요."
    );
    assert_eq!(
        failed["message"],
        "식약처 e약은요에서 한 번 더 시도했지만 답을 받지 못했어요."
    );
    assert_ne!(late["message"], failed["message"]);
}

/// 실패하면 한 번만 더 부른다. 두 번째도 실패하면 그 오류를 낸다.
#[test]
fn 실패하면_한_번만_더_부른다() {
    let mut calls = 0;
    let found = quick_search_with_retry("식약처 e약은요", || {
        calls += 1;
        if calls == 1 {
            Err("시간 초과".to_string())
        } else {
            Ok(42)
        }
    });
    assert_eq!(found, Ok(42));
    assert_eq!(calls, 2);

    let mut calls = 0;
    let found: Result<i32, String> = quick_search_with_retry("식약처 e약은요", || {
        calls += 1;
        Err("계속 실패".to_string())
    });
    assert_eq!(found, Err("계속 실패".to_string()));
    assert_eq!(calls, 2, "다시 시도는 한 번만 한다");
}

/// 저장된 제품명이 있으면 db 뒤에 바로 끝나고 답 사건은 없다 (mock 경로).
#[test]
fn 저장된_제품명이_있으면_db_뒤에_바로_끝난다() {
    let events = unified_search_stream("해열진통정", Some("human"), 5, &mock_stream_deps());
    assert_eq!(types(&events), vec!["hits", "done"]);
    assert_eq!(events[0]["stage"], "db");
    assert_no_answer(&events);
}

/// 실패한 단계에서는 error를 내고 앞서 보낸 결과는 그대로 둔다.
#[test]
fn 실패하면_error_뒤에_끝난다() {
    let deps = StreamDeps {
        search_by_name: |_, _, _| Ok(vec![]),
        search_semantic: |_, _, _| {
            Err(AppError::new(
                "EMBEDDING_FAILED",
                "검색어 이해에 실패했습니다.",
                500,
            ))
        },
        generate_answer: |_, _| panic!("스트림은 설명을 만들지 않는다"),
        api_search: None,
    };
    let events = unified_search_stream("머리 아플 때 먹는 약", None, 5, &deps);
    assert_eq!(types(&events), vec!["error", "done"]);
    assert_no_answer(&events);
}

/// 증상·질병 낱말 판별 (Python `is_symptom_word`·`_symptom_words`·`_efficacy_word`와 같다).
#[test]
fn 증상과_질병_낱말을_가린다() {
    assert!(is_symptom_word("속쓰림"));
    assert!(is_symptom_word("머리아파"));
    assert!(is_symptom_word("두통약"));
    assert!(!is_symptom_word("두통싹정"));
    assert!(!is_symptom_word("머리 아플 때 먹는 약"));
    assert!(symptom_words("머리아파").contains(&"두통".to_string()));

    // 병 이름 뒤 꼬리를 떼고 효능 글로 확인한다 ('고혈압약' → '고혈압').
    let stored = |word: &str| word == "고혈압" || word == "심근경색";
    assert_eq!(efficacy_word("고혈압약", stored).as_deref(), Some("고혈압"));
    assert_eq!(
        efficacy_word("심근경색", stored).as_deref(),
        Some("심근경색")
    );
    assert_eq!(efficacy_word("타이레놀정", stored), None);
    assert_eq!(efficacy_word("머리 아플 때", stored), None);
    // 꼬리를 뗐더니 한 글자만 남으면 병 이름이 아니다.
    assert_eq!(efficacy_word("위약", |_| true), None);
}

/// `match: "word"`는 검증을 통과한다.
#[test]
fn 일치_word면_검증을_통과한다() {
    assert!(SEARCH_MATCHES.contains(&"word"));
    let mut hit = test_hit(101, "word", 1.0);
    assert!(hit.validate().is_ok());
    hit.match_ = "semantic".to_string();
    assert!(hit.validate().is_ok());
    hit.match_ = "오타".to_string();
    assert!(hit.validate().is_err());
}

/// 의미 점수 로그는 검색어를 남기지 않고 점수·개수·대상만 본다 (끝까지 돌면 된다).
#[test]
fn 의미_점수_로그는_돌아간다() {
    log_semantic_scores(
        &[test_hit(101, "word", 1.0), test_hit(102, "semantic", 0.5)],
        Some("human"),
    );
    log_semantic_scores(&[], None);
}

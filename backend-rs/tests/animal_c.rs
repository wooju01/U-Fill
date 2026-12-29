//! 동물용 약 검색 포팅 테스트. dev `test_animal_query.py`·`test_animal_classes.py`·
//! `test_search.py`의 동물 분기 케이스.
//!
//! DB 없이 돈다: 파싱·종류 매칭은 순수 함수로, 스트림·검색 분기는 mock 자리로만 본다.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};

use ufill::{
    providers::public_data,
    rag::retriever::search_animal_words_sql,
    rules::{
        animal_classes::{class_ingredients, class_pattern_matches},
        animal_query::{parse_animal_query, species_mentioned, species_pattern, word_mentioned},
    },
    schemas::search::SearchHit,
    services::{
        mock_data,
        search::{ANIMAL_BY_CLASS, ANIMAL_NO_EFFICACY, ANIMAL_SOURCE, unified_search},
        search_stream::{ApiResult, StreamDeps, mock_stream_deps, unified_search_stream},
    },
};

/// 시험용 동물 약 한 건.
fn animal_hit(drug_id: i64) -> SearchHit {
    SearchHit {
        drug_id,
        kind: "animal".to_string(),
        product_name: "동물약 (예시)".to_string(),
        section_type: "효능".to_string(),
        snippet: "동물약 설명 자리입니다.".to_string(),
        score: 1.0,
        source: "검역본부".to_string(),
        match_: "word".to_string(),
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

/// 경고 사건의 메시지를 모은다.
fn warnings(events: &[serde_json::Value]) -> Vec<&str> {
    events
        .iter()
        .filter(|e| e["type"] == "warning")
        .map(|e| e["message"].as_str().expect("message가 있어야 한다"))
        .collect()
}

// ---------- 파싱 (parse_animal_query) ----------

/// '고양이 구내염 약' → 동물 고양이, 낱말 ['구내염'] ('약'은 filler라 버린다).
#[test]
fn 고양이_구내염약_파싱() {
    let parsed = parse_animal_query("고양이 구내염 약");
    assert_eq!(parsed.species.as_deref(), species_pattern("고양이"));
    assert_eq!(parsed.words, vec!["구내염".to_string()]);
    assert!(parsed.classes.is_empty());
}

/// 별칭·조사를 벗겨서 본다 ('냥이 구내염이' → 고양이 + '구내염').
#[test]
fn 별칭_조사_파싱() {
    let parsed = parse_animal_query("냥이 구내염이");
    assert_eq!(parsed.species.as_deref(), species_pattern("고양이"));
    assert_eq!(parsed.words, vec!["구내염".to_string()]);
}

/// 영어 동물 이름은 대소문자를 무시한다 ('dog 설사' → 개 + '설사').
#[test]
fn 영어_동물_파싱() {
    let parsed = parse_animal_query("DOG 설사");
    assert_eq!(parsed.species.as_deref(), species_pattern("개"));
    assert_eq!(parsed.words, vec!["설사".to_string()]);
}

/// 약 종류는 성분 정규식으로 간다 ('강아지 항생제' → 개 + 항생제 패턴).
#[test]
fn 약종류_파싱() {
    let parsed = parse_animal_query("강아지 항생제");
    assert_eq!(parsed.species.as_deref(), species_pattern("개"));
    assert!(parsed.words.is_empty());
    assert_eq!(parsed.classes.len(), 1);
    assert!(parsed.classes[0].contains("(?<!밀베)(?<!하이그로)"));
    assert!(parsed.classes[0].contains("마이신"));
}

/// 약을 가리지 못하는 말만 있으면 빈 쿼리다.
#[test]
fn filler만_있으면_빈쿼리() {
    let parsed = parse_animal_query("약 알려줘");
    assert!(parsed.species.is_none());
    assert!(parsed.words.is_empty());
    assert!(parsed.classes.is_empty());
}

/// 한 글자 동물은 앞뒤 한글이 없을 때만 본다 ('효소'·'개선'은 개가 아니다).
#[test]
fn 한글_경계_파싱() {
    let parsed = parse_animal_query("소 설사");
    assert_eq!(parsed.species.as_deref(), species_pattern("소"));
    let parsed = parse_animal_query("효소");
    assert!(parsed.species.is_none());
    assert_eq!(parsed.words, vec!["효소".to_string()]);
    let parsed = parse_animal_query("개선");
    assert!(parsed.species.is_none());
}

/// 검색어 정규식은 특수문자를 벗긴다 ('a+b' → 'a\\+b').
#[test]
fn 특수문자_벗기기() {
    let parsed = parse_animal_query("a+b");
    assert_eq!(parsed.words, vec!["a\\+b".to_string()]);
}

/// 종 패턴 9종은 원본 그대로 둔다 (SQL `~*`용).
#[test]
fn 종_패턴_9종_원본그대로() {
    let cases = [
        (
            "고양이",
            "고양이|캣(?!슬)|(?<![a-z])(?:cats?|feline|kittens?)(?![a-z])",
        ),
        (
            "개",
            "강아지|애견|반려견|케나인|(?<![가-힣])개(?=용|$|[^가-힣])|(?<![a-z])(?:dogs?|canine|pupp(y|ies))(?![a-z])",
        ),
        (
            "돼지",
            "돼지|양돈|자돈|모돈|(?<![a-z])(?:pigs?|swine|porcine)(?![a-z])",
        ),
        (
            "닭",
            "닭|양계|육계|산란계|뉴캣슬|(?<![a-z])(?:chickens?|poultry)(?![a-z])",
        ),
        (
            "소",
            "송아지|젖소|한우|(?<![가-힣])소(?=용|$|[^가-힣])|(?<![a-z])(?:cattle|bovine|cows?|calf)(?![a-z])",
        ),
        (
            "말",
            "망아지|(?<![가-힣])말(?=용|$|[^가-힣])|(?<![a-z])(?:horses?|equine)(?![a-z])",
        ),
        ("토끼", "토끼|(?<![a-z])(?:rabbits?)(?![a-z])"),
        (
            "오리",
            "(?<![가-힣])오리(?=용|$|[^가-힣])|(?<![a-z])(?:ducks?)(?![a-z])",
        ),
        (
            "물고기",
            "물고기|어류|넙치|광어|(?<![a-z])(?:fish)(?![a-z])",
        ),
    ];
    assert_eq!(cases.len(), 9);
    for (species, pattern) in cases {
        assert_eq!(species_pattern(species), Some(pattern), "{species}");
    }
    assert_eq!(species_pattern("사람"), None);
}

// ---------- 본문 언급 (경계 검사) ----------

/// '효소'·'개선'은 개가 아니고, '소용'은 소이며, '뉴캣슬'은 고양이가 아니다.
#[test]
fn 본문_동물_경계() {
    assert!(species_mentioned("개", "강아지 구충제"));
    assert!(!species_mentioned("개", "효소제"));
    assert!(!species_mentioned("개", "개선제"));
    assert!(species_mentioned("소", "소용 구충제"));
    assert!(!species_mentioned("소", "효소"));
    assert!(!species_mentioned("고양이", "뉴캣슬 백신"));
    assert!(species_mentioned("고양이", "캣타워"));
    assert!(species_mentioned("고양이", "CAT 사료"));
    assert!(species_mentioned("말", "망아지 진정제"));
    assert!(species_mentioned("오리", "오리용"));
    assert!(!species_mentioned("사람", "사람약"));
}

/// 찾을 낱말은 대소문자를 무시하고, 벗긴 정규식을 글자로 되돌려 본다.
#[test]
fn 찾을낱말_언급() {
    assert!(word_mentioned("구내염", "고양이 구내염약"));
    assert!(!word_mentioned("구내염", "감기약"));
    assert!(word_mentioned("a\\+b", "A+B제"));
}

// ---------- 약 종류 (class_ingredients + 매칭) ----------

/// 약 종류 이름이면 성분 정규식, 아니면 None (조사가 붙어도 된다).
#[test]
fn 약종류_이름_매핑() {
    let pattern = class_ingredients("항생제").expect("항생제 패턴이 있어야 한다");
    assert!(
        pattern.contains("(?<!밀베)(?<!하이그로)(?<!데스토)(?<!살리노)(?<!두라)(?<!밤버)마이신")
    );
    assert!(pattern.contains("실린"));
    assert!(class_ingredients("항생제를").is_some());
    assert!(
        class_ingredients("구충제")
            .expect("구충제")
            .contains("멕틴")
    );
    assert!(class_ingredients("없는약").is_none());
}

/// 소염진통제는 소염제(NSAID)만, 소염제는 스테로이드도 본다.
#[test]
fn 소염_합성_범위() {
    let pain = class_ingredients("소염진통제").expect("소염진통제");
    assert!(pain.contains("콕시브"));
    assert!(!pain.contains("메타손"));
    let inflam = class_ingredients("소염제").expect("소염제");
    assert!(inflam.contains("콕시브"));
    assert!(inflam.contains("메타손"));
}

/// 항생제에서 빼는 성분은 걸리지 않는다 (밀베·살리노·아세틸·설파믹산).
#[test]
fn 항생제_제외_매칭() {
    let pattern = class_ingredients("항생제").expect("항생제");
    assert!(class_pattern_matches(&pattern, "에리트로마이신"));
    assert!(class_pattern_matches(&pattern, "아목시실린"));
    assert!(!class_pattern_matches(&pattern, "밀베마이신"));
    assert!(!class_pattern_matches(&pattern, "살리노마이신"));
    assert!(!class_pattern_matches(&pattern, "아세틸살리실산"));
    assert!(!class_pattern_matches(&pattern, "설파믹산"));
}

/// 외부구충제에서 에르고메트린은 빼고, 소독제의 클린4급암모늄도 뺀다.
#[test]
fn 제외_접두사_매칭() {
    let ecto = class_ingredients("외부구충제").expect("외부구충제");
    assert!(class_pattern_matches(&ecto, "피프로닐"));
    assert!(!class_pattern_matches(&ecto, "에르고메트린"));
    let dis = class_ingredients("소독제").expect("소독제");
    assert!(class_pattern_matches(&dis, "벤잘코늄"));
    assert!(!class_pattern_matches(&dis, "클린4급 암모늄"));
}

/// 영양제는 영양 낱말이 있고 소염·해열·항생제 성분이 없을 때만 본다.
#[test]
fn 영양제_제외_매칭() {
    let nut = class_ingredients("영양제").expect("영양제");
    assert!(nut.starts_with("^(?!"));
    assert!(class_pattern_matches(&nut, "비타민C"));
    assert!(!class_pattern_matches(&nut, "비타민 아스피린"));
}

/// 모르는 패턴은 아무 글에도 맞지 않는다.
#[test]
fn 모르는패턴_불일치() {
    assert!(!class_pattern_matches("없는패턴", "아무거나"));
    assert!(!class_pattern_matches(
        &class_ingredients("구충제").expect("구충제"),
        "피프로닐"
    ));
    assert!(class_pattern_matches(
        &class_ingredients("구충제").expect("구충제"),
        &mock_data::mock_drugs()[4].ingredients.join(" ")
    ));
}

// ---------- 스트림 분기 (kind=animal) ----------

/// 제품명이 맞으면 db 사건 하나로 끝난다 (이름·낱말 중복은 약 하나만).
#[test]
fn 이름일치면_db로_끝난다() {
    let deps = mock_stream_deps();
    let events = unified_search_stream("구충정", Some("animal"), 5, &deps);
    assert_eq!(types(&events), vec!["hits", "done"]);
    assert_eq!(events[0]["stage"], "db");
    let hits = events[0]["hits"].as_array().expect("목록이어야 한다");
    // mock 이름 조회는 항목마다 한 건씩이라 여러 건일 수 있지만, 약은 11번 하나로 겹치지 않는다.
    assert!(!hits.is_empty());
    assert!(
        hits.iter()
            .all(|h| h["drug_id"] == 11 && h["match"] == "name")
    );
    assert!(warnings(&events).is_empty());
}

/// 약 종류로 찾으면 성분 안내를 붙인다.
#[test]
fn 종류검색은_성분안내를_붙인다() {
    let deps = mock_stream_deps();
    let events = unified_search_stream("반려견 구충제", Some("animal"), 5, &deps);
    assert_eq!(types(&events), vec!["hits", "warning", "done"]);
    assert_eq!(events[0]["stage"], "db");
    assert_eq!(events[0]["hits"][0]["drug_id"], 11);
    assert_eq!(warnings(&events), vec![ANIMAL_BY_CLASS]);
}

/// 맞는 약이 없으면 효능 자료가 없다는 안내를 붙인다 (문장 검색은 오타 허용 0.65).
#[test]
fn 빈결과는_효능없음_안내() {
    let deps = mock_stream_deps();
    let events = unified_search_stream("고양이 구내염", Some("animal"), 5, &deps);
    assert_eq!(types(&events), vec!["hits", "warning", "done"]);
    assert_eq!(events[0]["stage"], "semantic");
    assert!(events[0]["hits"].as_array().expect("목록").is_empty());
    assert_eq!(warnings(&events), vec![ANIMAL_NO_EFFICACY]);
}

/// 한 낱말이면 저장된 정보에 없을 때 공공 API를 부른다.
fn kind_checking_api(query: &str, kind: Option<&str>, _permit_only: bool) -> Vec<ApiResult> {
    assert_eq!(kind, Some("animal"));
    assert_eq!(query, "없는약이름");
    vec![("검역본부".to_string(), Some(vec![animal_hit(901)]))]
}

#[test]
fn 한낱말은_api를_부른다() {
    let deps = StreamDeps {
        search_by_name: |_, _, _| Ok(vec![]),
        search_semantic: |_, _, _| panic!("동물 검색은 의미 검색을 쓰지 않는다"),
        generate_answer: |_, _| panic!("스트림은 설명을 만들지 않는다"),
        api_search: Some(kind_checking_api),
    };
    let events = unified_search_stream("없는약이름", Some("animal"), 5, &deps);
    assert_eq!(types(&events), vec!["hits", "done"]);
    assert_eq!(events[0]["stage"], "api");
    assert_eq!(events[0]["hits"][0]["drug_id"], 901);
}

static API_CALLS: AtomicUsize = AtomicUsize::new(0);

fn counting_api(_query: &str, _kind: Option<&str>, _permit_only: bool) -> Vec<ApiResult> {
    API_CALLS.fetch_add(1, Ordering::SeqCst);
    vec![]
}

/// 약 종류가 있으면 공공 API를 부르지 않는다 (종류는 실시간 조회 대상이 아니다).
#[test]
fn 종류검색은_api를_부르지_않는다() {
    API_CALLS.store(0, Ordering::SeqCst);
    let deps = StreamDeps {
        search_by_name: |_, _, _| Ok(vec![]),
        search_semantic: |_, _, _| panic!("동물 검색은 의미 검색을 쓰지 않는다"),
        generate_answer: |_, _| panic!("스트림은 설명을 만들지 않는다"),
        api_search: Some(counting_api),
    };
    let events = unified_search_stream("물고기 구충제", Some("animal"), 5, &deps);
    assert_eq!(API_CALLS.load(Ordering::SeqCst), 0);
    assert_eq!(types(&events), vec!["hits", "warning", "done"]);
    assert_eq!(warnings(&events), vec![ANIMAL_NO_EFFICACY]);
}

/// 맞는 약이 자리를 넘기면 앞부분만 보여 준다는 안내를 덧붙인다.
#[test]
fn 자리가_차면_앞부분_안내를_덧붙인다() {
    let deps = mock_stream_deps();
    let events = unified_search_stream("구충제", Some("animal"), 1, &deps);
    assert_eq!(types(&events), vec!["hits", "warning", "done"]);
    let message = warnings(&events)[0];
    assert!(message.starts_with("맞는 약이 많아 1개까지만 보여 드려요."));
    assert!(message.contains(ANIMAL_BY_CLASS));
}

// ---------- 검색 분기 (unified_search kind=animal) ----------
//
// dev `unified_search`에 animal 분기가 없어 비스트림은 일반 경로다.
// 동물 전용 흐름은 스트림에만 있다. 여기는 일반 경로 그대로임을 고정한다.

/// mock 동물 검색: 일반 경로로 예시 약이 그대로 나온다 (픽스처 `search_animal`과 같은 모양).
#[tokio::test]
async fn mock_동물_이름검색() {
    let state = common::mock_state();
    let res = unified_search(&state, "구충정", Some("animal"), 5)
        .await
        .expect("mock 동물 검색");
    assert_eq!(res.hits.len(), 5);
    assert!(res.hits.iter().all(|h| h.kind == "animal"));
    assert!(res.hits.iter().all(|h| h.drug_id == 11));
    assert!(!res.answer.is_empty());
}

/// mock 동물 검색: 못 찾으면 빈 결과와 고정 메시지다 (사람 약은 섞지 않는다).
#[tokio::test]
async fn mock_동물_빈결과() {
    let state = common::mock_state();
    let res = unified_search(&state, "타이레놀", Some("animal"), 5)
        .await
        .expect("mock 동물 검색");
    assert!(res.hits.is_empty());
    assert_eq!(res.answer, "관련 정보를 찾지 못했습니다.");
}

// ---------- SQL 글자 · 출처 ----------

/// DB 없이 실행 SQL 모양만 본다 (묶는 값 차례: 낱말 → 종류 → 미리보기 → 개수).
#[test]
fn animal_sql_모양() {
    let sql = search_animal_words_sql(2, 1);
    assert!(sql.contains("d.kind = 'animal'"));
    assert!(sql.contains("~* $1"));
    assert!(sql.contains("~* $2"));
    assert!(sql.contains("~* $3"));
    assert!(sql.contains("PARTITION BY"));
    assert!(sql.contains("row_number()"));
    let plain = search_animal_words_sql(1, 0);
    assert!(!plain.contains("PARTITION BY"));
    assert!(plain.contains("d.kind = 'animal'"));
}

/// 동물용 약 자료 출처는 검역본부 허가와 같다.
#[test]
fn 동물_출처_상수() {
    assert_eq!(ANIMAL_SOURCE, public_data::animal::SOURCE);
}

//! C 방식 포팅분 테스트: dev `test_symptom_c.py`·`test_search.py`·`test_chat_guard.py` 케이스.
//!
//! DB 없이 도는 순수 함수·SQL 글자 테스트만 둔다 (검색 실행은 DB가 있어야 해서 글자만 본다).

use regex::Regex;

use ufill::rag::retriever::{
    _word_pattern, is_efficacy_word_sql, search_by_efficacy_words_query, search_section_sql,
};
use ufill::rules::chat_guard::{
    check_message, compact_code_lists, is_thought_leak, ungrounded_numbers,
};
use ufill::rules::symptoms::{
    SYMPTOM_CONSULT, SymptomDrug, efficacy_quote, keyword_excerpts, symptom_evidence,
    symptom_evidence_full, symptom_observation, symptom_observation_full,
};

fn found(word: &str, body: &str) -> bool {
    Regex::new(&_word_pattern(word)).unwrap().is_match(body)
}

// ---------- dev test_search.py::test_efficacy_word_pattern ----------

#[test]
fn word_pattern_matches_only_at_word_start() {
    assert!(found("심근경색", "이 약은 심근경색, 뇌경색에 사용합니다."));
    assert!(found("역류성식도염", "위산과다, 역류성 식도염")); // 띄어쓰기는 무시
    assert!(found("당뇨", "당뇨병에 사용합니다."));
    // 다른 낱말 한가운데에 있는 글자는 아니다
    assert!(!found("반하", "염증을 수반하는 피부염"));
    assert!(!found("코티손", "하이드로코티손"));
    assert!(!found("a.c", "abc"));
}

// ---------- SQL 글자 (DB 없이 실행 SQL 모양만 본다) ----------

#[test]
fn search_section_sql_queries_chunks_per_drug() {
    let sql = search_section_sql();
    assert!(sql.contains("drug_chunks"));
    assert!(sql.contains("<=> $1"));
    assert!(sql.contains("d.kind = 'human'"));
    assert!(sql.contains("etc_otc")); // 일반의약품만 좁힘
    assert!(sql.contains("ILIKE ANY")); // 효능 낱말 좁힘
    assert!(sql.contains("DISTINCT ON (drug_id)")); // 약 하나당 하나
    assert!(sql.contains("ORDER BY length(body) LIMIT 1")); // 가장 짧은 항목 본문
}

#[test]
fn is_efficacy_word_sql_reads_efficacy_text() {
    let sql = is_efficacy_word_sql();
    assert!(sql.contains("split_part")); // DUR은 성분 앞까지만
    assert!(sql.contains("~* $1"));
    assert!(sql.contains("ANY(ingredients)")); // 성분 이름은 제외
}

#[test]
fn efficacy_words_query_binds_patterns_in_order() {
    let words = vec!["두통".to_string(), "치통".to_string()];
    let (sql, binds) = search_by_efficacy_words_query(&words);
    assert_eq!(binds.len(), 3); // 낱말 정규식 2 + 합친 정규식 1
    assert!(binds[0].starts_with("(^|"));
    assert!(binds[0].contains("두통".chars().next().unwrap()));
    assert!(binds[2].starts_with("(?:"));
    assert!(sql.contains("found"));
    assert!(sql.contains("regexp_replace"));
    assert!(sql.contains("~* $1"));
    assert!(sql.contains("~* $2"));
    assert!(sql.contains("length(body)")); // 짧은 효능 글이 먼저
}

// ---------- dev test_chat_guard.py 응급 (분량어·코피 계속) ----------

#[test]
fn emergency_detects_quantity_overdose_and_bleeding() {
    for text in [
        "타이레놀 한 통 다 먹었어",
        "수면제 30알 먹었어",
        "과다복용한 것 같아",
        "아이가 경련을 해요",
        "자해하고 싶어",
        "말이 어눌해지고 팔다리에 힘이 빠져",
        "코피가 한 시간째 안 멈춰",
        "코피가 계속 안 멈춰요",
        "출혈이 멈추지 않아요",
    ] {
        assert!(check_message(text).emergency, "{text}");
    }
    for text in [
        "약 다 먹었어요",                 // 복약 완료
        "한 번에 몇 알까지 먹어도 돼요?", // 용량 질문
        "경련 부작용 있어?",              // 부작용 정보 질문
        "과다 복용하면 어떻게 돼?",       // 과다복용 정보 질문
        "와파린 먹으면 피가 잘 안 멈춰?", // 성질을 묻는 말
    ] {
        assert!(!check_message(text).emergency, "{text}");
    }
}

// ---------- dev test_symptom_c.py::test_emergency_numbers_pass_number_check_but_doses_do_not ----------

#[test]
fn emergency_numbers_pass_but_doses_do_not() {
    assert_eq!(
        ungrounded_numbers("바로 119에 전화하세요.", "자료"),
        Vec::<String>::new()
    );
    assert_eq!(
        ungrounded_numbers("112에 연락하세요.", "자료"),
        Vec::<String>::new()
    );
    assert_eq!(
        ungrounded_numbers("109에 상담하세요.", "자료"),
        Vec::<String>::new()
    );
    assert_eq!(
        ungrounded_numbers("한 번에 500mg 드세요.", "자료"),
        vec!["500".to_string()]
    );
}

// ---------- dev test_symptom_c.py::test_thought_leak_is_english_only_line ----------

#[test]
fn thought_leak_is_english_only_line() {
    assert!(is_thought_leak("- Did I use only the provided info"));
    assert!(is_thought_leak("*Wait, the prompt says if the user asked"));
    assert!(!is_thought_leak("탁센은 NSAIDs 계열이에요"));
    assert!(!is_thought_leak("NSAIDs"));
}

// ---------- dev test_symptom_c.py compact_code_lists 두 가지 ----------

#[test]
fn compact_code_lists_reads_one_line_evidence() {
    let text = "두통약이에요.\n\n**근거** 우리 약 데이터에서 효능 글이 '두통'과 잘 맞는 약이에요: **세토펜정(아세트아미노펜)**, \
        **게보린정**. 효능 원문은 근거 카드를 누르면 볼 수 있어요.\n\n**고른 기준** …";
    assert_eq!(
        compact_code_lists(text),
        "두통약이에요.\n\n[앞 답에서 보여 준 약: 세토펜정(아세트아미노펜), 게보린정]"
    );
}

#[test]
fn compact_code_lists_keeps_only_drug_names() {
    let symptom = "두통약이에요.\n\n**근거** 우리 약 데이터에서 …\n- **세토펜정(아세트아미노펜)** — 효능 원문: “x”\n\
        - **게보린정** — 효능 원문: “y”\n\n**고른 기준** …\n\n어떤 약이 맞는지 …";
    assert_eq!(
        compact_code_lists(symptom),
        "두통약이에요.\n\n[앞 답에서 보여 준 약: 세토펜정(아세트아미노펜), 게보린정]"
    );
    let record = "최근 기록이에요.\n\n**2026년 12월 11일에 받은 약**\n- **클래신정** — 감염증\n\n\
        **2026년 11월 20일에 받은 약**\n- **자낙스정** · 마약류(향정신성의약품) — 불안\n\n\
        그 전 3일치 기록은 '내 정보'에서 볼 수 있어요.";
    assert_eq!(
        compact_code_lists(record),
        "최근 기록이에요.\n\n[앞 답에서 보여 준 내 약 — 2026년 12월 11일: 클래신정 / 2026년 11월 20일: 자낙스정(마약류)]"
    );
    assert_eq!(compact_code_lists("목록 없는 답"), "목록 없는 답");
}

// ---------- dev test_symptom_c.py::test_keyword_excerpts_cuts_around_each_word ----------

#[test]
fn keyword_excerpts_cuts_around_each_word() {
    let text = format!("{}{}{}", "가".repeat(50), "졸음", "나".repeat(50));
    assert_eq!(
        keyword_excerpts(&text, "졸음", 5, 2),
        vec!["…가가가가가졸음나나나나나…"]
    );
    assert_eq!(
        keyword_excerpts("두통, 구역", "졸음", 30, 2),
        Vec::<String>::new()
    );
    assert_eq!(
        keyword_excerpts("진정, 졸음", "졸음, 진정", 30, 2),
        vec!["진정, 졸음"]
    );
}

// ---------- dev test_symptom_c.py::test_efficacy_quote_skips_list_number ----------

#[test]
fn efficacy_quote_skips_list_number() {
    let drug = SymptomDrug::new(
        "시네츄라시럽",
        "1. 다음 질병으로 인한 기침, 가래 : 급성 상기도 감염\n2. 급성 기관지염",
    );
    assert_eq!(
        efficacy_quote(&drug),
        "다음 질병으로 인한 기침, 가래 : 급성 상기도 감염"
    );
    assert_eq!(
        efficacy_quote(&SymptomDrug::new(
            "가",
            "이 약은 두통에 사용합니다. 다른 문장."
        )),
        "이 약은 두통에 사용합니다."
    );
}

// ---------- C 방식 자리 옮김 (where·section·matched·basis·quotes·closing) ----------

#[test]
fn observation_full_writes_c_style_source() {
    let terms = vec!["두통".to_string()];
    let drugs = vec![SymptomDrug::new("두통정", "두통에 쓴다.")];
    // 기존 4인자판은 식약처 e약은요 기본값과 같다
    assert_eq!(
        symptom_observation(&terms, &drugs, "머리 아파", &[]),
        symptom_observation_full(
            &terms,
            &drugs,
            "머리 아파",
            &[],
            "식약처 e약은요",
            "효능",
            "적힌"
        )
    );
    // C 방식: 우리 약 데이터의 그 항목 + 리랭커
    let obs = symptom_observation_full(
        &terms,
        &drugs,
        "머리 아파",
        &[],
        "우리 약 데이터",
        "효능",
        "맞는",
    );
    assert!(
        obs.contains("우리 약 데이터에서 효능 글이 '두통'과 잘 맞는 약 1개:"),
        "{obs}"
    );
}

#[test]
fn evidence_full_writes_names_only_without_closing() {
    let terms = vec!["두통".to_string()];
    let drugs = vec![SymptomDrug::new("두통정", "두통에 쓴다.")];
    // 기존 4인자판은 기본값과 같다
    assert_eq!(
        symptom_evidence(&terms, &drugs, "머리 아파", &[]),
        symptom_evidence_full(
            &terms,
            &drugs,
            "머리 아파",
            &[],
            "식약처 e약은요",
            "효능",
            "",
            "적힌",
            true,
            true
        )
    );
    let ev = symptom_evidence_full(
        &terms,
        &drugs,
        "머리 아파",
        &[],
        "우리 약 데이터",
        "효능",
        "",
        "맞는",
        false,
        false,
    );
    assert!(ev.contains("**근거**"), "{ev}");
    assert!(ev.contains("**두통정**"), "{ev}");
    assert!(!ev.contains("효능 원문:"), "{ev}"); // 원문은 근거 카드에서 본다
    assert!(!ev.contains(SYMPTOM_CONSULT), "{ev}"); // 끝 안내는 AI가 쓴다
}

// ---------- 묶음 5 A17: 돌려 말한 증상 문장 (dev test_search.py::test_phrase_words) ----------

#[test]
fn phrase_words_maps_sentences_to_label_words() {
    use ufill::rules::search_phrases::phrase_words;
    let found = [
        ("차만 타면 속이 울렁거려요", "멀미"),
        ("버스 타면 자꾸 토할 것 같아요", "멀미"),
        ("속이 메스꺼워요 배를 오래 탔더니", "멀미"),
        ("이가 욱신거려서 못 참겠어요", "치통"),
        ("어금니가 쑤셔요", "치통"),
        ("생리할 때 배가 너무 아파요", "생리통"),
        ("발가락 사이가 가렵고 껍질이 벗겨져요", "무좀"),
        ("허리를 삐끗해서 아파요", "염좌"),
        ("혈압이 높아서 먹는 약", "고혈압"),
    ];
    for (query, want) in found {
        let got = phrase_words(query);
        assert_eq!(got.first().map(String::as_str), Some(want), "{query}");
    }
    // 여러 낱말 돌려줌도 원본과 같다.
    assert_eq!(
        phrase_words("생리할 때 배가 너무 아파요"),
        vec!["생리통", "월경통", "월경곤란"]
    );
}

#[test]
fn phrase_words_rejects_lookalikes_and_non_searches() {
    use ufill::rules::search_phrases::phrase_words;
    // '타는 듯'·'생리식염'·'저혈압'은 전후방탐색 대신 직접 검사로 걸러낸다.
    // 주의·같이 먹기·되나 문장은 약을 찾는 말이 아니라 바꾸지 않는다.
    let others = [
        "배가 타는 듯이 아프고 토할 것 같아요",
        "배 타는 듯이 아프고 토할 것 같아요",
        "차를 마시면 속이 쓰려요",
        "아이가 아파요",
        "머리가 어지러워요",
        "혈압이 낮아서 어지러워요",
        "저혈압이 높은 편",
        "생리가 늦어져요",
        "생리식염수로 배 허리 아픈 곳",
        "혈압이 높으면 먹으면 안 되는 약",
        "감기약 먹고 차 타도 되나요 어지러운데",
        "속이 쓰릴 때 먹는 약",
        "타이레놀",
    ];
    for query in others {
        assert!(phrase_words(query).is_empty(), "{query}");
    }
}

// ---------- 묶음 5 A16: 의미 검색 SQL이 HNSW 인덱스 식을 쓴다 ----------

#[test]
fn vector_sql_uses_halfvec_index_expression() {
    use ufill::rag::retriever::{CANDIDATES, search_by_vector_sql};
    assert_eq!(CANDIDATES, 400);
    let sql = search_by_vector_sql(8, Some(CANDIDATES), false);
    // 인덱스 ix_drug_chunks_embedding_hnsw의 식과 같은 ORDER BY여야 인덱스를 탄다.
    assert!(
        sql.contains("embedding::halfvec(8) <=> CAST($1 AS halfvec(8))"),
        "{sql}"
    );
    assert!(sql.contains("LIMIT 400"), "{sql}");
    assert!(!sql.contains("set_config"), "{sql}"); // ef_search는 트랜잭션에서 따로 건다
    assert!(sql.contains("DISTINCT ON (drug_id)"), "{sql}");
    let kind_sql = search_by_vector_sql(8, Some(CANDIDATES), true);
    assert!(kind_sql.contains("WHERE d.kind = $4"), "{kind_sql}");
    let full = search_by_vector_sql(8, None, false);
    assert!(!full.contains("halfvec"), "{full}"); // 전부 견주기에는 인덱스 식이 없다
}

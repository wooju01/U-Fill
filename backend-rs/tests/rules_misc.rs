//! 규칙 기타 6종 테스트: test_drug_classes.py 케이스 전부 + 나머지 5개 모듈은
//! 원본 docstring·주석에 나온 예시를 단위 테스트로 옮긴 것이다.

use std::collections::HashSet;

use ufill::rules::drug_classes::{asked_drugs, ensure_interaction_caution};
use ufill::rules::intake_limits::{
    Dose, Limit, MedUse, Strength, arrange, daily_strengths, find_long_use, find_over_dose,
    parse_dose, parse_max_qty, parse_pers, route_of_product, to_mg,
};
use ufill::rules::interaction_rules::{
    ContraindicationHit, InteractionRule, MedItem, Taboo, base_ingredient, find_contraindications,
    find_efficacy_duplicates, find_group_duplicates, find_same_ingredients, find_taboo_hits,
    ingredients_from_name, taboo_matches,
};
use ufill::rules::pharmacy_hours::{distance_m, open_status};
use ufill::rules::pill_match::{
    Look, Pill, color_set, form_kind, has_imprint, imprint_key, line_value, needs_refresh,
    same_shape, score_pill, shape_group, similarity,
};
use ufill::rules::symptoms::{
    ALCOHOL_PAINKILLER_NOTE, CLARIFY_REPLY, LASTING_NOTE, SYMPTOM_CONSULT, SYMPTOM_PICK,
    SymptomDrug, alcohol_quote, capability_question, drop_unlisted_drugs, efficacy_quote,
    general_health_question, off_topic_question, only_symptom, pick_drugs, symptom_evidence,
    symptom_observation, symptom_phrase, symptom_query_terms, symptom_request, symptom_terms,
    to_introduction, usage_question, wants_record_import,
};

// ---------- test_drug_classes.py 케이스 전부 ----------
// 아스피린 설명서: 와파린 대신 '항응고제'로 적혀 있다
const ASPIRIN: &str = "[식약처 e약은요] 아스피린프로텍트정100밀리그람 (바이엘코리아)\n\
- 효능: 혈전 생성 억제\n\
- 상호작용: 비스테로이드성 소염진통제는 이 약과 병용 투여 시 출혈이 증가되거나 신기능이 감소될 수 있으므로 함께 사용하지 않습니다.\n\
항응고제, 혈전용해제, 다른 혈소판응집억제제, 지혈제를 복용하는 사람은 의사와 상의하십시오.";
const QUESTION: &str = "와파린이랑 아스피린 같이 먹어도 돼?";

#[test]
fn asked_drugs_in_order() {
    let names: Vec<String> = asked_drugs(QUESTION).into_iter().map(|(n, _)| n).collect();
    assert_eq!(&names[..2], ["와파린", "아스피린"]);
}

#[test]
fn caution_added_when_reply_misses_the_other_drug() {
    // AI 답에 와파린 이야기가 없으면 설명서의 '항응고제' 대목을 원문으로 앞에 붙인다
    let (reply, added) = ensure_interaction_caution(
        "알코올과 먹으면 위장관 손상이 생길 수 있어요.",
        QUESTION,
        ASPIRIN,
    );
    assert!(added);
    assert!(reply.starts_with("아스피린프로텍트정100밀리그람 설명서의 같이 먹을 때 주의에 '"));
    assert!(reply.contains("항응고제") && reply.contains("와파린은 항응고제예요."));
    assert!(reply.contains("상의하세요") && reply.ends_with("위장관 손상이 생길 수 있어요."));
    // 그 대목에 '출혈'이 없으면 출혈 이야기는 지어 붙이지 않는다
    assert!(!reply.contains("출혈이 늘"));
    // 아스피린 자신의 설명서의 '다른 혈소판응집억제제'를 아스피린 안내로 붙이지 않는다
    assert_eq!(reply.matches("설명서의 같이 먹을 때 주의").count(), 1);
}

#[test]
fn no_caution_when_reply_covers_it_or_not_interaction() {
    assert!(
        !ensure_interaction_caution(
            "와파린과 아스피린은 같이 먹으면 출혈 위험이 커져요.",
            QUESTION,
            ASPIRIN
        )
        .1
    );
    assert!(!ensure_interaction_caution("아스피린은 혈전을 막아요.", "아스피린 뭐야?", ASPIRIN).1);
    // 사전에 없는 약이면 그대로
    assert!(!ensure_interaction_caution("x", "타이레놀이랑 아스피린 같이 먹어도 돼?", ASPIRIN).1);
}

// ---------- symptoms: docstring·주석 예시 ----------

#[test]
fn symptom_terms_기본_매핑() {
    assert_eq!(symptom_terms("졸려"), vec!["졸음".to_string()]);
    assert_eq!(
        symptom_terms("머리 아픈데 무슨 약 먹어?"),
        vec!["두통".to_string()]
    );
    // 주석 예시: '술 마시고'는 상황이므로 넣지 않는다 — 졸음만 나온다
    assert_eq!(
        symptom_terms("술 마시고 잠 깨는 약 뭐 있어?"),
        vec!["졸음".to_string()]
    );
}

#[test]
fn symptom_terms_최대_3개() {
    let terms = symptom_terms("두통 기침 콧물 설사 변비");
    assert!(terms.len() <= 3);
    // 질문에 나온 순서와 무관하게 SYMPTOMS 순서
    assert_eq!(terms[0], "두통");
}

#[test]
fn symptom_request_흐릿하면_되묻기() {
    // 주석 예시: '아픈데 무슨 약 먹어?'
    assert_eq!(symptom_request("아픈데 무슨 약 먹어?", false), Some(vec![]));
    // 증상 말이 없으면 None
    assert_eq!(symptom_request("타이레놀 뭐야?", false), None);
    // 병용 질문은 증상 찾기가 아니다
    assert_eq!(symptom_request("같이 먹어도 돼? 머리 아파", false), None);
    // 되묻기 뒤에는 증상만 말해도 찾는다
    assert_eq!(
        symptom_request("머리가 지끈거려요", true),
        Some(vec!["두통".to_string()])
    );
}

#[test]
fn only_symptom_docstring_예시() {
    assert!(only_symptom("두통에 필요한 약"));
    // 주석 예시: '타이레놀 먹었는데 머리 아파'는 약 이름이 남으니 False
    assert!(!only_symptom("타이레놀 먹었는데 머리 아파"));
}

#[test]
fn general_health_question_docstring_예시() {
    assert!(general_health_question("기침이 안 멈춰"));
}

#[test]
fn symptom_phrase_docstring_예시() {
    // 사전 낱말만 뽑으면 '피로'가 되어 영양제가 나온다
    assert_eq!(symptom_phrase("눈의 피로"), "눈의 피로");
    assert_eq!(symptom_phrase("약"), "");
}

#[test]
fn symptom_query_terms_사전밖_해석() {
    // 주석 예시: 사전에 없는 낱말은 몸 부위·꾸밈말('눈이')을 뺀 AI 해석을 그대로 쓴다
    assert_eq!(
        symptom_query_terms("눈이 침침", "눈이 침침해"),
        vec!["침침".to_string()]
    );
}

#[test]
fn pick_drugs_괄호_원인_뒤로() {
    let direct = SymptomDrug::new("두통약정", "두통에 쓴다. 자세한 것은 설명서를 보라.");
    let in_paren = SymptomDrug::new("감기약정", "감기의 여러 증상(콧물, 두통)에 쓴다.");
    let found = vec![("두통".to_string(), vec![in_paren, direct])];
    let picked = pick_drugs(&found, SYMPTOM_PICK);
    assert_eq!(picked[0].name, "두통약정");
}

#[test]
fn efficacy_alcohol_quote_원문() {
    let drug = SymptomDrug {
        name: "약정".to_string(),
        efficacy: "두통에 쓴다. 다음 문장.".to_string(),
        cautions: "주의: 음주가 잦으면 상의하십시오. 다음.".to_string(),
    };
    assert_eq!(efficacy_quote(&drug), "두통에 쓴다.");
    assert!(alcohol_quote(&drug).contains("음주"));
}

#[test]
fn to_introduction_권유_빼기() {
    let out = to_introduction("크로낙정, 아나리바정 등이 있어요. 약사와 상담 후 복용해 보세요.");
    assert!(out.contains("등이 있어요"));
    assert!(!out.contains("복용해 보세요"));
}

#[test]
fn drop_unlisted_drugs_결과밖_약_빼기() {
    // 제형으로 끝나는 이름만 제품명 후보라 타이레놀(놀)은 후보가 아니다 (원본 실측).
    let reply = "크로낙정이 좋아요. 타이레놀이 좋아요.";
    let out = drop_unlisted_drugs(reply, &["크로낙정".to_string()]);
    assert!(out.contains("타이레놀이 좋아요"));
    let reply = "크로낙정이 좋아요. 게보린정이 좋아요.";
    let out = drop_unlisted_drugs(reply, &["크로낙정".to_string()]);
    assert!(out.contains("크로낙정"));
    assert!(!out.contains("게보린정"));
}

#[test]
fn capability_usage_offtopic_record_질문() {
    assert!(capability_question("너 뭐 할 수 있어?"));
    assert!(!capability_question("판콜 기능이 뭐야?"));
    assert!(usage_question("내 약 어떻게 등록해?"));
    assert!(off_topic_question("이번 대통령 선거 누구 뽑아야 돼?", true));
    assert!(wants_record_import(
        "심평원 진료정보 가져오기를 내 정보에 넣고 싶어"
    ));
}

#[test]
fn symptom_observation_evidence_근거() {
    let terms = vec!["두통".to_string()];
    let drugs = vec![SymptomDrug::new("두통약정", "두통에 쓴다.")];
    let obs = symptom_observation(&terms, &drugs, "머리 아파", &[]);
    assert!(obs.contains("'두통'이"));
    assert!(obs.contains("두통에 쓴다."));
    let ev = symptom_evidence(&terms, &drugs, "머리 아파", &[]);
    assert!(ev.contains("**근거**"));
    assert!(ev.contains(SYMPTOM_CONSULT));
    assert!(!ev.contains(LASTING_NOTE));
    // 오래가면 병원 안내가 붙는다
    let lasting = symptom_evidence(&terms, &drugs, "머리 아파 며칠째야", &[]);
    assert!(lasting.contains(LASTING_NOTE));
    let _ = (CLARIFY_REPLY, ALCOHOL_PAINKILLER_NOTE);
}

// 정규식 동등 대체 확인: 술 경계·성 제외·좋아요 guard
#[test]
fn regex_note_술_경계() {
    use ufill::rules::symptoms::{_ALCOHOL_NOTE, ALCOHOL_TALK};
    assert!(ALCOHOL_TALK("술 마시고 잠 깨는 약"));
    assert!(ALCOHOL_TALK("술을 마셨다"));
    // '수술·우회로술·기술'의 술이 아니다
    assert!(!ALCOHOL_TALK("수술 후 주의사항"));
    assert!(!_ALCOHOL_NOTE("관상동맥 우회로술(CABG)"));
    assert!(_ALCOHOL_NOTE("술을 마시는 사람은 상의하십시오"));
    // '_PICK guard: 약사에게 넘기는 문장은 고르는 말로 보지 않는다'는 to_introduction으로 확인
    let out = to_introduction("어떤 약이 적합한지 약사와 상담해 보세요. 크로낙정이 좋아요.");
    assert!(out.contains("약사와 상담해 보세요"));
}

// ---------- interaction_rules: docstring 예시 ----------

fn med(name: &str, ingredients: &[&str], group: Option<&str>) -> MedItem {
    MedItem {
        name: name.to_string(),
        ingredients: ingredients.iter().map(|s| s.to_string()).collect(),
        efficacy_group: group.map(|g| g.to_string()),
    }
}

#[test]
fn base_ingredient_docstring_예시() {
    assert_eq!(base_ingredient("리바록사반(미분화)"), "리바록사반");
    assert_eq!(base_ingredient("세티리진염산염"), "세티리진");
    assert_eq!(base_ingredient("카페인무수물"), "카페인");
    // 떼고 나서 2글자보다 짧아지면 떼지 않는다
    assert_eq!(base_ingredient("나트륨"), "나트륨");
}

#[test]
fn find_contraindications_순서무관() {
    let items = vec![med("A약", &["성분갑"], None), med("B약", &["성분을"], None)];
    let rules = vec![InteractionRule {
        rule_type: "병용금기".to_string(),
        ingredient_a: "성분갑".to_string(),
        ingredient_b: "성분을".to_string(),
        description: "함께 먹으면 안 돼요.".to_string(),
        source: "mock".to_string(),
    }];
    let hits = find_contraindications(&items, &rules);
    assert_eq!(hits.len(), 1);
    assert_eq!(
        hits[0],
        ContraindicationHit {
            item_a: "A약".to_string(),
            item_b: "B약".to_string(),
            ingredient_a: "성분갑".to_string(),
            ingredient_b: "성분을".to_string(),
            description: "함께 먹으면 안 돼요.".to_string(),
            source: "mock".to_string(),
        }
    );
}

#[test]
fn find_efficacy_duplicates_같은효능군() {
    let items = vec![
        med("A약", &["갑"], Some("진통")),
        med("B약", &["을"], Some("진통")),
    ];
    let rules = vec![InteractionRule {
        rule_type: "효능군중복".to_string(),
        ingredient_a: "진통".to_string(),
        ingredient_b: String::new(),
        description: "진통이 겹쳐요.".to_string(),
        source: "mock".to_string(),
    }];
    let hits = find_efficacy_duplicates(&items, &rules);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].efficacy_group, "진통");
    assert_eq!(
        hits[0].item_names,
        vec!["A약".to_string(), "B약".to_string()]
    );
}

#[test]
fn taboo_matches_염_포함관계() {
    let taboo = Taboo {
        ingredient: "와파린나트륨".to_string(),
        products: vec![],
        reason: "출혈".to_string(),
    };
    assert!(taboo_matches(&taboo, "와파린정", &["와파린".to_string()]));
    let by_product = Taboo {
        ingredient: String::new(),
        products: vec!["쿠마딘정".to_string()],
        reason: String::new(),
    };
    assert!(taboo_matches(&by_product, "쿠마딘정", &[]));
    assert!(!taboo_matches(&by_product, "다른약정", &[]));
}

#[test]
fn find_taboo_hits_짝마다한번() {
    // 원본 test_taboo_hit_either_side_and_salt_names 케이스 (한 글자 성분은 규칙상 제외된다).
    let items = vec![
        med("이트라정", &["이트라코나졸"], None),
        med("와파린정", &["와파린나트륨"], None),
    ];
    let taboos = vec![
        None,
        Some(vec![Taboo {
            ingredient: "이트라코나졸".to_string(),
            products: vec![],
            reason: "".to_string(),
        }]),
    ];
    let hits = find_taboo_hits(&items, &taboos);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].item_a, "이트라정");
    assert_eq!(hits[0].ingredient_a, "이트라코나졸");
}

#[test]
fn find_group_duplicates_두개이상() {
    let items = vec![
        med("A약", &["갑"], None),
        med("B약", &["을"], None),
        med("C약", &["병"], None),
    ];
    let groups = vec![
        Some(vec!["진통".to_string()]),
        Some(vec!["진통".to_string()]),
        Some(vec!["소화".to_string()]),
    ];
    let hits = find_group_duplicates(&items, &groups);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].efficacy_group, "진통");
}

#[test]
fn find_same_ingredients_복합제() {
    // 게보린 + 타이레놀 → 아세트아미노펜 (docstring 예시)
    let items = vec![
        med("게보린정", &["아세트아미노펜", "카페인"], None),
        med("타이레놀정", &["아세트아미노펜"], None),
    ];
    let hits = find_same_ingredients(&items);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].ingredient, "아세트아미노펜");
}

#[test]
fn ingredients_from_name_docstring_예시() {
    assert_eq!(
        ingredients_from_name("자렐토정15밀리그램(리바록사반)"),
        vec!["리바록사반".to_string()]
    );
    assert_eq!(
        ingredients_from_name("약정(수출명: Export)"),
        Vec::<String>::new()
    );
}

// ---------- intake_limits: docstring·주석 예시 ----------

#[test]
fn to_mg_docstring_예시() {
    assert_eq!(to_mg("2.4", "그램"), Some(2400.0));
    assert_eq!(to_mg("1", "아이.유"), None);
}

#[test]
fn parse_pers_docstring_예시() {
    assert_eq!(
        parse_pers("1정125.7밀리그램"),
        vec![(1.0, "정".to_string())]
    );
    assert_eq!(
        parse_pers("이 약 20mL 중-1포"),
        vec![(20.0, "mL".to_string()), (1.0, "포".to_string())]
    );
}

#[test]
fn parse_dose_메모와_단위() {
    // 사진·직접 등록 메모 예시: '1회 1정, 식후 30분'
    let dose = parse_dose("", "", "", "1회 1정, 식후 30분", 3).unwrap();
    assert_eq!(
        dose,
        Dose {
            amount: 1.0,
            unit: "정".to_string(),
            times: 3.0
        }
    );
    // 병째로 받는 물약('100mL/병')은 None
    assert_eq!(parse_dose("1", "3", "100mL/병", "", 0), None);
}

#[test]
fn parse_max_qty_docstring_예시() {
    let (parts, _) =
        parse_max_qty("", "캅토프릴 100밀리그램/히드로클로로티아지드 50밀리그램").unwrap();
    assert_eq!(
        parts,
        vec![
            ("캅토프릴".to_string(), 100.0),
            ("히드로클로로티아지드".to_string(), 50.0)
        ]
    );
    // '비고 참고'처럼 하루 mg으로 읽을 수 없으면 None
    assert_eq!(parse_max_qty("", "비고 참고"), None);
}

#[test]
fn route_of_product_주사_바르는약() {
    assert_eq!(route_of_product("주사액"), "injection");
    assert_eq!(route_of_product("연고"), "external");
    assert_eq!(route_of_product("타이레놀정"), "oral");
}

fn strength(name: &str, mg: f64, per: (f64, &str)) -> Strength {
    Strength {
        name: name.to_string(),
        amount_mg: Some(mg),
        pers: vec![(per.0, per.1.to_string())],
        code: String::new(),
        as_name: String::new(),
        as_mg: None,
    }
}

#[test]
fn over_dose_초과_판정() {
    use chrono::NaiveDate;
    let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let uses = vec![MedUse {
        key: "k".to_string(),
        name: "진통정".to_string(),
        start: Some(day),
        days: 3,
        dose: Some(Dose {
            amount: 4.0,
            unit: "정".to_string(),
            times: 3.0,
        }),
        strengths: vec![strength("성분갑", 500.0, (1.0, "정"))],
    }];
    let limits = vec![Limit {
        ingredient: "성분갑".to_string(),
        codes: HashSet::new(),
        size: 1,
        form: "정".to_string(),
        parts: vec![("성분갑".to_string(), 4000.0)],
        days: 0,
        condition: String::new(),
    }];
    // 하루 4정×3회×500mg = 6000mg > 4000mg
    let result = find_over_dose(&uses, &limits, &day, &day);
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].total_mg, 6000.0);
}

#[test]
fn daily_strengths_맞는단위만() {
    let strengths = vec![strength("성분갑", 500.0, (1.0, "정"))];
    let dose = Dose {
        amount: 2.0,
        unit: "정".to_string(),
        times: 1.0,
    };
    assert_eq!(
        daily_strengths(&strengths, &dose)[0].amount_mg,
        Some(1000.0)
    );
    let other = Dose {
        amount: 2.0,
        unit: "포".to_string(),
        times: 1.0,
    };
    assert!(daily_strengths(&strengths, &other).is_empty());
}

#[test]
fn arrange_일찍다시받으면_이어먹기() {
    use chrono::NaiveDate;
    let d1 = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
    let uses = vec![
        MedUse {
            key: "k".to_string(),
            name: "약정".to_string(),
            start: Some(d1),
            days: 10,
            dose: None,
            strengths: vec![],
        },
        MedUse {
            key: "k".to_string(),
            name: "약정".to_string(),
            start: Some(d2),
            days: 10,
            dose: None,
            strengths: vec![],
        },
    ];
    // 10일치 중 8일째에 다시 받음 → 앞 약 다음날부터 먹는 것으로 본다
    let arranged = arrange(&uses);
    assert_eq!(arranged.len(), 2);
    assert_eq!(
        arranged[1].start,
        Some(NaiveDate::from_ymd_opt(2026, 12, 11).unwrap())
    );
}

#[test]
fn long_use_이어먹으면_초과() {
    use chrono::NaiveDate;
    let d1 = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let uses = vec![MedUse {
        key: "k".to_string(),
        name: "약정".to_string(),
        start: Some(d1),
        days: 10,
        dose: None,
        strengths: vec![Strength {
            name: "성분갑".to_string(),
            amount_mg: Some(10.0),
            pers: vec![],
            code: "C1".to_string(),
            as_name: String::new(),
            as_mg: None,
        }],
    }];
    let limits = vec![Limit {
        ingredient: "성분갑".to_string(),
        codes: ["C1".to_string()].into_iter().collect(),
        size: 1,
        form: String::new(),
        parts: vec![],
        days: 7,
        condition: String::new(),
    }];
    let last = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
    let (hits, covered) = find_long_use(&uses, &limits, &d1, &last);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].days, 10);
    assert!(covered.contains("k"));
}

// ---------- pill_match: docstring·주석 예시 ----------

#[test]
fn pill_docstring_예시() {
    // '초록, 투명' → {'초록'}
    assert_eq!(
        color_set("초록, 투명"),
        ["초록".to_string()].into_iter().collect()
    );
    assert_eq!(imprint_key("마크분할선C8"), "C8");
    assert_eq!(form_kind("경질캡슐제"), "경질캡슐");
    assert_eq!(line_value("-"), "-");
    assert_eq!(line_value("없음"), "");
    assert_eq!(similarity("", ""), 1.0);
    assert_eq!(similarity("A", ""), 0.0);
}

#[test]
fn score_pill_다맞으면_100점() {
    let front = Look {
        imprint: "AB".to_string(),
        shape: "원형".to_string(),
        color: "하양".to_string(),
        line: "-".to_string(),
        form: "정제".to_string(),
    };
    let pill = Pill {
        print_front: "AB".to_string(),
        print_back: String::new(),
        drug_shape: "원형".to_string(),
        color_front: "하양".to_string(),
        color_back: String::new(),
        line_front: "-".to_string(),
        line_back: String::new(),
        form_name: "정제".to_string(),
    };
    let m = score_pill(&front, None, &pill);
    assert_eq!(m.score, 100);
    assert!(m.different.is_empty());
}

#[test]
fn same_shape_캡슐_타원장방() {
    // 주석 예시: 사진이 캡슐이고 식약처 약도 캡슐이면 타원형·장방형은 같은 모양
    assert!(same_shape("타원형", "연질캡슐", "장방형", "경질캡슐"));
    assert!(shape_group("", "정제").is_empty());
    assert!(has_imprint(
        &Look {
            imprint: "A".to_string(),
            ..Default::default()
        },
        None
    ));
}

#[test]
fn needs_refresh_docstring_예시() {
    assert!(needs_refresh(Some(50), Some(8.0), true));
    assert!(!needs_refresh(Some(80), Some(30.0), true));
    // 각인을 못 읽은 사진은 자료가 하나도 없을 때만 받는다
    assert!(!needs_refresh(Some(30), Some(30.0), false));
    assert!(needs_refresh(Some(30), None, false));
}

// ---------- pharmacy_hours: docstring 예시 ----------

#[test]
fn open_status_기본() {
    use chrono::NaiveDate;
    let noon = NaiveDate::from_ymd_opt(2026, 12, 21)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    assert_eq!(open_status("0900", "1800", &noon), "open");
    let early = NaiveDate::from_ymd_opt(2026, 12, 21)
        .unwrap()
        .and_hms_opt(8, 0, 0)
        .unwrap();
    assert_eq!(open_status("0900", "1800", &early), "before");
    let night = NaiveDate::from_ymd_opt(2026, 12, 21)
        .unwrap()
        .and_hms_opt(20, 0, 0)
        .unwrap();
    assert_eq!(open_status("0900", "1800", &night), "closed");
    // 시작과 끝이 같으면 모름
    assert_eq!(open_status("0900", "0900", &noon), "unknown");
    // 자정을 넘기면 닫는 시각이 여는 시각보다 작다: 22시~다음날 2시
    let late = NaiveDate::from_ymd_opt(2026, 12, 21)
        .unwrap()
        .and_hms_opt(23, 0, 0)
        .unwrap();
    assert_eq!(open_status("2200", "0200", &late), "open");
}

#[test]
fn distance_m_같은곳은_0() {
    assert_eq!(distance_m(37.5, 127.0, 37.5, 127.0), 0);
    assert!(distance_m(37.5, 127.0, 37.6, 127.0) > 10000);
}

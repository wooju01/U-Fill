//! 7개 모듈(grounding·patient·overview·overview_cells·interactions·food·audience) 포팅 케이스.
//! 원본: `backend/tests/test_chat_guard.py`에서 7개 모듈이 다루는 케이스만 옮겼다.

use serde_json::json;

fn frane_fields() -> serde_json::Value {
    json!({
        "efficacy": ["기관지천식", "알레르기비염"],
        "usage": "성인 1회 112.5mg, 1일 2회 아침·저녁 식후",
        "avoid": ["이 약 성분에 과민반응이 있는 사람", "갈락토오스 불내성이 있는 사람"],
        "caution": [],
        "common_side_effects": ["발진", "두드러기", "두통", "졸음"],
        "serious_side_effects": ["쇼크", "간기능장애"],
        "key_points": ["이미 일어나고 있는 천식발작을 멈추는 약이 아니에요"],
        "interactions": ["이트라코나졸, 에리트로마이신과 같이 먹으면 이 약의 혈중농도가 오를 수 있어요"],
        "special": [],
    })
}

const FRANE: &str = "[식약처 의약품 제품 허가정보] 프라네어캡슐(프란루카스트수화물) (에스케이케미칼(주))\n- 효능: 1. 기관지천식\n2. 알레르기비염\n- 사용법: 성인 : 1회 112.5 mg을 1일 2회 아침, 저녁 식후 경구투여한다.\n- 부작용: 1) 쇼크 : 쇼크 또는 아나필락시스모양 증상이 나타날 수 있으므로 주의깊게 관찰한다.\n3) 간장 : 황달 등을 동반하는 간기능장애가 나타날 수 있으므로 …\n6) 과민반응 : 때때로 발진, 두드러기, 드물게 가려움 …\n7) 정신신경계 : 진전, 때때로 두통, 졸음, 어지러움이 나타날 수 있다.\n- 주의사항: 1. 다음 환자에는 투여하지 말 것.\n1) 이 약 또는 이 약의 구성성분에 과민반응 환자\n2) 이 약은 유당을 함유하고 있으므로, 갈락토오스 불내성 …\n4. 일반적 주의\n1) 이 약은 기관지확장제, 스테로이드제 등과는 달리 이미 일어나고 있는 천식발작을 경감시키는 약물이 아니므로 …\n- 상호작용: 2) CYP3A4를 저해하는 약물(이트라코나졸, 에리트로마이신 등)과 병용투여시 이 약의 혈중농도가 상승할 가능성이 있다.";

const E_DRUG: &str = "[식약처 e약은요] 타이레놀정500밀리그램 (한국존슨앤드존슨)\n- 효능: 감기로 인한 발열 및 동통(통증), 두통, 신경통, 근육통, 월경통에 사용합니다.\n- 주의사항: 매일 세 잔 이상 정기적 음주자가 이 약 또는 다른 해열진통제를 복용할 때는 의사 또는 약사와 상의하세요. 이 약에 과민증 환자는 복용하지 마세요.\n- 부작용: 쇽 증상(호흡곤란, 온몸이 붉어짐, 혈관부기, 두드러기 등), 천식발작, 혈소판감소, 과립구감소, 구역, 구토가 나타날 수 있습니다.";

const WARFARIN: &str = "[식약처 의약품 제품 허가정보] 제일와파린정(와파린나트륨) (제일약품(주))\n- 부작용: 3. 이상반응 1) 혈액계\n(1) 조직 또는 기관으로부터의 치명적이거나 치명적이지 않은 출혈 : 과량투여에 의한 출혈, 위장관 및 요도관 출혈이 나타날 수 있다.\n(3) 백혈구감소증이 나타날 수 있다.\n2) 전신 : 드물게 과민/알레르기 반응, 통증, 부종, 무력증, 발열, 두통, 피로, 졸음, 권태감이 나타날 수 있다.\n5) 간 및 담도계 : 드물게 간효소의 상승, 간염, 황달, 담즙정체성 간손상이 나타날 수 있다.\n";

#[test]
fn test_to_patient_voice_rewrites_clinician_sentences() {
    use ufill::rules::chat_guard::patient::to_patient_voice;

    // 허가정보에서 실제로 나온 문장들
    assert_eq!(
        to_patient_voice("유당을 함유하고 있으므로 갈락토오스 불내성 환자에게는 투여하면 안 돼요."),
        Some(
            "유당을 함유하고 있으므로 갈락토오스 불내성 분은 이 약을 복용하면 안 돼요.".to_string()
        )
    );
    assert_eq!(
        to_patient_voice(
            "황색5호에 과민하거나 알레르기 병력이 있는 환자에게는 신중히 투여해야 해요."
        ),
        Some(
            "황색5호에 과민하거나 알레르기 병력이 있는 분은 복용 전에 의사나 약사에게 꼭 알리세요."
                .to_string()
        )
    );
    assert_eq!(
        to_patient_voice(
            "이미 일어나고 있는 천식발작을 경감시키는 약물이 아니므로, 충분히 설명해야 해요."
        ),
        Some("이미 일어나고 있는 천식발작을 경감시키는 약물이 아니에요.".to_string())
    );
    assert_eq!(
        to_patient_voice("쇼크 증상이 나타날 수 있으므로 주의깊게 관찰해야 해요."),
        Some("쇼크 증상이 나타날 수 있어요.".to_string())
    );
    assert_eq!(
        to_patient_voice("발진 등의 증상이 나타나면 투여를 중지하고 적절한 처치를 해야 해요."),
        Some("발진 등의 증상이 나타나면 바로 의사나 약사에게 알리세요.".to_string())
    );
    // 바꿀 수 없는 의사용 문장은 뺀다
    assert_eq!(
        to_patient_voice("대발작이 일어난 경우에는 스테로이드제를 투여할 필요가 있어요."),
        None
    );
    assert_eq!(
        to_patient_voice("스테로이드를 감량하는 경우에는 충분한 관리하에 천천히 해야 해요."),
        None
    );
    // 환자용 문장은 그대로
    assert_eq!(
        to_patient_voice("두통이 나타날 수 있어요."),
        Some("두통이 나타날 수 있어요.".to_string())
    );
}

#[test]
fn test_patient_voice_reports_dropped() {
    use ufill::rules::chat_guard::patient::patient_voice;

    let (reply, dropped) =
        patient_voice("두통이 나타날 수 있어요. 대발작에는 스테로이드제를 투여할 필요가 있어요.");
    assert_eq!(reply, "두통이 나타날 수 있어요.");
    assert!(dropped);
}

#[test]
fn test_to_patient_voice_explain_need() {
    use ufill::rules::chat_guard::patient::to_patient_voice;

    assert_eq!(
        to_patient_voice(
            "이미 일어나고 있는 천식발작을 경감시키는 약물이 아니므로, 이것을 환자에게 충분히 설명할 필요가 있어요."
        ),
        Some("이미 일어나고 있는 천식발작을 경감시키는 약물이 아니에요.".to_string())
    );
}

#[test]
fn test_patient_voice_keeps_combination_warnings() {
    use ufill::rules::chat_guard::lists::shorten_answer_list;
    use ufill::rules::chat_guard::patient::to_patient_voice;

    // `병용투여를 권고하지 않아요`는 의사용 문장이라고 빼지 않고 환자용 말로 바꾼다
    assert_eq!(
        to_patient_voice("강력한 저해제와 병용투여를 권고하지 않아요."),
        Some("강력한 저해제와 함께 복용하지 않는 것이 좋아요.".to_string())
    );
    assert_eq!(
        to_patient_voice("이 약과 병용투여시 출혈 위험이 커져요."),
        Some("이 약과 함께 복용하면 출혈 위험이 커져요.".to_string())
    );
    // 괄호 속 나열을 줄여도 닫는 괄호는 남긴다
    assert_eq!(
        shorten_answer_list("약(예, 가정, 나정, 다정, 라정, 마정, 바정)은 주의하세요."),
        "약(예, 가정, 나정, 다정, 라정 등)은 주의하세요."
    );
}

#[test]
fn test_patient_voice_drops_only_clinician_item() {
    use ufill::rules::chat_guard::patient::{patient_voice, to_patient_voice};

    // `투여`가 부작용 이름 안에만 있으면 그 항목만 뗀다
    let s = "구역, 구토, 수막강투여 후 급성 폐부종, 구내염 등이 나타날 수 있어요.";
    assert_eq!(
        to_patient_voice(s),
        Some("구역, 구토, 구내염 등이 나타날 수 있어요.".to_string())
    );
    let s = "구역, 구토, 구내염, 수막강투여 후 급성 폐부종 등이 나타날 수 있어요.";
    assert_eq!(
        to_patient_voice(s),
        Some("구역, 구토, 구내염 등이 나타날 수 있어요.".to_string())
    );
    // 나열 밖(서술어)에 의사용 말이 있으면 예전처럼 문장째 뺀다
    assert_eq!(
        to_patient_voice("구역, 구토, 설사가 나타나면 감량해야 해요."),
        None
    );
    let (reply, _) = patient_voice(
        "구역, 구토, 수막강투여 후 급성 폐부종, 구내염 등이 나타날 수 있어요. 상담하세요.",
    );
    assert!(reply.contains("구내염"));
    assert!(!reply.contains("투여"));
}

#[test]
fn test_oral_administration_becomes_patient_words() {
    use ufill::rules::chat_guard::patient::to_patient_voice;

    // `경구투여`는 `복용`으로 바꿔 문장을 살린다
    assert_eq!(
        to_patient_voice("취침 바로 직전에 경구투여해야 효과가 빨라요."),
        Some("취침 바로 직전에 복용해야 효과가 빨라요.".to_string())
    );
}

#[test]
fn test_drop_ungrounded_lists() {
    use ufill::rules::chat_guard::grounding::{drop_ungrounded_lists, ungrounded_list_items};

    let context = "이상반응: 쇼크, 백혈구감소, 혈소판감소, 간기능장애 등이 나타날 수 있다.";
    let ok = "주요 부작용으로는 쇼크, 백혈구감소, 혈소판 감소 등이 있어요.";
    let bad = "타이레놀의 주요 부작용으로는 복통, 구역, 구토, 설사 등이 있어요.";
    assert_eq!(ungrounded_list_items(ok, context), Vec::<String>::new());
    assert_eq!(
        ungrounded_list_items(bad, context),
        vec![
            "복통".to_string(),
            "구역".to_string(),
            "구토".to_string(),
            "설사".to_string()
        ]
    );
    assert_eq!(
        drop_ungrounded_lists(&format!("{ok} {bad}"), context),
        (ok.to_string(), true)
    );
    // 나열이 짧으면(2개 이하) 검사하지 않는다
    assert_eq!(
        ungrounded_list_items("두통, 졸음이 있을 수 있어요.", context),
        Vec::<String>::new()
    );
}

#[test]
fn test_list_items_skip_leading_clause() {
    use ufill::rules::chat_guard::grounding::ungrounded_list_items;

    let context = "프리비투스현탁액 기가렉스연질캡슐 코푸시럽에스 자모 모드코프시럽";
    let sentence = "기침이 멈추지 않는다면, 프리비투스현탁액, 기가렉스연질캡슐, 코푸시럽에스, 자모, 모드코프시럽 중 하나를 복용해 보세요.";
    assert_eq!(
        ungrounded_list_items(sentence, context),
        Vec::<String>::new()
    );
    assert_eq!(
        ungrounded_list_items("두통, 복통, 지어낸통 등이 있어요.", "두통 복통"),
        vec!["지어낸통".to_string()]
    );
}

#[test]
fn test_trim_list_keeps_grounded_items() {
    use ufill::rules::chat_guard::grounding::{drop_ungrounded_lists, trim_ungrounded_list};

    // 지어낸 `혈액 응고 장애`만 떼고 출혈은 남긴다
    let s = "와파린은 출혈, 혈액 응고 장애, 백혈구감소증 등의 부작용이 나타날 수 있어요.";
    assert_eq!(
        trim_ungrounded_list(s, WARFARIN),
        Some("와파린은 출혈, 백혈구감소증 등의 부작용이 나타날 수 있어요.".to_string())
    );
    // 맨 끝 항목
    let s = "와파린은 출혈, 백혈구감소증, 혈액 응고 장애 등이 생길 수 있어요.";
    assert_eq!(
        trim_ungrounded_list(s, WARFARIN),
        Some("와파린은 출혈, 백혈구감소증 등이 생길 수 있어요.".to_string())
    );
    // 절반 넘게 지어냈으면 문장째 뺀다
    assert_eq!(
        trim_ungrounded_list("복통, 구역, 구토, 설사 등이 생겨요.", "출혈"),
        None
    );
    let (reply, changed) =
        drop_ungrounded_lists("복통, 구역, 구토, 설사 등이 생겨요. 상담하세요.", "출혈");
    assert!(changed);
    assert_eq!(reply, "상담하세요.");
}

#[test]
fn test_list_check_allows_small_wording_changes() {
    use ufill::rules::chat_guard::grounding::ungrounded_list_items;

    // `무력감`(설명서: 무력증), `간효소 상승`(설명서: 간효소의 상승), `피로감`(설명서: 피로)은 같은 말
    let s = "드물게 통증, 부종, 무력감, 피로감, 간효소 상승 등이 나타날 수 있어요.";
    assert_eq!(ungrounded_list_items(s, WARFARIN), Vec::<String>::new());
    assert_eq!(
        ungrounded_list_items("출혈, 혈액 응고 장애, 백혈구감소증 등이 있어요.", WARFARIN),
        vec!["혈액 응고 장애".to_string()]
    );
}

#[test]
fn test_serious_side_effect_added_when_missing() {
    use ufill::rules::chat_guard::grounding::{
        ensure_serious_side_effect, serious_side_effect_quote,
    };

    assert_eq!(
        serious_side_effect_quote(WARFARIN),
        Some("조직 또는 기관으로부터의 치명적이거나 치명적이지 않은 출혈".to_string())
    );
    let out = ensure_serious_side_effect("부작용으로는 혈액계에 문제가 생길 수 있어요.", WARFARIN);
    assert!(out.starts_with(
        "설명서에는 '조직 또는 기관으로부터의 치명적이거나 치명적이지 않은 출혈'이 적혀 있어요."
    ));
    // 출혈을 이미 말했으면 그대로
    assert_eq!(
        ensure_serious_side_effect("출혈이 생길 수 있어요.", WARFARIN),
        "출혈이 생길 수 있어요."
    );
    // 쇼크
    let tylenol = "- 부작용: 쇽 증상(호흡곤란, 온몸이 붉어짐), 천식발작이 나타날 수 있다.\n";
    assert_eq!(
        ensure_serious_side_effect("쇼크가 올 수 있어요.", tylenol),
        "쇼크가 올 수 있어요."
    );
    assert!(
        ensure_serious_side_effect("발진이 생길 수 있어요.", tylenol)
            .contains("'쇽 증상(호흡곤란, 온몸이 붉어짐 등)'이 적혀 있어요")
    );
    // 심한 부작용이 없다는 구절, 부작용이 아닌 항목(주의사항의 `중증`)은 쓰지 않는다
    assert_eq!(
        serious_side_effect_quote("- 부작용: 쇽 증상(호흡곤란, 혈압저하 등), 빈혈\n"),
        Some("쇽 증상(호흡곤란, 혈압저하 등)".to_string())
    );
    assert_eq!(
        serious_side_effect_quote("- 부작용: 중대한 이상반응은 보고되지 않았다.\n"),
        None
    );
    assert_eq!(
        serious_side_effect_quote("- 주의사항: 중증 간장애 환자, 쇼크 병력 환자\n"),
        None
    );
}

#[test]
fn test_compose_overview_makes_labeled_lines() {
    use ufill::rules::chat_guard::lists::SUMMARY_CONSULT;
    use ufill::rules::chat_guard::overview::compose_overview;

    let reply = compose_overview(
        Some(&frane_fields()),
        FRANE,
        false,
        Some("프라네어캡슐 정리"),
        true,
        None,
    )
    .unwrap();
    assert!(reply.starts_with("프라네어캡슐 정리\n\n- **효능**: 기관지천식, 알레르기비염에 쓰는 약이에요.\n- **용법**: 설명서에는 "));
    assert!(reply.contains("- **먹으면 안 되는 사람**: 이 약 성분에 과민반응이 있는 사람, 갈락토오스 불내성이 있는 사람"));
    assert!(reply.contains("- **흔한 부작용**: 발진, 두드러기, 두통, 졸음 등"));
    assert!(
        reply.contains("- **드물지만 심한 부작용**: 쇼크, 간기능장애 등. 이런 증상이 나타나면")
    );
    assert!(
        reply.contains("- **꼭 알아 둘 것**: 이미 일어나고 있는 천식발작을 멈추는 약이 아니에요.")
    );
    assert!(reply.contains("- **같이 먹을 때 주의**: 이트라코나졸"));
    assert!(reply.ends_with(SUMMARY_CONSULT));
    // 묶음 사이는 빈 줄
    assert_eq!(reply.matches("\n\n").count(), 5);
}

#[test]
fn test_compose_overview_drops_ungrounded_items() {
    use ufill::rules::chat_guard::overview::compose_overview;

    let mut fields = frane_fields();
    fields["common_side_effects"] = json!(["발진", "변비"]);
    fields["serious_side_effects"] = json!(["심근경색"]);
    fields["avoid"] = json!(["간 질환이 있는 사람"]);
    fields["usage"] = json!("성인 1회 2정, 1일 3회");
    fields["key_points"] = json!(["안전한 약이라 괜찮아요"]);
    let reply = compose_overview(Some(&fields), FRANE, false, None, true, None).unwrap();
    assert!(reply.contains("- **흔한 부작용**: 발진 등"));
    assert!(!reply.contains("변비"));
    assert!(!reply.contains("심한 부작용"));
    assert!(!reply.contains("먹으면 안 되는 사람"));
    assert!(!reply.contains("용법"));
    assert!(!reply.contains("꼭 알아 둘 것"));
}

#[test]
fn test_compose_overview_needs_two_lines() {
    use ufill::rules::chat_guard::overview::compose_overview;

    // 확인된 줄이 하나뿐이면 None (글로 답하는 방식으로 돌아간다)
    // 상호작용 항목이 있으면 AI가 비워도 설명서 괄호 속 약 이름으로 한 줄을 만들므로, 상호작용이 없는 설명서로 본다
    let no_interaction = FRANE.split("\n- 상호작용").next().unwrap();
    assert_eq!(
        compose_overview(
            Some(&json!({"efficacy": ["기관지천식"]})),
            no_interaction,
            false,
            None,
            true,
            None
        ),
        None
    );
    assert_eq!(compose_overview(None, FRANE, false, None, true, None), None);
}

#[test]
fn test_summarize_overview_one_sentence_per_line() {
    use ufill::rules::chat_guard::overview::{
        compose_overview, is_overview_reply, summarize_overview,
    };

    let reply = compose_overview(Some(&frane_fields()), FRANE, false, None, true, None).unwrap();
    assert!(is_overview_reply(&reply));
    assert!(!is_overview_reply("프라네어캡슐은 기관지천식에 쓰여요."));
    let summary = summarize_overview(&reply).unwrap();
    let paragraphs: Vec<&str> = summary.split("\n\n").collect();
    assert!((2..=8).contains(&paragraphs.len()));
    assert_eq!(paragraphs[0], "기관지천식, 알레르기비염에 쓰는 약이에요.");
    assert!(paragraphs.contains(&"흔한 부작용은 발진, 두드러기, 두통 등이에요."));
    assert!(paragraphs.contains(&"이 약 성분에 과민반응이 있는 사람은 먹으면 안 돼요."));
}

#[test]
fn test_summarize_overview_multi_drug_keeps_each_drug() {
    use ufill::rules::chat_guard::overview::{compose_overview, summarize_overview};

    let one = compose_overview(
        Some(&frane_fields()),
        FRANE,
        false,
        Some("[프라네어캡슐]"),
        false,
        None,
    )
    .unwrap();
    let mut other = frane_fields();
    other["efficacy"] = json!(["알레르기비염"]);
    let two = compose_overview(Some(&other), FRANE, false, Some("[다른약]"), false, None).unwrap();
    let summary = summarize_overview(&format!("{one}\n\n{two}")).unwrap();
    assert!(summary.starts_with("[프라네어캡슐]\n기관지천식, 알레르기비염에 쓰는 약이에요."));
    assert!(summary.contains("\n\n[다른약]\n알레르기비염에 쓰는 약이에요."));
}

#[test]
fn test_compose_overview_cleans_copied_label_fragments() {
    use ufill::rules::chat_guard::overview::compose_overview;

    // AI가 설명서 문장을 칸에 그대로 잘라 넣은 경우
    let context = FRANE.replace(
        "2) 이 약은 유당을 함유하고 있으므로, 갈락토오스 불내성 …\n",
        "2) 이 약은 유당을 함유하고 있으므로, 갈락토오스 불내성 …\n2. 다음 환자에는 신중히 투여할 것 이 약은 황색5호(Sunset Yellow FCF)를 함유하고 있으므로 이 성분에 과민한 환자\n7. 소아에 대한 투여 저체중출생아, 신생아, 영아 또는 소아에 대한 안전성은 확립되어 있지 않다(사용경험이 많지 않다.).\n",
    );
    let fields = json!({
        "usage": "성인 : 프란루카스트수화물로서 1회 112.5 mg을 1일 2회 아침, 저녁 식후 경구투여한다. 증상에 따라 적절히 증감한다",
        "avoid": ["이 약은 유당을 함유하고 있으므로, 갈락토오스 불내성 환자", "황색5호 (Yellow 5)"],
        "caution": ["황색5호 (Yellow 5)"],
        "common_side_effects": ["이상반응", "발진"],
        "key_points": [
            "이미 시작된 발작을 멈추는 약이 아니에요",
            "대발작이 일어난 경우는 기관지확장제 또는 스테로이드제를"
        ],
        "interactions": ["CYP3A4를 저해하는 약물", "CYP3A4에 의해 대사되어"],
        "special": ["저체중출생아, 신생아, 영아 또는 소아에 대한 안전성은 확립되어 있지 않다(사용경험이 많지 않다.)"],
    });
    let reply = compose_overview(Some(&fields), &context, false, None, true, None).unwrap();
    // 용법은 첫 문장에서 성분명·`경구투여한다`를 뺀다
    assert!(
        reply
            .contains("- **용법**: 설명서에는 \"성인 1회 112.5 mg을 1일 2회 아침, 저녁 식후\"라고")
    );
    // 앞 이유·괄호 영어·`환자`를 다듬고, `신중히 투여` 쪽 황색5호는 먹으면 안 되는 사람에 넣지 않는다
    assert!(reply.contains("- **먹으면 안 되는 사람**: 갈락토오스 불내성이 있는 사람\n"));
    assert!(reply.contains("- **조심할 사람**: 황색5호"));
    assert!(!reply.contains("Yellow"));
    assert!(reply.contains("- **흔한 부작용**: 발진 등"));
    // 끝맺지 못한 조각은 빼고, `~않다`는 해요체로
    assert!(reply.contains("- **꼭 알아 둘 것**: 이미 시작된 발작을 멈추는 약이 아니에요.\n"));
    assert!(reply.contains("안전성은 확립되어 있지 않아요."));
    assert!(!reply.contains("사용경험"));
    // 상호작용 조각뿐이면 설명서 괄호 속 약 이름으로 안내한다
    assert!(reply.contains("- **같이 먹을 때 주의**: 설명서에 이트라코나졸, 에리트로마이신 등과 함께 쓸 때 주의하라고 적혀 있어요."));
}

#[test]
fn test_compose_overview_splits_cut_terms() {
    use ufill::rules::chat_guard::overview::compose_overview;

    // 설명서 글을 칸 길이까지 잘라 넣음
    let fields = json!({
        "efficacy": ["감기로 인한 발열 및 동통(통증), 두통, 신경통, 근"],
        "common_side_effects": ["쇽 증상(호흡곤란, 온몸이", "구역", "구토"],
        "serious_side_effects": ["천식발작", "혈소판감소"],
    });
    let reply = compose_overview(Some(&fields), E_DRUG, false, None, false, None).unwrap();
    assert!(
        reply.contains(
            "- **효능**: 감기로 인한 발열 및 동통, 두통, 신경통, 근육통에 쓰는 약이에요."
        )
    );
    // 심한 증상(쇽)은 흔한 부작용에 넣지 않고, 조사로 끝난 조각(`온몸이`)도 뺀다
    assert!(reply.contains("- **흔한 부작용**: 구역, 구토 등"));

    let fields = json!({
        "efficacy": frane_fields()["efficacy"].clone(),
        "usage": frane_fields()["usage"].clone(),
        "avoid": frane_fields()["avoid"].clone(),
        "caution": [],
        "common_side_effects": ["쇼크", "혈액계 : 백혈구감소", "발진"],
        "serious_side_effects": ["쇼크", "간장 : 황달, AST, ALT의 상"],
        "key_points": frane_fields()["key_points"].clone(),
        "interactions": frane_fields()["interactions"].clone(),
        "special": [],
    });
    let reply = compose_overview(Some(&fields), FRANE, false, None, true, None).unwrap();
    assert!(reply.contains("- **흔한 부작용**: 발진 등"));
    assert!(reply.contains("- **드물지만 심한 부작용**: 쇼크, 황달 등."));
}

#[test]
fn test_compose_overview_e_drug_people_by_sentence() {
    use ufill::rules::chat_guard::overview::compose_overview;

    let fields = json!({
        "efficacy": ["두통"],
        "avoid": ["매일 세 잔 이상 정기적 음주자", "이 약에 과민증 환자"],
        "caution": ["매일 세 잔 이상 정기적 음주자가 이 약 또는 다른 해열진통제를 복용할", "위장출혈을 일으킬 수 있음", "매일 세 잔 이상 정기적 음주자"],
    });
    let reply = compose_overview(Some(&fields), E_DRUG, false, None, false, None).unwrap();
    assert!(reply.contains("- **먹으면 안 되는 사람**: 이 약에 과민증이 있는 사람\n"));
    assert!(reply.contains("- **조심할 사람**: 매일 세 잔 이상 정기적 음주자"));
    assert!(!reply.contains("복용할"));
    assert!(!reply.contains("위장출혈"));
}

#[test]
fn test_compose_overview_ignores_symptoms_inside_parentheses() {
    use ufill::rules::chat_guard::overview::compose_overview;

    let fields = json!({
        "efficacy": ["두통"],
        "common_side_effects": ["쇽 증상(호흡곤란, 혈압강하, 느린 맥, 식은땀, 부기)", "구토"],
    });
    let reply = compose_overview(
        Some(&fields),
        &(E_DRUG.to_string() + " 혈압강하, 느린 맥, 식은땀, 부기"),
        false,
        None,
        false,
        None,
    )
    .unwrap();
    assert!(reply.contains("- **흔한 부작용**: 구토 등"));
    assert!(!reply.contains("식은땀"));
}

#[test]
fn test_overview_drops_cut_off_pieces() {
    use ufill::rules::chat_guard::overview_cells::{_person, _person_pieces, _terms, _usage};

    // 닫히지 않은 괄호는 그 앞에서 자른다
    assert_eq!(
        _person_pieces(
            "활동적인 궤양형성 또는 명백한 출혈과 관련되는 출혈경향 환자 (출혈의 위",
            None
        )
        .iter()
        .map(|p| _person(p))
        .collect::<Vec<_>>(),
        vec!["활동적인 궤양형성 또는 명백한 출혈과 관련되는 출혈경향이 있는 사람".to_string()]
    );
    // 목록을 한 칸에 넣고 잘렸으면 마지막 조각(`이러한`)을 뺀다
    assert_eq!(
        _person_pieces(
            "감정불안, 고령자, 허약자, 활동성 결핵, 중증 당뇨병, 위장관궤양 질환, 이러한",
            None
        ),
        vec![
            "감정불안".to_string(),
            "고령자".to_string(),
            "허약자".to_string(),
            "활동성 결핵".to_string(),
            "중증 당뇨병".to_string(),
            "위장관궤양 질환".to_string(),
        ]
    );
    // 이어지는 말로 끝난 낱말 조각은 뺀다
    let context = "조직또는기관으로부터의치명적이거나중대한출혈,피부괴사";
    let fields =
        json!({"serious_side_effects": ["조직 또는 기관으로부터의 치명적이거나", "피부괴사"]});
    assert_eq!(
        _terms(&fields, "serious_side_effects", context, "", None),
        vec!["피부괴사".to_string()]
    );
    // 용법: `복용`을 빼면 `…직접`으로 끝나는 경우는 남기고, 끝맺지 못한 괄호 덧말은 뺀다
    assert!(
        _usage(
            "성인은 1회 1~2포씩 1일 3~4회 물 없이 혀 위에 놓고 직접 복용",
            None
        )
        .ends_with("직접 복용")
    );
    assert_eq!(
        _usage(
            "성인 : 1회 112.5 mg을 1일 2회 아침, 저녁 식후 경구투여한다.",
            None
        ),
        "성인 1회 112.5 mg을 1일 2회 아침, 저녁 식후"
    );
    assert_eq!(
        _usage("1일 2~5 mg, 1일 2~10 mg (개인별로 차이가 있으나)", None),
        "1일 2~5 mg, 1일 2~10 mg"
    );
    // 칸 길이(70자)를 다 채운 용법은 마지막 복용량(과 바로 뒤 괄호)까지만
    let cut = "만 12세 이상 소아 및 성인은 1회 1~2포씩 1일 3~4회(4-6시간 마다) 필요 시 물 없이 혀 위에 올려 놓고 녹여서 복";
    assert!(cut.chars().count() >= 69);
    assert_eq!(
        _usage(cut, None),
        "만 12세 이상 소아 및 성인은 1회 1~2포씩 1일 3~4회(4-6시간 마다)"
    );
}

#[test]
fn test_common_side_effects_skip_serious_and_shock_symptoms() {
    use ufill::rules::chat_guard::overview::_overview_line;
    use ufill::rules::chat_guard::overview_cells::_plain;

    let context = "- 부작용: 쇽 증상(호흡곤란, 온몸이 붉어짐, 혈관부기, 두드러기 등), 천식발작, 혈소판감소, 과민증상(얼굴부기, 땀이 남, 저혈압), 구역, 구토, 식욕부진, 발진 등";
    let plain = _plain(context);
    let fields =
        json!({"common_side_effects": ["붉어짐", "혈관부기", "천식발작", "구역", "구토", "발진"]});
    assert_eq!(
        _overview_line("common_side_effects", &fields, context, &plain, false, None),
        Some("구역, 구토, 발진 등".to_string())
    );
}

#[test]
fn test_overview_completes_cut_fields_from_label() {
    use ufill::rules::chat_guard::overview::_overview_line;
    use ufill::rules::chat_guard::overview_cells::_plain;

    let context = "- 효능: 1. 비판막성 심방세동 환자에서 뇌졸중 및 전신 색전증의 위험 감소\n2. 하지의 주요 정형외과 수술(슬관절 또는 고관절 치환술)을 받은 성인 환자의 정맥혈전색전증 예방\n- 사용법: 이 약 10 mg은 식사와 관계없이 투여하며, 15 mg 및 20 mg은 식사와 함께 투여한다.\n- 부작용: 4) 국외 시판후 조사 다음 이상반응들이 보고되었다. 소아: 출혈 후 빈혈, 두통\n- 주의사항: 2. 다음 환자에는 투여하지 말 것.\n1) 이 약의 주성분 또는 구성성분에 과민반응이 있는 환자\n2) 임상적으로 유의한 출혈 환자(예, 두개내 출혈, 위장관 출혈)\n- 상호작용: 강력한 CYP3A4 억제제인 아졸계 항진균제(예, 케토코나졸, 이트라코나졸)의 병용투여를 피한다.";
    let plain = _plain(context);
    let fields = json!({
        "efficacy": ["비판막성 심방세동 환자에서 뇌졸중 및 전신 색전증의 위", "하지의 주요 정형외과 수술(슬관절 또는 고관절 치환술)"],
        "usage": "이 약 10 mg은 식사와 관계없이 투여하며, 15 mg 및 20 mg은 식사와 함께 투여한다.",
        "avoid": ["이 약의 주성분 또는 구성성분에 과민반응이 있는 환자", "임상적으로 유의한 출혈 환자(예, 두개내 출혈, 위장관 출혈)"],
        "common_side_effects": ["국외 시판후 조사 다음 이상", "소아", "출혈 후 빈혈", "두통"],
        "interactions": [],
    });
    assert_eq!(
        _overview_line("efficacy", &fields, context, &plain, false, None),
        Some("비판막성 심방세동 환자에서 뇌졸중 및 전신 색전증의 위험 감소, 하지의 주요 정형외과 수술을 받은 성인 환자의 정맥혈전색전증 예방에 쓰는 약이에요.".to_string())
    );
    // `…함께 투여한다`에서 `투여`만 빼면 `…함께`로 끝나 잘린 것처럼 보인다
    assert!(
        _overview_line("usage", &fields, context, &plain, false, None)
            .unwrap()
            .contains("식사와 함께 복용\"")
    );
    // `있는 환자` → `있는 사람` (`있는이 있는 사람`이 아니게), 괄호가 붙은 `환자`도 바꾸고 괄호 속 쉼표에서 나누지 않는다
    assert_eq!(
        _overview_line("avoid", &fields, context, &plain, false, None),
        Some("이 약의 주성분 또는 구성성분에 과민반응이 있는 사람, 임상적으로 유의한 출혈이 있는 사람(예, 두개내 출혈, 위장관 출혈)".to_string())
    );
    assert_eq!(
        _overview_line("common_side_effects", &fields, context, &plain, false, None),
        Some("출혈 후 빈혈, 두통 등".to_string())
    );
    // 설명서 괄호 속 `(예, 케토코나졸, …)`의 `예`는 약 이름이 아니다
    assert!(
        _overview_line("interactions", &fields, context, &plain, false, None)
            .unwrap()
            .starts_with("설명서에 케토코나졸, 이트라코나졸 등과")
    );
}

#[test]
fn test_overview_joins_items_split_mid_word() {
    use ufill::rules::chat_guard::overview_cells::_join_split_items;

    let context = "효능: 유효균종 황색포도구균, 스트렙토콕쿠스 피오게네스(그룹 A-베타용혈성), 리스테리아\n투여하지 말 것: 마크로라이드계 항생물질에 과민반응의 병력이 있는 환자\n부작용: 발진, 가려움, 복부팽감, 구역";
    assert_eq!(
        _join_split_items(
            &[
                "황색포도구균, 스트렙토콕쿠스 피".to_string(),
                "오게네스(그룹 A-베타용혈성), 리스테리아".to_string()
            ],
            context
        ),
        vec!["황색포도구균, 스트렙토콕쿠스 피오게네스(그룹 A-베타용혈성), 리스테리아".to_string()]
    );
    // 원문에 띄어쓰기가 있던 자리는 띄어서 붙인다
    assert_eq!(
        _join_split_items(
            &[
                "항생물질에 과민반응의".to_string(),
                "병력이 있는 환자".to_string()
            ],
            context
        ),
        vec!["항생물질에 과민반응의 병력이 있는 환자".to_string()]
    );
    assert_eq!(
        _join_split_items(
            &["발진, 복부팽".to_string(), "감, 구역".to_string()],
            context
        ),
        vec!["발진, 복부팽감, 구역".to_string()]
    );
    // 쉼표로 끝났거나 원문에서 이어지지 않는 항목은 붙이지 않는다
    assert_eq!(
        _join_split_items(&["발진,".to_string(), "가려움".to_string()], context),
        vec!["발진,".to_string(), "가려움".to_string()]
    );
    assert_eq!(
        _join_split_items(&["발진".to_string(), "가려움".to_string()], context),
        vec!["발진".to_string(), "가려움".to_string()]
    );
}

#[test]
fn test_compose_overview_uses_given_cell_limits() {
    use std::collections::HashMap;
    use ufill::rules::chat_guard::overview::compose_overview;

    let context = "[식약처 e약은요] 예시정 (예시)\n- 효능: 두통, 치통, 생리통에 사용합니다.\n- 부작용: 발진, 가려움, 구역, 구토, 설사, 복통이 나타날 수 있습니다.";
    let fields = json!({"efficacy": ["두통, 치통, 생리통"], "common_side_effects": ["발진, 가려움, 구역, 구토"]});
    let mut limits = HashMap::new();
    limits.insert("common_side_effects".to_string(), 40);
    let reply =
        compose_overview(Some(&fields), context, false, None, false, Some(&limits)).unwrap();
    assert!(reply.contains("- **흔한 부작용**: 발진, 가려움, 구역, 구토 등"));
}

#[test]
fn test_ensure_warnings_keeps_reply_that_mentions_warning() {
    use ufill::rules::chat_guard::interactions::{ensure_warnings, interaction_warning};

    let sentence = interaction_warning(
        &["와파린", "아스피린"],
        "출혈 위험이 커질 수 있습니다.",
        "병용금기",
    );
    let warning = (
        vec![vec!["와파린".to_string()], vec!["아스피린".to_string()]],
        sentence.clone(),
    );
    let said = "와파린과 아스피린을 함께 먹으면 출혈 위험이 커질 수 있어요.";
    assert_eq!(ensure_warnings(said, std::slice::from_ref(&warning)), said);
    assert!(
        ensure_warnings("의사와 상담하세요.", std::slice::from_ref(&warning))
            .starts_with("와파린과 아스피린은 함께 먹으면 안 되는 조합(병용금기)")
    );
    assert!(warning.1.contains("출혈 위험이 커질 수 있어요.")); // 규칙 설명도 해요체로
}

#[test]
fn test_soften_ungrounded_bans_follows_label_wording() {
    use ufill::rules::chat_guard::interactions::soften_ungrounded_bans;

    let consult = "바르비탈계 약물, 삼환계 항우울제 및 알코올을 투여한 환자, 와파린, 플루클록사실린을 복용하는 환자는 의사 또는 약사와 상의하십시오.";
    let ban = "바르비탈계 약물, 삼환계 항우울제, 알코올과 함께 복용하지 마십시오.\n와파린, 플루클록사실린 등을 투여 받고 있는 사람은 의사 또는 약사와 상의하십시오.";
    let reply = "와파린, 플루클록사실린도 함께 복용하면 안 돼요.";
    let fixed =
        "와파린, 플루클록사실린을 복용 중이라면 이 약을 먹기 전에 의사나 약사와 상의해야 해요.";
    assert_eq!(soften_ungrounded_bans(reply, consult), fixed);
    assert_eq!(soften_ungrounded_bans(reply, ban), fixed);
    // 설명서가 금지로 적은 약은 그대로 금지
    let kept = "타이레놀은 바르비탈계 약물, 삼환계 항우울제, 알코올과 함께 복용하면 안 돼요.";
    assert_eq!(soften_ungrounded_bans(kept, ban), kept);
    // 설명서에서 못 찾은 약이 섞이면 건드리지 않는다
    assert_eq!(
        soften_ungrounded_bans("가나정과 함께 복용하면 안 돼요.", consult),
        "가나정과 함께 복용하면 안 돼요."
    );
}

#[test]
fn test_missing_food_is_not_answered_with_alcohol_caution() {
    use ufill::rules::chat_guard::food::{drop_missing_food_claims, missing_foods};
    use ufill::rules::chat_guard::safety::SAFETY_NOTE;

    let ctx =
        "졸피드정10밀리그램\n- 상호작용: 알코올과 병용하면 진정 효과가 증가하므로 병용하지 않는다.";
    let reply = "콜라랑 졸피뎀이랑 같이 먹으면 안 돼요. 알코올과 함께 복용하면 진정 효과가 증가할 수 있어요.";
    let out = drop_missing_food_claims(reply, "콜라랑 졸피뎀이랑 같이먹어도돼?", ctx);
    assert!(!out.contains("콜라랑 졸피뎀이랑 같이 먹으면 안 돼요"));
    assert!(out.contains("알코올과 함께 복용하면"));
    // `없다`가 먼저, 그다음 `대신` 설명서의 술 주의, 마지막에 약사 확인
    assert!(out.starts_with("찾은 약 설명서에는 콜라에 대한 내용이 없어요. 대신 설명서에는 술(알코올)에 대한 주의가 있어요."));
    assert!(out.ends_with("콜라와 같이 먹어도 되는지는 약사에게 확인해 주세요."));
    // AI가 지시대로 `없다`·약사 확인을 이미 말했으면 그 문장은 남기고 다시 붙이지 않는다
    let good = "찾은 약 설명서에는 우유에 대한 내용이 없어요. 대신 설명서에는 술(알코올)에 대한 주의가 있어요. 술과 함께 먹으면 졸음이 심해질 수 있어요. 우유와 같이 먹어도 되는지는 약사에게 확인해 주세요.";
    assert_eq!(
        drop_missing_food_claims(good, "우유랑 졸피뎀 같이먹으면안돼?", ctx),
        good
    );
    let cut = format!("하지만 알코올은 주의해야 해요.\n\n{SAFETY_NOTE}");
    let out = drop_missing_food_claims(&cut, "커피랑 졸피뎀 같이 먹어도 돼?", ctx);
    assert!(!out.contains("하지만"));
    assert!(!out.contains(SAFETY_NOTE));
    assert!(out.contains("알코올은 주의해야 해요."));
    assert!(out.ends_with("약사에게 확인해 주세요."));
    // 술 종류는 설명서의 알코올·음주 주의로 답한 것이 맞다
    assert_eq!(
        missing_foods("소주랑 졸피뎀 먹어도 돼?", ctx),
        Vec::<String>::new()
    );
    // 자료에 있으면, 또는 낱말 일부(콜라겐)면 건드리지 않는다
    assert_eq!(
        missing_foods("자몽주스랑 먹어도 돼?", "자몽주스와 함께 복용하지 마십시오"),
        Vec::<String>::new()
    );
    assert_eq!(
        missing_foods("콜라겐이랑 먹어도 돼?", ctx),
        Vec::<String>::new()
    );
    // 커피·콜라·녹차는 설명서의 `카페인`으로 적힌 주의가 있으면 있는 것으로 본다
    let caffeine =
        "판피린정\n- 주의사항: 카페인을 함유하는 다른 의약품, 음료와 함께 복용하지 마십시오.";
    assert_eq!(
        missing_foods("커피랑 판피린 먹어도 돼?", caffeine),
        Vec::<String>::new()
    );
    assert_eq!(
        missing_foods("콜라랑 녹차랑 먹어도 돼?", caffeine),
        Vec::<String>::new()
    );
    assert_eq!(
        missing_foods("우유랑 판피린 먹어도 돼?", caffeine),
        vec!["우유".to_string()]
    );
}

#[test]
fn test_no_self_stop_for_prescription_drugs() {
    use ufill::rules::chat_guard::audience::{RX_STOP, no_self_stop, no_self_stop_all};

    assert_eq!(
        no_self_stop(
            "두드러기 증상이 나타났다면 즉시 와파린 복용을 중단하고 의사 또는 약사와 상담하세요."
        ),
        format!("두드러기 증상이 나타났다면 {RX_STOP}")
    );
    assert_eq!(no_self_stop("와파린을 끊으세요."), RX_STOP);
    assert_eq!(
        no_self_stop("출혈이 나타날 수 있어요."),
        "출혈이 나타날 수 있어요."
    );
    assert_eq!(
        no_self_stop_all("출혈이 나타날 수 있어요. 멍이 생기면 약을 그만 드세요."),
        format!("출혈이 나타날 수 있어요. 멍이 생기면 {RX_STOP}")
    );
}

#[test]
fn test_vet_voice_for_animal_answers() {
    use ufill::rules::chat_guard::audience::to_vet_voice;

    // 동물용 약 답변은 상담 대상을 수의사로
    assert_eq!(
        to_vet_voice("자세한 건 의사나 약사와 상담하세요."),
        "자세한 건 수의사와 상담하세요."
    );
    assert_eq!(
        to_vet_voice("복용량은 의사·약사 안내를 따르세요."),
        "복용량은 수의사 안내를 따르세요."
    );
    assert_eq!(
        to_vet_voice("정확한 내용은 의사 또는 약사와 상담하세요."),
        "정확한 내용은 수의사와 상담하세요."
    );
    assert_eq!(
        to_vet_voice("처방한 의사에게 바로 연락하세요."),
        "처방한 수의사에게 바로 연락하세요."
    );
    // 이미 수의사거나 다른 낱말이면 그대로
    assert_eq!(to_vet_voice("수의사와 상담하세요."), "수의사와 상담하세요.");
    assert_eq!(to_vet_voice("의사용 문장"), "의사용 문장");
}

#[test]
fn test_shock_shown_as_shock() {
    use ufill::rules::chat_guard::audience::plain_shock;

    // `쇽`은 쇼크인지 속쓰림인지 헷갈린다
    assert_eq!(
        plain_shock("드물게 쇽, 아나필락시스양 증상이 나타날 수 있어요."),
        "드물게 쇼크, 아나필락시스양 증상이 나타날 수 있어요."
    );
}

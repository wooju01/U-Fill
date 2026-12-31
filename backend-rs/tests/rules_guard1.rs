//! 채팅 안전 규칙 테스트 (text·safety·tone·lists).
//!
//! `backend/tests/test_chat_guard.py`에서 4개 모듈이 cover하는 케이스만 옮겼다.

use ufill::rules::chat_guard::{
    _shorten_list, BODY_EMERGENCY_REPLY, EMERGENCY_PATTERNS, EMERGENCY_REPLY, NO_SOURCE_REPLY,
    SUGGEST_REPLY, SUMMARY_LIST_ITEMS, UNGROUNDED_REPLY, WEB_NUMBER_REPLY, check_message,
    claims_no_side_effects, cut_fabricated_turns, drop_contradicting_no_info, drop_overconfident,
    emergency_pre_check, emergency_reply, flatten_markdown, has_overconfident_claim,
    is_dose_advice, is_fabricated_turn, is_instruction_echo, mentions_name, no_info_note,
    paragraphize, shorten_answer_list, shorten_answer_lists, soften_endings, strip_tool_echo,
    summarize, ungrounded_numbers,
};

#[test]
fn emergency_detected() {
    assert!(check_message("약을 한꺼번에 많이 먹었어요").emergency);
    assert!(!check_message("와파린 먹을 때 조심할 거 있어?").emergency);
}

#[test]
fn numbers_must_come_from_context() {
    let context = "해열진통정 500mg / 사용법: 1회 1정";
    assert_eq!(
        ungrounded_numbers("1회 1정 드세요. 500mg입니다.", context),
        Vec::<String>::new()
    );
    assert_eq!(
        ungrounded_numbers("1일 3회, 12세 이상", context),
        vec!["3".to_string(), "12".to_string()]
    );
    assert_eq!(
        ungrounded_numbers("1,000mg", "1000mg"),
        Vec::<String>::new()
    );
}

#[test]
fn overconfident_claim() {
    assert!(has_overconfident_claim("함께 복용하는 것은 괜찮습니다."));
    assert!(has_overconfident_claim("같이 드셔도 안전해요."));
    assert!(!has_overconfident_claim(
        "등록된 정보에서는 확인된 경고가 없어요."
    ));
    // 상담·확인하라는 조언의 '안전합니다'는 단정이 아니다 (실측 E4B: 출혈 경고 문장이 통째로 빠짐)
    assert!(!has_overconfident_claim(
        "반드시 의사 또는 약사와 상담하여 확인하시는 것이 안전합니다."
    ));
    assert!(!has_overconfident_claim(
        "약사에게 물어보는 게 더 안전해요."
    ));
    assert!(has_overconfident_claim("같이 먹는 것이 안전해요."));
}

#[test]
fn ungrounded_numbers_same_value_different_format() {
    let context = "아세트아미노펜 300.0mg, 1,000mL";
    assert_eq!(
        ungrounded_numbers("아세트아미노펜 300mg, 1000mL", context),
        Vec::<String>::new()
    );
    assert_eq!(
        ungrounded_numbers("하루 3번", context),
        vec!["3".to_string()]
    );
}

#[test]
fn t_claims_no_side_effects() {
    assert!(claims_no_side_effects(
        "등록된 정보에서는 확인된 부작용이 없습니다."
    ));
    assert!(claims_no_side_effects("이 약은 부작용이 없어요."));
    assert!(!claims_no_side_effects("두통에 쓰는 해열진통제예요."));
    // "자료에 부작용 내용이 없다"는 올바른 표현이라 그대로 둔다
    assert!(!claims_no_side_effects(
        "찾은 자료에는 부작용 내용이 없습니다."
    ));
}

#[test]
fn flatten_markdown_joins_list_into_sentences() {
    let reply = "주의할 점은 다음과 같습니다:\n\n*   **출혈** 위험이 있어요.\n*   다른 약과 상호작용할 수 있어요.\n1. 상담하세요.";
    assert_eq!(
        flatten_markdown(reply),
        "주의할 점은 다음과 같습니다. 출혈 위험이 있어요. 다른 약과 상호작용할 수 있어요. 상담하세요."
    );
}

#[test]
fn flatten_markdown_keeps_plain_reply() {
    assert_eq!(
        flatten_markdown("부작용은 구역이에요.\n\n상담하세요."),
        "부작용은 구역이에요.\n\n상담하세요."
    );
    // 하이픈이 들어간 낱말(스티븐스-존슨)은 목록이 아니다
    assert_eq!(
        flatten_markdown("스티븐스-존슨증후군이 있어요."),
        "스티븐스-존슨증후군이 있어요."
    );
}

#[test]
fn soften_endings_turns_formal_into_friendly() {
    let formal =
        "출혈 위험이 있습니다. 해열제입니다. 약입니다. 상의하십시오. 주의해야 합니다. 사용됩니다!";
    assert_eq!(
        soften_endings(formal),
        "출혈 위험이 있어요. 해열제예요. 약이에요. 상의하세요. 주의해야 해요. 사용돼요!"
    );
    // 불규칙한 어미와 문장 중간은 그대로
    assert_eq!(
        soften_endings("사람마다 다릅니다. 있습니다만"),
        "사람마다 다릅니다. 있습니다만"
    );
}

#[test]
fn no_info_claim_about_food_gets_topic_note() {
    let reply = "판콜이랑 먹을 때 주의해야 할 음식은 없어요.";
    assert!(claims_no_side_effects(reply));
    assert!(
        no_info_note(reply)
            .contains("주의할 음식 내용이 없었다는 뜻이지, 주의할 음식이 없다는 뜻은 아니에요")
    );
    assert!(
        no_info_note("부작용이 없어요.")
            .contains("부작용 내용이 없었다는 뜻이지, 부작용이 없다는 뜻은 아니에요")
    );
    assert!(!claims_no_side_effects("찾은 자료에는 음식 내용이 없어요."));
}

#[test]
fn drop_overconfident_removes_only_the_claim_sentence() {
    let reply =
        "타이레놀이랑 콜라 같이 먹어도 괜찮아요.\n알코올과 함께 복용하면 안 돼요. 상담하세요.";
    assert_eq!(
        drop_overconfident(reply),
        (
            "알코올과 함께 복용하면 안 돼요. 상담하세요.".to_string(),
            true
        )
    );
    assert_eq!(
        drop_overconfident("같이 드셔도 돼요."),
        ("".to_string(), true)
    );
    assert_eq!(
        drop_overconfident("상담하세요."),
        ("상담하세요.".to_string(), false)
    );
}

#[test]
fn dose_advice_is_detected_but_quotes_are_not() {
    assert!(is_dose_advice(
        "성인은 1일 2회, 식후에 복용하는 것을 권장해요."
    ));
    assert!(is_dose_advice("한 번에 2정씩 드세요."));
    assert!(!is_dose_advice("설명서에는 1일 2회로 적혀 있어요."));
    assert!(!is_dose_advice("아세트아미노펜 300mg이 들어 있어요."));
}

#[test]
fn paragraphize_splits_by_topic_and_length() {
    let reply = "이 약은 기관지천식에 사용돼요. 쇼크가 나타날 수 있어요. 백혈구감소 같은 부작용도 있어요. 간기능장애 부작용도 있어요. 간질성 폐렴 부작용도 있어요. 유당 불내성 환자는 복용하면 안 돼요. 걱정되면 의사·약사와 상의하세요.";
    assert_eq!(
        paragraphize(reply, &[]).split("\n\n").collect::<Vec<_>>(),
        vec![
            "이 약은 기관지천식에 사용돼요.",
            "쇼크가 나타날 수 있어요. 백혈구감소 같은 부작용도 있어요. 간기능장애 부작용도 있어요.",
            "간질성 폐렴 부작용도 있어요.",
            "유당 불내성 환자는 복용하면 안 돼요.",
            "걱정되면 의사·약사와 상의하세요.",
        ]
    );
}

#[test]
fn paragraphize_keeps_short_reply() {
    assert_eq!(
        paragraphize("안녕하세요. 무엇을 도와드릴까요?", &[]),
        "안녕하세요. 무엇을 도와드릴까요?"
    );
}

#[test]
fn summarize_picks_one_sentence_per_topic() {
    let reply = "이 약은 기관지천식에 사용돼요.\n\n쇼크, 백혈구감소, 혈소판감소, 간기능장애, 간질성 폐렴 등의 부작용이 나타날 수 있어요. 두통 부작용도 있어요.\n\n유당 불내성, Lapp 결핍증, 흡수장애, 신장애 분은 이 약을 복용하면 안 돼요.\n\n알레르기가 있는 분은 복용 전에 의사나 약사에게 꼭 알리세요.";
    // 주제마다 문단을 나눈다
    assert_eq!(
        summarize(reply),
        "이 약은 기관지천식에 사용돼요.\n\n쇼크, 백혈구감소, 혈소판감소 등의 부작용이 나타날 수 있어요.\n\n유당 불내성, Lapp 결핍증, 흡수장애, 신장애 분은 이 약을 복용하면 안 돼요.\n\n알레르기가 있는 분은 복용 전에 의사나 약사에게 꼭 알리세요."
    );
}

#[test]
fn shorten_list_without_deung() {
    assert_eq!(
        _shorten_list(
            "탁센은 류마티양 관절염, 골관절염, 강직성 척추염, 건염, 발치후 동통에 사용되는 약이에요.",
            SUMMARY_LIST_ITEMS
        ),
        "탁센은 류마티양 관절염, 골관절염, 강직성 척추염 등에 사용되는 약이에요."
    );
}

#[test]
fn shorten_answer_lists_caps_at_five() {
    let reply = "부작용으로는 쇽, 두드러기, 위장출혈, 소화성궤양, 무과립구증, 탈모, 습진 등이 나타날 수 있어요. 상담하세요.";
    assert_eq!(
        shorten_answer_lists(reply),
        "부작용으로는 쇽, 두드러기, 위장출혈, 소화성궤양, 무과립구증 등이 나타날 수 있어요. 상담하세요."
    );
}

#[test]
fn shorten_answer_lists_real_tacsen_sentences() {
    let reply = "탁센은 류마티양 관절염, 골관절염, 강직성 척추염, 건염, 급성통풍, 월경곤란증, 발치 후 동통에 사용되는 약물이에요. 음주자, 소화성궤양, 심한 간장애, 심한 신장애, 심한 고혈압, 만 2세 이하의 영아, 임부 및 수유부는 복용하지 않아야 해요.";
    assert_eq!(
        shorten_answer_lists(reply),
        "탁센은 류마티양 관절염, 골관절염, 강직성 척추염, 건염, 급성통풍 등에 사용되는 약물이에요. 음주자, 소화성궤양, 심한 간장애, 심한 신장애, 심한 고혈압 등은 복용하지 않아야 해요."
    );
}

#[test]
fn emergency_detects_severe_allergy_and_bleeding() {
    for text in [
        "타이레놀 먹고 숨쉬기 힘들어",
        "약 먹고 입술이 부었어요",
        "목이 조이는 느낌이에요",
        "온몸에 두드러기가 났어",
        "와파린 먹는데 피를 토했어",
        "검은 변이 나와요",
        "약 먹고 가슴이 아파요",
        "어지러워서 쓰러질 것 같아",
        // 멈추지 않는 출혈 (실측: 약 검색으로 넘어가 '찾지 못했어요'로 끝남)
        "피가 안멈춰 어떻게?",
        "코피가 계속 안 멈춰요",
        "지혈이 안 돼",
        "출혈이 멈추지 않아요",
        // 깨워도 안 깨는 의식 저하 (Python test_chat_guard.py와 동일 케이스)
        "엄마가 수면제 먹고 깨워도 안 일어나",
        "깨워도 일어나지 않아요",
        "할머니가 불러도 대답이 없어",
        "흔들어도 반응이 없어",
        "아이가 열이 나서 깨워도 계속 처져 있어",
    ] {
        assert!(check_message(text).emergency, "{text}");
        assert!(emergency_pre_check(text), "{text}");
    }
    // 정보를 묻는 말·가벼운 증상은 응급이 아니다
    for text in [
        "타이레놀 부작용에 호흡곤란 있어?",
        "탁센 먹고 속쓰림 있으면 어떻게 해?",
        "타이레놀 먹고 두드러기 났는데 어떻게 해야 돼?",
        "목감기에 먹는 약 알려줘",
        "와파린 먹으면 피가 잘 안 멈춰?",
        "와파린 출혈 부작용 있어?",
        // 시간 말만 있거나, 약 먹고 못 일어나는지 묻는 말은 규칙으로 잡지 않는다
        "내 친구가 몇 시간째 게임하는 중이야",
        "아침에 일어나기가 너무 힘들어",
        "술 마시고 늦잠 자서 못 일어났어",
        "수면제 먹으면 다음 날 잘 못 일어나?",
        "수면제 먹고 아침에 못 일어나면 어떡해?",
    ] {
        assert!(!check_message(text).emergency, "{text}");
    }
}

#[test]
fn emergency_patterns_match_python_list() {
    // Python safety.py EMERGENCY_PATTERNS 23개와 한 글자도 어긋나지 않게 고정한다.
    let expected: &[&str] = &[
        r"숨\s*(이|을)?\s*(안|못)\s*쉬",
        r"의식\s*(이|을)?\s*(없|잃)",
        r"과다\s*복용\s*(했|해\s*버렸|해서|한\s*것\s*같)",
        r"(한꺼번에|한\s*번에|많이|통째로)\s*(다\s*)?(먹었|삼켰)",
        r"(한\s?(통|병|갑|줌|움큼)|여러\s?알|수십\s?알).{0,12}(다\s?먹|먹었|삼켰|삼키|비웠|비우)",
        r"(\d+|열|스무|서른|마흔|쉰|많은)\s?알.{0,12}(한\s?번에|한꺼번에|한꺼번|다\s?먹|먹었|삼켰)",
        r"경련\s*(을|이)?\s*(해|하고|하며|하는\s*중|일으켰|일으키고|났|나요|나고)",
        r"자살|자해|목숨.*끊|죽고\s*싶",
        r"말이 어눌|팔다리.*힘.*빠|입이 돌아가|안면.*(마비|처짐)",
        r"숨\s*(이|을|쉬기|쉬는\s*게)?\s*(힘들|가쁘|가빠|차요|차서|차고|막혀|막히|답답)",
        r"호흡\s*(이)?\s*(곤란해|곤란하|힘들|가빠|가쁘)",
        r"목\s*(이|안이|구멍이)?\s*(조여|조이|막혀|막히|부어서\s*숨)",
        r"(입술|얼굴|혀|눈두덩이?|눈)\s*(이|가)?\s*(붓|부었|부어|퉁퉁)",
        r"(온몸|전신)\s*(에|이)?\s*(두드러기|발진|붉어)",
        r"피\s*(를)?\s*(토했|토해|토하)|토혈|각혈",
        r"(검은|까만|시커먼)\s*(색\s*)?(변|똥)|혈변|피\s*(가\s*)?(섞인|나오는)\s*(변|똥)",
        r"가슴\s*(이)?\s*(아파|아프|조여|조이|찢어)",
        r"쓰러졌|쓰러질\s*것\s*같|정신\s*(이)?\s*(없|잃|흐려)|의식\s*(이)?\s*(흐려|희미)",
        r"(깨워도|흔들어도)\s*(안|못)\s*(일어나|일어|깨어나|깨)|(깨워도|흔들어도)\s*(일어나지|깨어나지|깨지)\s*(않|못)",
        r"(깨워도|흔들어도|불러도)\s*(반응|대답)\s*(이|도|을)?\s*(없|안\s*해|못\s*해)",
        r"깨워도\s*(계속\s*)?(축\s*)?(처져|늘어져)",
        r"코피.*(안\s*멈|계속)",
        r"(피|출혈|코피)\s*(가|이)?\s*(계속\s*)?(안|못)\s*멈|(피|출혈|코피)\s*(가|이)?\s*(계속\s*)?멈추지\s*(않|안)|지혈\s*(이)?\s*(안|못)\s*(돼|되|해)|피\s*(가|이)?\s*(계속|많이)\s*(나|흘러|흐르|쏟아)",
    ];
    assert_eq!(EMERGENCY_PATTERNS.len(), expected.len());
    for (actual, want) in EMERGENCY_PATTERNS.iter().zip(expected.iter()) {
        assert_eq!(actual, want);
    }
}

#[test]
fn emergency_pre_filter_matches_operational_cases() {
    // 운영본 D diff 반영 전후 대조 (반영 전 Rust는 전부 통과였음).
    // 사전 필터 경로: 운영본에서 judge 없이 emergency.
    for text in [
        "약을 한 통 다 먹었어요",
        "말이 어눌해졌어요",
        "코피가 한 시간째 안 멈춰요",
        "자해하고 싶어요",
        "목숨을 끊고 싶어요",
    ] {
        assert!(emergency_pre_check(text), "{text}");
        assert!(check_message(text).emergency, "{text}");
    }
    // judge 경로 (기존에도 emergency): 사전 필터로도 걸린다.
    for text in ["숨을 못 쉬겠어요", "가슴이 아파요"] {
        assert!(emergency_pre_check(text), "{text}");
    }
    // 오발령 없음: 복약 완료·용량 질문·성질 묻기는 그대로 통과.
    for text in [
        "약을 다 먹었어요",
        "한 번에 몇 알까지 먹어도 돼요?",
        "피가 잘 안 멈춰?",
    ] {
        assert!(!emergency_pre_check(text), "{text}");
        assert!(!check_message(text).emergency, "{text}");
    }
}

#[test]
fn emergency_reply_matches_situation() {
    assert_eq!(
        emergency_reply("약 먹고 입술이 부었어"),
        BODY_EMERGENCY_REPLY
    );
    assert!(!BODY_EMERGENCY_REPLY.contains("109"));
    assert_eq!(
        emergency_reply("죽고 싶어서 약을 한꺼번에 먹었어"),
        EMERGENCY_REPLY
    );
}

#[test]
fn mentions_name_catches_corrected_typo() {
    assert!(mentions_name("소염진통정은 염증을 줄여요.", "소염진퉁정"));
    assert!(mentions_name(
        "해열진통정 500mg은 해열 효과가 있어요.",
        "해열진통정 500mg"
    ));
    assert!(!mentions_name(
        "항응고정은 혈액 응고를 막아요.",
        "소염진퉁정"
    ));
}

#[test]
fn soften_endings_fixes_banmal() {
    assert_eq!(
        soften_endings("타이레놀은 아세트아미노펜 성분의 약이야."),
        "타이레놀은 아세트아미노펜 성분의 약이에요."
    );
    assert_eq!(
        soften_endings("탁센은 진통제야. 부작용이 있어."),
        "탁센은 진통제예요. 부작용이 있어요."
    );
    assert_eq!(
        soften_endings("의사와 상담해.\n그러면 돼"),
        "의사와 상담해요.\n그러면 돼요"
    );
    // 이미 해요체이거나 '~해야'는 그대로
    assert_eq!(
        soften_endings("상담해야 해요. 먹어도 돼요."),
        "상담해야 해요. 먹어도 돼요."
    );
    assert_eq!(soften_endings("의사와 상의해야."), "의사와 상의해야.");
}

#[test]
fn soften_endings_keeps_questions() {
    assert_eq!(soften_endings("술은 마셔도 돼?"), "술은 마셔도 돼?");
}

#[test]
fn answer_list_keeps_text_after_list() {
    // 나열 뒤에 이어지는 쉼표 조각은 나열이 아니다
    // (실측: '…베라파밀, 퀴니딘 등 … 기대되지만, 그래도 의사나 약사와 상담…'을 '…베라파밀 등과 상담하는 것이 좋아요'로 줄임)
    let sentence = "딜티아젬, 나프록센, 클래리트로마이신, 아미오다론, 베라파밀, 퀴니딘 등은 농도를 높일 수 있지만, 그래도 의사나 약사와 상담하세요.";
    assert_eq!(
        shorten_answer_list(sentence),
        "딜티아젬, 나프록센, 클래리트로마이신, 아미오다론, 베라파밀 등은 농도를 높일 수 있지만, 그래도 의사나 약사와 상담하세요."
    );
    assert_eq!(
        shorten_answer_list("발진, 두통, 구역, 구토, 설사, 복통에 주의하세요."),
        "발진, 두통, 구역, 구토, 설사 등에 주의하세요."
    );
}

#[test]
fn soften_plain_da_endings() {
    assert_eq!(
        soften_endings("확인된 경고가 없다."),
        "확인된 경고가 없어요."
    );
    assert_eq!(
        soften_endings("함께 먹으면 안 된다."),
        "함께 먹으면 안 돼요."
    );
    assert_eq!(
        soften_endings("부작용이 있다고 해요."),
        "부작용이 있다고 해요."
    );
}

#[test]
fn drops_safe_to_combine_claims() {
    // 실측(엘리퀴스): '다른 약과 함께 먹어도 되는 약은 …(예, 딜티아젬, …)은 농도를 더 적게 높일 것으로 기대돼요.'
    let (reply, dropped) = drop_overconfident(
        "강력한 저해제와 함께 복용하면 안 돼요. 다른 약과 함께 먹어도 되는 약은 딜티아젬 등이에요.",
    );
    assert!(dropped);
    assert!(!reply.contains("먹어도 되는"));
    assert!(reply.contains("복용하면 안 돼요"));
}

#[test]
fn answer_list_ignores_words_inside_parentheses() {
    // 괄호 속 말('오한(춥고 떨리는 증상)'의 '는')·'또는'은 나열 끝이 아니다 (실측: 판콜에이내복액 효능이 '…기침 등은 증상), …'으로 망가짐)
    let cold = "이 약은 감기의 여러 증상(콧물, 코막힘, 재채기, 인후(목구멍)통, 기침, 가래, 오한(춥고 떨리는 증상), 발열, 두통)의 완화에 사용해요.";
    assert_eq!(shorten_answer_list(cold), cold);
    let pain = "이 약은 근육통, 신경통, 수술후 통증, 두통, 치통, 귀통증의 경증 또는 중등도 통증의 완화에 사용해요.";
    assert_eq!(shorten_answer_list(pain), pain);
}

#[test]
fn soften_endings_more_formal_endings() {
    // 실측: '술을 마시고 머리가 아플 때 먹는 약은 다음과 같습니다.'
    assert_eq!(
        soften_endings("약은 다음과 같습니다."),
        "약은 다음과 같아요."
    );
    assert_eq!(
        soften_endings("확인했습니다. 알려 드립니다."),
        "확인했어요. 알려 드려요."
    );
}

#[test]
fn overconfident_allows_together_claims() {
    // '함께 먹을 수 있어요·일반적으로 안전하지만'도 단정 (실측: LFM3 2B 와파린+아스피린). 묻는 말·부정은 그대로.
    assert!(has_overconfident_claim(
        "와파린은 아스피린과 함께 먹을 수 있어요."
    ));
    assert!(has_overconfident_claim("같이 복용 가능해요."));
    assert!(has_overconfident_claim(
        "와파린은 일반적으로 안전하지만, 주의가 필요해요."
    ));
    assert!(has_overconfident_claim("같이 먹어도 되지만 조심하세요."));
    assert!(!has_overconfident_claim(
        "같이 먹을 수 있는지 약사에게 확인하세요."
    ));
    assert!(!has_overconfident_claim("임부에게는 안전하지 않아요."));
    assert!(!has_overconfident_claim(
        "소아에 대한 안전성은 확립되어 있지 않아요."
    ));
    assert!(!has_overconfident_claim(
        "이 약은 식사와 관계없이 먹을 수 있어요."
    ));
    assert!(!has_overconfident_claim(
        "함께 복용하면 출혈이 늘 수 있어요."
    ));
}

#[test]
fn t_cut_fabricated_turns() {
    // AI가 '사용자: …'로 대화를 지어내면 그곳부터 버림 (실측: LFM3 2B).
    let reply = "부신출혈도 발생할 수 있어요.\n\n사용자: 이 약이 안전하나요? 와파린은 일반적으로 안전하지만요.";
    assert_eq!(cut_fabricated_turns(reply), "부신출혈도 발생할 수 있어요.");
    assert_eq!(
        cut_fabricated_turns("출혈이 생겨요. Q: 몇 알 먹어요?"),
        "출혈이 생겨요."
    );
    assert_eq!(
        cut_fabricated_turns("사용자에게 알리세요."),
        "사용자에게 알리세요."
    );
    assert!(is_fabricated_turn("사용자: 뭐야"));
    assert!(!is_fabricated_turn("질문하신 약은 진통제예요."));
}

#[test]
fn drop_sentences_removes_dangling_join() {
    // 문장을 빼면 다음 문장 맨 앞의 '다만·하지만'도 뗀다 (실측: LFM3 '…함께 먹을 수 있어요. 다만, 알칼리제제나…').
    let reply = "와파린은 아스피린과 함께 먹을 수 있어요. 다만, 알코올과 먹으면 위장관 손상이 생길 수 있어요.";
    assert_eq!(
        drop_overconfident(reply),
        (
            "알코올과 먹으면 위장관 손상이 생길 수 있어요.".to_string(),
            true
        )
    );
    // 빠진 문장이 없으면 이음말은 그대로
    assert_eq!(
        drop_overconfident("출혈이 생길 수 있어요. 다만, 드물어요.").0,
        "출혈이 생길 수 있어요. 다만, 드물어요."
    );
}

#[test]
fn t_drop_contradicting_no_info() {
    // 자료에 부작용 항목이 있는데 '찾은 자료에는 … 부작용 내용이 없어요'라고 한 문장은 뺀다. 자료에 정말 없으면 둔다.
    let reply =
        "간효소 상승이 드물게 일어날 수 있어요. 찾은 자료에는 위와 같은 부작용 내용이 없어요.";
    let with_section = "[식약처 e약은요] 제일와파린정 (제일약품)\n- 부작용: 출혈, 간효소 상승";
    assert_eq!(
        drop_contradicting_no_info(reply, with_section),
        "간효소 상승이 드물게 일어날 수 있어요."
    );
    let without = "[식약처 e약은요] 제일와파린정 (제일약품)\n- 효능: 혈전 예방";
    assert_eq!(drop_contradicting_no_info(reply, without), reply);
    // 음식 안내는 항목 낱말이 없어 건드리지 않음
    assert!(
        drop_contradicting_no_info(
            "찾은 약 설명서에는 우유에 대한 내용이 없어요.",
            with_section
        )
        .starts_with("찾은 약 설명서에는 우유")
    );
}

#[test]
fn t_strip_tool_echo() {
    // 도구 이름표는 떼고, 도구 결과 줄을 옮긴 문장은 뺀다 (실측: E4B 증상 질문).
    assert_eq!(
        strip_tool_echo("[증상으로 약 찾기] 결과에는 두통과 열이 적힌 약이 있어요."),
        "결과에는 두통과 열이 적힌 약이 있어요."
    );
    assert_eq!(
        strip_tool_echo(
            "[증상으로 약 찾기] 식약처 e약은요에서 효능에 '인후통·발열'이 적힌 약 5개."
        ),
        ""
    );
    assert_eq!(
        strip_tool_echo("사리돈에이정: 이 약은 두통, 치통, 인후통 등에 사용해요."),
        ""
    );
    assert_eq!(
        strip_tool_echo("사리돈에이정은 두통과 발열에 쓰는 약이에요."),
        "사리돈에이정은 두통과 발열에 쓰는 약이에요."
    );
}

#[test]
fn cut_pasted_label_source() {
    // AI가 '[식약처 …] 제품명 (업체) …' 설명서 원문을 붙여 넣기 시작하면 그곳부터 버림 (실측: E4B 병용·부작용 답).
    let reply = "알코올과 함께 복용하면 주의해야 해요. [식약처 e약은요] 아스피린프로텍트정100밀리그람 (바이엘코리아(주)) 상호작용: 비스테로이드성 소염진통제…\n\n항응고제, 혈전용해제를 복용하는 사람은 상의하세요.";
    assert_eq!(
        cut_fabricated_turns(reply),
        "알코올과 함께 복용하면 주의해야 해요."
    );
    assert!(is_fabricated_turn(
        "[식약처 의약품 제품 허가정보] 제일와파린정 (제일약품(주)) 부작용: 3. (2) 출혈성"
    ));
    // 출처를 말로 밝히는 문장은 그대로
    assert!(!is_fabricated_turn("식약처 설명서에는 출혈이 적혀 있어요."));
}

#[test]
fn shorten_list_does_not_stop_at_particle_inside_item() {
    // '추위와 오한을 포함하는 한랭못견딤증'의 '와'는 나열 끝이 아니다 (실측: '무력증 등과 오한을 …' + 뒤 20개가 남음)
    let s = "찾은 자료에는 출혈, 통증, 부종, 무력증, 발열, 두통, 어지러움, 추위와 오한을 포함하는 한랭못견딤증, 마비, 구역, 설사, 황달, 담즙정체성 간손상이 나타날 수 있다고 적혀 있어요.";
    assert_eq!(
        shorten_answer_list(s),
        "찾은 자료에는 출혈, 통증, 부종, 무력증, 발열 등이 나타날 수 있다고 적혀 있어요."
    );
    // 조사 뒤가 끝맺는 말이면 그 조각이 나열 끝 (기존 동작)
    let s = "아세트아미노펜, 이부프로펜, 나프록센, 아스피린, 케토프로펜, 덱시부프로펜과 같이 먹으면 위험하고, 그래도 상담하세요.";
    let out = shorten_answer_list(s);
    assert!(!out.contains("덱시부프로펜"));
    assert!(out.contains("그래도 상담하세요"));
}

#[test]
fn shorten_list_counts_only_outside_paren_commas() {
    let s = "메토트렉세이트를 복용하면 쇽, 아나필락시스양 증상(냉감, 호흡곤란, 혈압저하 등), 출혈성장염, 괴사성장염, 구역, 구토, 구내염, 식욕부진, 폐포출혈, 수막강투여 후 급성 폐부종 등이 나타날 수 있어요.";
    assert_eq!(
        shorten_answer_list(s),
        "메토트렉세이트를 복용하면 쇽, 아나필락시스양 증상(냉감, 호흡곤란, 혈압저하 등), 출혈성장염, 괴사성장염, 구역 등이 나타날 수 있어요."
    );
    // 괄호 속 나열은 예전처럼 줄인다
    let s = "아졸계 항진균제(예, 케토코나졸, 이트라코나졸, 보리코나졸, 포사코나졸, 플루코나졸, 미코나졸)는 함께 먹으면 안 돼요.";
    assert_eq!(
        shorten_answer_list(s),
        "아졸계 항진균제(예, 케토코나졸, 이트라코나졸, 보리코나졸, 포사코나졸 등)은 함께 먹으면 안 돼요."
    );
}

#[test]
fn fixed_replies_use_haeyo() {
    // 우리 고정 문구도 AI 답과 같은 해요체 (질문 세트에서 '찾지 못했습니다'가 걸림)
    for (name, reply) in [
        ("EMERGENCY_REPLY", EMERGENCY_REPLY),
        ("BODY_EMERGENCY_REPLY", BODY_EMERGENCY_REPLY),
        ("NO_SOURCE_REPLY", NO_SOURCE_REPLY),
        ("WEB_NUMBER_REPLY", WEB_NUMBER_REPLY),
        ("UNGROUNDED_REPLY", UNGROUNDED_REPLY),
        ("SUGGEST_REPLY", SUGGEST_REPLY),
    ] {
        assert!(!reply.contains("습니다"), "{name}");
    }
}

#[test]
fn instruction_echo_is_dropped() {
    // 실측: 4B가 지시문을 답으로 옮겨 적음
    for echo in [
        "술(알코올)에 대한 주의를 설명서 문장을 그대로 옮기지 않고 쉬운 해요체로 풀어 쓴다.",
        "설명서 문장을 그대로 옮기지 않아요.",
        "우유와 같이 먹어도 되는지 약사에게 확인하라는 말로 끝낸다.",
        "3인칭으로 말하고 쉬운 해요체로 말한다.",
    ] {
        assert!(is_instruction_echo(echo), "{echo}");
    }
    for ok in [
        "술과 같이 먹으면 졸음이 심해질 수 있어요.",
        "찾은 약 설명서에는 우유에 대한 내용이 없어요.",
        "우유와 같이 먹어도 되는지는 약사에게 확인해 주세요.",
    ] {
        assert!(!is_instruction_echo(ok), "{ok}");
    }
}

#[test]
fn grounded_dates_are_dropped_from_number_check() {
    // 동등성 테스트: `(?<!\d)`·`(?!\d)`를 이웃 숫자 직접 확인으로 바꾼 구현이 근거 날짜를 빼주는지.
    let context = "2026년 6월 13일 (20260613) 조제: A";
    assert_eq!(
        ungrounded_numbers("26년 6월 13일에 받았어요.", context),
        Vec::<String>::new()
    );
    // 근거에 없는 날은 그대로 걸린다 ('6'·'13'은 근거에도 있어 빠지고 '25'만 남는다).
    assert_eq!(
        ungrounded_numbers("25년 6월 13일에 받았어요.", context),
        vec!["25".to_string()]
    );
}

#[test]
fn overconfident_together_needs_sentence_end() {
    // 동등성 테스트: `(?![가-힣])`를 매치 뒤 첫 글자 직접 확인으로 바꾼 구현이
    // 끝맺지 않은 '있으…' 뒤를 단정으로 안 보는지.
    assert!(!has_overconfident_claim("함께 먹을 수 있으며 좋아요."));
    assert!(has_overconfident_claim("함께 먹을 수 있어요."));
}

#[test]
fn label_voice_endings_become_haeyo() {
    // 실측: AI가 허가정보를 그대로 옮겨 '…입증되었다.', '…병용하지 않는다.', '…영향을 미친다.'
    assert_eq!(
        soften_endings("효과는 입증되었다. 병용하지 않는다. 운전에 영향을 미친다."),
        "효과는 입증되었어요. 병용하지 않아요. 운전에 영향을 미쳐요."
    );
    assert_eq!(
        soften_endings("주의가 필요하다. 이 약은 수면제이다. 혈중농도를 높인다."),
        "주의가 필요해요. 이 약은 수면제예요. 혈중농도를 높여요."
    );
    // 묻는 말은 그대로
    assert_eq!(soften_endings("같이 먹어도 되었다?"), "같이 먹어도 되었다?");
}

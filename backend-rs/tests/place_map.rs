//! 채팅 약국·병원 찾기 규칙 테스트 (Python `test_chat_place_map.py` 계약 케이스).

use ufill::rules::place_request::{find_place_request, place_reply};

#[test]
fn finds_place_questions() {
    let cases: &[(&str, Vec<&str>, &str)] = &[
        ("내 주변 약국 알려줘", vec!["pharmacy"], ""),
        (
            "내주변 약국과 병원 찾아줘",
            vec!["pharmacy", "hospital"],
            "",
        ),
        (
            "내 주변 약국이랑 병원 알려줘",
            vec!["pharmacy", "hospital"],
            "",
        ),
        ("근처 약국", vec!["pharmacy"], ""),
        ("가까운 병원 어디야?", vec!["hospital"], ""),
        ("제일 가까운 약국 어디 있어?", vec!["pharmacy"], ""),
        ("여기 근처에 약국 있어?", vec!["pharmacy"], ""),
        ("우리 집 근처 병원 보여줘", vec!["hospital"], ""),
        ("지금 문 연 약국 있어?", vec!["pharmacy"], ""),
        (
            "근처에 지금 영업 중인 약국 알려주세요",
            vec!["pharmacy"],
            "",
        ),
        ("약국 어디 있어?", vec!["pharmacy"], ""),
        ("병원에 가야 하는데 근처에 어디 있어?", vec!["hospital"], ""),
        ("강남역 근처 약국 알려줘", vec!["pharmacy"], "강남역"),
        ("강남역근처약국", vec!["pharmacy"], "강남역"),
        ("강남역 약국", vec!["pharmacy"], "강남역"),
        ("강남역에서 가까운 병원 찾아줘", vec!["hospital"], "강남역"),
        ("약국 병점역 근처에 있어?", vec!["pharmacy"], "병점역"),
        ("서울 시청 근처 병원", vec!["hospital"], "서울 시청"),
        ("코엑스 주변 약국 지도로 보여줘", vec!["pharmacy"], "코엑스"),
        (
            "수원시 영통구 병원 알려줘",
            vec!["hospital"],
            "수원시 영통구",
        ),
        ("역삼동에 있는 약국 찾아줘", vec!["pharmacy"], "역삼동"),
        ("부산 약국 어디 있어?", vec!["pharmacy"], "부산"),
        (
            "서울대병원 근처 약국 알려줘",
            vec!["pharmacy"],
            "서울대병원",
        ),
        ("여기서 제일 가까운 약국은 어디야?", vec!["pharmacy"], ""),
        ("내 주변 약국 좀 찾아줄 수 있어?", vec!["pharmacy"], ""),
        ("근처 약국 전화번호 알려줘", vec!["pharmacy"], ""),
        (
            "아이가 열이 나는데 근처 소아과 알려줘",
            vec!["hospital"],
            "",
        ),
        ("감기 걸렸는데 근처 병원 알려줘", vec!["hospital"], ""),
        ("테헤란로 152 근처 약국", vec!["pharmacy"], "테헤란로 152"),
        ("약국 알려줘", vec!["pharmacy"], ""),
        ("광교에 있는 약국 알려줘", vec!["pharmacy"], "광교"),
        ("잠실역 근처 병원알려줘", vec!["hospital"], "잠실역"),
        ("잠실역근처병원알려줘", vec!["hospital"], "잠실역"),
        ("내 주변 약국알려줘", vec!["pharmacy"], ""),
        ("강남역 근처 약국찾아줘", vec!["pharmacy"], "강남역"),
        ("근처 약국어디야", vec!["pharmacy"], ""),
        ("근처 약국있어?", vec!["pharmacy"], ""),
        (
            "내 주변 약국이랑병원 알려줘",
            vec!["pharmacy", "hospital"],
            "",
        ),
        ("근처 병원좀알려줘", vec!["hospital"], ""),
        ("근처 소아과추천해줘", vec!["hospital"], ""),
    ];
    for (question, kinds, place) in cases {
        let req = find_place_request(question);
        assert!(req.is_some(), "찾아야 한다: {question}");
        let req = req.unwrap();
        assert_eq!(
            req.kinds,
            kinds.iter().map(|k| k.to_string()).collect::<Vec<_>>(),
            "{question}"
        );
        assert_eq!(req.place, *place, "{question}");
    }
}

#[test]
fn leaves_other_questions_to_ai() {
    for question in [
        "근처 약국에서 타이레놀 살 수 있어?",
        "타이레놀 파는 약국 알려줘",
        "타이레놀 강남역 근처 약국",
        "약국에서 파는 감기약 알려줘",
        "이 약 약국에서 살 수 있어?",
        "언제 병원 갔는지 알려줘",
        "최근에 간 병원 어디야?",
        "내가 다니는 병원 알려줘",
        "내 병원 알려줘",
        "병원에 가야 해?",
        "머리 아픈데 병원 가야 돼?",
        "병원에서 받은 약 알려줘",
        "병원 약이랑 타이레놀 같이 먹어도 돼?",
        "근처 동물병원 알려줘",
        "거기 근처 약국은?",
        "내 정보에 있는 약국 알려줘",
        "부작용 심하면 병원 어디로 가야 해?",
        "병원",
        "약국 약사한테 물어봐야 해?",
        "내 주변 사람들이 감기 걸렸는데 약 알려줘",
        "타이레놀 부작용 알려줘",
        "타이레놀 파는 약국알려줘",
        "언제 병원갔는지 알려줘",
        "근처 동물병원알려줘",
        "부작용 심하면 병원어디로 가야 해?",
        "약국약 추천해줘",
    ] {
        assert!(
            find_place_request(question).is_none(),
            "AI로 넘겨야 한다: {question}"
        );
    }
}

#[test]
fn symptom_and_department_add_notes() {
    let req = find_place_request("머리가 아픈데 근처 병원 알려줘").expect("찾아야 한다");
    assert!(req.symptom);
    assert_eq!(req.place, "");
    assert!(place_reply(&req).contains("119"));
    let req = find_place_request("강남역 근처 내과 알려줘").expect("찾아야 한다");
    assert!(req.department);
    assert_eq!(req.kinds, vec!["hospital".to_string()]);
    assert_eq!(req.place, "강남역");
    assert!(place_reply(&req).contains("진료과목"));
    assert!(!place_reply(&req).contains("119"));
}

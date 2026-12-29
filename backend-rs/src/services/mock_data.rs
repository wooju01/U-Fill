//! mock 예시 자료. Python `providers/public_data/mock.py`·`providers/drug_safety/mock.py`의 대응이다.
//!
//! 모든 데이터는 예시이며 실제 약 정보가 아니다.
//! 4단계 서비스(사람·동물·건강기능 약, 조합 경고, 복용 주의)가 mock 모드에서 쓴다.

use chrono::NaiveDate;

use crate::{
    rules::interaction_rules::InteractionRule,
    schemas::{
        drugs::{DrugDetail, DrugSection},
        foods::FoodCaution,
    },
};

const SRC: &str = "mock";

fn sections(name: &str) -> Vec<DrugSection> {
    [
        ("효능", format!("{name}의 효능 설명 자리입니다.")),
        ("사용법", format!("{name}의 사용법 설명 자리입니다.")),
        ("주의사항", format!("{name}의 주의사항 설명 자리입니다.")),
        ("상호작용", format!("{name}의 상호작용 설명 자리입니다.")),
        ("부작용", format!("{name}의 부작용 설명 자리입니다.")),
        (
            "보관법",
            "실온(1~30℃)에 보관하는 예시 문장입니다.".to_string(),
        ),
    ]
    .into_iter()
    .map(|(section_type, body)| DrugSection {
        section_type: section_type.to_string(),
        body,
        source: SRC.to_string(),
    })
    .collect()
}

fn drug(id: i64, kind: &str, name: &str, ingredients: &[&str], group: Option<&str>) -> DrugDetail {
    DrugDetail {
        id,
        kind: kind.to_string(),
        product_name: name.to_string(),
        company_name: Some("예시제약".to_string()),
        item_code: Some(format!("MOCK{id:05}")),
        image_url: None,
        etc_otc: None,
        permit_status: None,
        narcotic_kind: None,
        ingredients: ingredients.iter().map(|s| s.to_string()).collect(),
        efficacy_group: group.map(|s| s.to_string()),
        sections: sections(name),
        source: SRC.to_string(),
        updated_at: NaiveDate::from_ymd_opt(2026, 1, 1).expect("고정 날짜"),
    }
}

/// mock 약 8개. id 1~4 사람, 11~12 동물, 21~22 건강기능.
pub fn mock_drugs() -> Vec<DrugDetail> {
    vec![
        drug(
            1,
            "human",
            "해열진통정 500mg (예시)",
            &["아세트아미노펜"],
            Some("해열진통제"),
        ),
        drug(
            2,
            "human",
            "종합감기시럽 (예시)",
            &["아세트아미노펜", "클로르페니라민"],
            Some("해열진통제"),
        ),
        drug(3, "human", "항응고정 (예시)", &["와파린"], Some("항응고제")),
        drug(
            4,
            "human",
            "소염진통정 (예시)",
            &["아스피린"],
            Some("소염진통제"),
        ),
        drug(
            11,
            "animal",
            "반려견 구충정 (예시)",
            &["이버멕틴"],
            Some("구충제"),
        ),
        drug(
            12,
            "animal",
            "반려묘 외부기생충 스팟온 (예시)",
            &["피프로닐"],
            Some("외부기생충약"),
        ),
        drug(
            21,
            "supplement",
            "비타민C 1000 (예시)",
            &["비타민C"],
            Some("비타민"),
        ),
        drug(
            22,
            "supplement",
            "오메가3 (예시)",
            &["EPA 및 DHA 함유 유지"],
            Some("오메가3"),
        ),
    ]
}

/// mock DUR 예시 규칙 2개.
pub fn mock_dur_rules() -> Vec<InteractionRule> {
    vec![
        InteractionRule {
            rule_type: "병용금기".to_string(),
            ingredient_a: "와파린".to_string(),
            ingredient_b: "아스피린".to_string(),
            description: "출혈 위험이 커질 수 있는 조합입니다. (예시 데이터)".to_string(),
            source: SRC.to_string(),
        },
        InteractionRule {
            rule_type: "효능군중복".to_string(),
            ingredient_a: "해열진통제".to_string(),
            ingredient_b: String::new(),
            description: "같은 효능군 약을 함께 먹으면 과량 복용 위험이 있습니다. (예시 데이터)"
                .to_string(),
            source: SRC.to_string(),
        },
    ]
}

/// mock 음식 주의. 약 번호 → 주의 목록.
pub fn mock_food_cautions() -> Vec<(i64, Vec<FoodCaution>)> {
    vec![
        (
            1,
            vec![FoodCaution {
                food: "술".to_string(),
                caution: "복용 중 음주는 간에 부담을 줄 수 있다는 예시 문장입니다.".to_string(),
                source: SRC.to_string(),
            }],
        ),
        (
            3,
            vec![FoodCaution {
                food: "비타민K가 많은 채소".to_string(),
                caution: "섭취량 변화가 약효에 영향을 줄 수 있다는 예시 문장입니다.".to_string(),
                source: SRC.to_string(),
            }],
        ),
        (
            4,
            vec![FoodCaution {
                food: "술".to_string(),
                caution: "위장 장애 위험이 커질 수 있다는 예시 문장입니다.".to_string(),
                source: SRC.to_string(),
            }],
        ),
    ]
}

/// mock LLM 한 줄 설명. Python `MockLLM.generate`와 같다 (`user` 앞 80자).
pub fn mock_generate(_system: &str, user: &str) -> String {
    let head: String = user.chars().take(80).collect();
    format!("[mock 설명] {head}")
}

/// mock 주의 자료 성분 한 건: (성분, 함량mg, [(용량, 단위)], 코드).
pub type SafetyFactIngredient = (String, f64, Vec<(f64, String)>, String);

/// mock 주의 자료 한 건: (품목코드, 제품명, [성분], 전문·향정 구분).
pub type SafetyFact = (String, String, Vec<SafetyFactIngredient>, Option<String>);

/// mock 복용 주의 성분 자료. Python `_FACTS`와 같다.
pub fn mock_safety_facts() -> Vec<SafetyFact> {
    vec![
        (
            "MOCK00001".to_string(),
            "해열진통정 500mg (예시)".to_string(),
            vec![(
                "아세트아미노펜".to_string(),
                500.0,
                vec![(1.0, "정".to_string())],
                "M1".to_string(),
            )],
            None,
        ),
        (
            "MOCK00002".to_string(),
            "종합감기시럽 (예시)".to_string(),
            vec![
                (
                    "아세트아미노펜".to_string(),
                    320.0,
                    vec![(10.0, "mL".to_string())],
                    "M1".to_string(),
                ),
                (
                    "클로르페니라민".to_string(),
                    2.0,
                    vec![(10.0, "mL".to_string())],
                    "M2".to_string(),
                ),
            ],
            None,
        ),
        (
            "MOCK00003".to_string(),
            "항응고정 (예시)".to_string(),
            vec![(
                "와파린".to_string(),
                2.0,
                vec![(1.0, "정".to_string())],
                "M3".to_string(),
            )],
            None,
        ),
        (
            "MOCK00004".to_string(),
            "소염진통정 (예시)".to_string(),
            vec![(
                "아스피린".to_string(),
                500.0,
                vec![(1.0, "정".to_string())],
                "M4".to_string(),
            )],
            None,
        ),
        (
            "MOCK00005".to_string(),
            "수면정 (예시)".to_string(),
            vec![(
                "예시수면성분".to_string(),
                10.0,
                vec![(1.0, "정".to_string())],
                "M5".to_string(),
            )],
            Some("향정".to_string()),
        ),
    ]
}

/// mock 복용 상한 부분 한 건: (부분, 상한).
pub type SafetyLimitEntry = (String, f64);

/// mock 복용 상한 한 건: (성분, 코드들, [(부분, 상한)], 복용일수).
pub type SafetyLimit = (String, Vec<String>, Vec<SafetyLimitEntry>, i64);

/// mock 복용 상한 (1일 상한량·최대 복용일수).
pub fn mock_safety_limits() -> Vec<SafetyLimit> {
    vec![
        (
            "아세트아미노펜".to_string(),
            vec!["M1".to_string()],
            vec![("아세트아미노펜".to_string(), 4000.0)],
            0,
        ),
        (
            "예시수면성분".to_string(),
            vec!["M5".to_string()],
            vec![],
            28,
        ),
    ]
}

/// mock 병용금기: 품목코드 → [(성분, 사유)].
pub fn mock_safety_combo_taboos() -> Vec<(String, Vec<(String, String)>)> {
    vec![(
        "MOCK00003".to_string(),
        vec![(
            "아스피린".to_string(),
            "출혈 위험 (예시 데이터)".to_string(),
        )],
    )]
}

/// mock 효능군: 품목코드 → 효능군 목록.
pub fn mock_safety_efficacy_groups() -> Vec<(String, Vec<String>)> {
    vec![
        (
            "MOCK00001".to_string(),
            vec!["해열진통제 (예시)".to_string()],
        ),
        (
            "MOCK00002".to_string(),
            vec!["해열진통제 (예시)".to_string()],
        ),
    ]
}

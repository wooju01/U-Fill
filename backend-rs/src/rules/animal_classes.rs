// REGEX-NOTE: Rust regex 크레이트는 전후방탐색을 지원하지 않아, 원본 `rules/animal_classes.py`의
// 아래 패턴을 코드로 견주는 `class_pattern_matches`는 같은 뜻을 글자 검사로 본다.
// SQL(`~*`)에 묶는 성분 정규식(`class_ingredients`)은 PostgreSQL이 보므로 원본 그대로 둔다.
// ① `(?<!A)` (마이신 앞의 밀베·하이그로·데스토·살리노·두라·밤버, 세프 앞의 아, 메트린 앞의 에르고,
//    4급암모늄 앞의 클린): 낱말 앞에 그 글자가 없을 때만 본다.
// ② `[설썰]파(?!믹산)`: 뒤에 '믹산'이 없을 때만 본다.
// ③ 영양제 `^(?!.*(…))`: 소염·해열·항생제 성분이 하나도 없고 영양 낱말이 있을 때만 본다.
// 동등성은 backend-rs/tests/animal_c.rs의 종류 매칭 테스트로 확인한다.
//! 동물용 약의 종류 이름('항생제') → 그 종류로 보는 성분 표현.
//!
//! 동물용 약 자료에는 약효 분류가 없어 성분으로 가린다.
//! Python `rules/animal_classes.py`의 대응이다.

/// '…마이신'이지만 구충제(밀베·하이그로·데스토)·항콕시듐제(살리노·마두라·셈두라)·사료 첨가제(밤버인 것)는 뺀다.
/// Python `_MYCIN`의 앞부분과 같다.
const MYCIN: &str = "(?<!밀베)(?<!하이그로)(?<!데스토)(?<!살리노)(?<!두라)(?<!밤버)마이신";
const ANTIBIOTIC_REST: &str = "실린|페니실리지|(?<!아)세[프파팔푸]|[싸사]이클린|플록사신|플로사신|플루메퀸|옥소린산|페니콜|콜리스틴|폴리믹신|티아물린|발네[물무]린|후라마이세틴|틸미코신|타이로신|타일로신|[설썰]파(?!믹산)|트리메토프림|바시트라신|리팍시민|퓨시드산|메트로니다졸";
const NSAID: &str = "시캄|프로펜|플루닉신|페닐부타존|톨페나민산|콕시브|아스피린|아세틸살리실산|살리실산 ?나트륨|디클로페낙";
const STEROID: &str = "메타손|메타솔|프레드니솔론|트리암시놀론|코티손|코르티[손존]";
const ANTIPYRETIC: &str =
    "아세트아[미니]노펜|아세타아?미노펜|디피론|설피린|메타미졸|아미노피린|페나존";
const DEWORMER: &str = "멕틴|덱틴|벤다졸|페벤텔|프라지[퀸퀀콴]텔|피란텔|레바미졸|테트라미졸|피페라진|밀베마이신|클로술론|옥시클로자니드|에모뎁시드|비치오놀|니트록시닐|하이그로마이신|데스토마이신";
const ECTOPARASITE: &str = "피프로닐|이미다클로프리드|라너|레이너|(?<!에르고)메트린|메스린|펜쓰린|플루스린|피레트린|아자메치포스|아미트라즈|트리클로르폰|디클로르보스|클로르피리포스|프로폭서|사이로마진|플루발리네이트|쿠마포스|테트라클로르빈포스|메토밀|디노테퓨란|폭심|비피엠씨|셀라멕틴";
const ANTICOCCIDIAL: &str = "주릴|암프롤리움|살리노마이신|모넨신|두라마이신|나라신|라사로시드|니카바진|나이카바진|클로피돌|로베니딘|할로푸지논|데코퀴네이트|에토파베이트";
const ANTIFUNGAL: &str = "코나졸|클로트리마졸|테르비나핀|나이스타틴|그리세오풀빈";
const DISINFECTANT: &str = "글루타[르]?[알디]|벤잘코늄|(?<!클린)4급 ?암모늄|메[칠틸]암모늄|벤질암모늄|이소시아눌산|이소시안산|차아염소산|이산화염소|포비돈|클로르헥시딘|크레졸|과초산|과산화수소|모노퍼설페이트|포름알데하이드|포르말린";
const ANESTHETIC: &str = "이소플루란|케타민|졸라제팜|프로포폴|리도카인";
const SEDATIVE: &str = "자일라진|메데토미딘|데토미딘|아세프로마진|아자페론";
const ANTIHISTAMINE: &str = "페닐라민|페니라민|디펜하이드라민";
const NUTRITION_LITS: &[&str] = &["영양공급약", "비타민", "광물질"];

/// 항생제 전체 SQL (`_MYCIN` + 나머지). Python `_ANTIBIOTIC`과 같다.
fn antibiotic_sql() -> String {
    format!("{MYCIN}|{ANTIBIOTIC_REST}")
}

/// 약 종류의 바탕 성분 묶음.
#[derive(Clone, Copy)]
enum Base {
    Antibiotic,
    Nsaid,
    Steroid,
    Antipyretic,
    Dewormer,
    Ectoparasite,
    Anticoccidial,
    Antifungal,
    Disinfectant,
    Anesthetic,
    Sedative,
    Antihistamine,
    Nutrition,
}

/// 바탕 묶음 → SQL 성분 정규식 (원본 그대로).
fn base_sql(base: Base) -> String {
    match base {
        Base::Antibiotic => antibiotic_sql(),
        Base::Nsaid => NSAID.to_string(),
        Base::Steroid => STEROID.to_string(),
        Base::Antipyretic => ANTIPYRETIC.to_string(),
        Base::Dewormer => DEWORMER.to_string(),
        Base::Ectoparasite => ECTOPARASITE.to_string(),
        Base::Anticoccidial => ANTICOCCIDIAL.to_string(),
        Base::Antifungal => ANTIFUNGAL.to_string(),
        Base::Disinfectant => DISINFECTANT.to_string(),
        Base::Anesthetic => ANESTHETIC.to_string(),
        Base::Sedative => SEDATIVE.to_string(),
        Base::Antihistamine => ANTIHISTAMINE.to_string(),
        Base::Nutrition => format!(
            "^(?!.*(?:{NSAID}|{ANTIPYRETIC}|{a})).*(?:{})",
            NUTRITION_LITS.join("|"),
            a = antibiotic_sql()
        ),
    }
}

/// 부르는 이름들 → 바탕 묶음. Python `_CLASSES`와 같다.
struct ClassDef {
    names: &'static [&'static str],
    bases: &'static [Base],
}

static CLASS_DEFS: &[ClassDef] = &[
    ClassDef {
        names: &["항생제", "항생", "항생물질", "항균제"],
        bases: &[Base::Antibiotic],
    },
    ClassDef {
        names: &["소염제", "항염제", "염증약"],
        bases: &[Base::Nsaid, Base::Steroid],
    },
    ClassDef {
        names: &["소염진통제"],
        bases: &[Base::Nsaid],
    },
    ClassDef {
        names: &["진통제", "해열제", "해열진통제", "진통해열제"],
        bases: &[Base::Nsaid, Base::Antipyretic],
    },
    ClassDef {
        names: &["스테로이드", "스테로이드제"],
        bases: &[Base::Steroid],
    },
    ClassDef {
        names: &["구충제", "기생충약", "내부구충제"],
        bases: &[Base::Dewormer],
    },
    ClassDef {
        names: &["외부구충제", "외부기생충약", "살충제", "진드기약", "벼룩약"],
        bases: &[Base::Ectoparasite],
    },
    ClassDef {
        names: &["항콕시듐제", "콕시듐약"],
        bases: &[Base::Anticoccidial],
    },
    ClassDef {
        names: &["항진균제", "곰팡이약", "무좀약"],
        bases: &[Base::Antifungal],
    },
    ClassDef {
        names: &["소독제", "소독약", "살균제"],
        bases: &[Base::Disinfectant],
    },
    ClassDef {
        names: &["마취제", "마취약"],
        bases: &[Base::Anesthetic],
    },
    ClassDef {
        names: &["진정제"],
        bases: &[Base::Sedative],
    },
    ClassDef {
        names: &["항히스타민제", "알레르기약"],
        bases: &[Base::Antihistamine],
    },
    ClassDef {
        names: &["영양제", "비타민제"],
        bases: &[Base::Nutrition],
    },
];

impl ClassDef {
    /// SQL `~*`용 성분 정규식. Python `_CLASSES`의 패턴과 같다 (원본 그대로).
    fn sql_pattern(&self) -> String {
        self.bases
            .iter()
            .map(|base| base_sql(*base))
            .collect::<Vec<_>>()
            .join("|")
    }
}

/// 약 종류 이름이면 내부 정의. Python `_BY_NAME` 조회와 같다.
fn class_def(word: &str) -> Option<&'static ClassDef> {
    const PARTICLE: &[&str] = &["이", "가", "을", "를", "은", "는", "약"];
    let key = word.trim_end_matches(['?', '!', '.']);
    if let Some(found) = CLASS_DEFS.iter().find(|def| def.names.contains(&key)) {
        return Some(found);
    }
    // 조사일 수 있는 끝 글자를 뗀 이름도 본다 ('항생제를' → '항생제').
    for particle in PARTICLE {
        if let Some(stem) = key.strip_suffix(particle)
            && let Some(found) = CLASS_DEFS.iter().find(|def| def.names.contains(&stem))
        {
            return Some(found);
        }
    }
    None
}

/// 약 종류 이름이면 그 성분 정규식 ('항생제', '항생제를'), 아니면 None.
/// Python `class_ingredients`와 같다.
pub fn class_ingredients(word: &str) -> Option<String> {
    class_def(word).map(|def| def.sql_pattern())
}

/// 성분 낱말 하나 (앞·뒤 제외 포함).
struct Alt {
    lit: &'static str,
    not_before: &'static [&'static str],
    not_after: &'static [&'static str],
}

impl Alt {
    const fn plain(lit: &'static str) -> Self {
        Self {
            lit,
            not_before: &[],
            not_after: &[],
        }
    }
}

const ANTIBIOTIC_ALTS: &[Alt] = &[
    Alt {
        lit: "마이신",
        not_before: &["밀베", "하이그로", "데스토", "살리노", "두라", "밤버"],
        not_after: &[],
    },
    Alt::plain("실린"),
    Alt::plain("페니실리지"),
    Alt {
        lit: "세프",
        not_before: &["아"],
        not_after: &[],
    },
    Alt {
        lit: "세파",
        not_before: &["아"],
        not_after: &[],
    },
    Alt {
        lit: "세팔",
        not_before: &["아"],
        not_after: &[],
    },
    Alt {
        lit: "세푸",
        not_before: &["아"],
        not_after: &[],
    },
    Alt::plain("싸이클린"),
    Alt::plain("사이클린"),
    Alt::plain("플록사신"),
    Alt::plain("플로사신"),
    Alt::plain("플루메퀸"),
    Alt::plain("옥소린산"),
    Alt::plain("페니콜"),
    Alt::plain("콜리스틴"),
    Alt::plain("폴리믹신"),
    Alt::plain("티아물린"),
    Alt::plain("발네물린"),
    Alt::plain("발네무린"),
    Alt::plain("후라마이세틴"),
    Alt::plain("틸미코신"),
    Alt::plain("타이로신"),
    Alt::plain("타일로신"),
    Alt {
        lit: "설파",
        not_before: &[],
        not_after: &["믹산"],
    },
    Alt {
        lit: "썰파",
        not_before: &[],
        not_after: &["믹산"],
    },
    Alt::plain("트리메토프림"),
    Alt::plain("바시트라신"),
    Alt::plain("리팍시민"),
    Alt::plain("퓨시드산"),
    Alt::plain("메트로니다졸"),
];

const NSAID_ALTS: &[Alt] = &[
    Alt::plain("시캄"),
    Alt::plain("프로펜"),
    Alt::plain("플루닉신"),
    Alt::plain("페닐부타존"),
    Alt::plain("톨페나민산"),
    Alt::plain("콕시브"),
    Alt::plain("아스피린"),
    Alt::plain("아세틸살리실산"),
    Alt::plain("살리실산 나트륨"),
    Alt::plain("살리실산나트륨"),
    Alt::plain("디클로페낙"),
];

const STEROID_ALTS: &[Alt] = &[
    Alt::plain("메타손"),
    Alt::plain("메타솔"),
    Alt::plain("프레드니솔론"),
    Alt::plain("트리암시놀론"),
    Alt::plain("코티손"),
    Alt::plain("코르티손"),
    Alt::plain("코르티존"),
];

const ANTIPYRETIC_ALTS: &[Alt] = &[
    Alt::plain("아세트아미노펜"),
    Alt::plain("아세트아니노펜"),
    Alt::plain("아세타아미노펜"),
    Alt::plain("아세타미노펜"),
    Alt::plain("디피론"),
    Alt::plain("설피린"),
    Alt::plain("메타미졸"),
    Alt::plain("아미노피린"),
    Alt::plain("페나존"),
];

const DEWORMER_ALTS: &[Alt] = &[
    Alt::plain("멕틴"),
    Alt::plain("덱틴"),
    Alt::plain("벤다졸"),
    Alt::plain("페벤텔"),
    Alt::plain("프라지퀸텔"),
    Alt::plain("프라지퀀텔"),
    Alt::plain("프라지콴텔"),
    Alt::plain("피란텔"),
    Alt::plain("레바미졸"),
    Alt::plain("테트라미졸"),
    Alt::plain("피페라진"),
    Alt::plain("밀베마이신"),
    Alt::plain("클로술론"),
    Alt::plain("옥시클로자니드"),
    Alt::plain("에모뎁시드"),
    Alt::plain("비치오놀"),
    Alt::plain("니트록시닐"),
    Alt::plain("하이그로마이신"),
    Alt::plain("데스토마이신"),
];

const ECTOPARASITE_ALTS: &[Alt] = &[
    Alt::plain("피프로닐"),
    Alt::plain("이미다클로프리드"),
    Alt::plain("라너"),
    Alt::plain("레이너"),
    Alt {
        lit: "메트린",
        not_before: &["에르고"],
        not_after: &[],
    },
    Alt::plain("메스린"),
    Alt::plain("펜쓰린"),
    Alt::plain("플루스린"),
    Alt::plain("피레트린"),
    Alt::plain("아자메치포스"),
    Alt::plain("아미트라즈"),
    Alt::plain("트리클로르폰"),
    Alt::plain("디클로르보스"),
    Alt::plain("클로르피리포스"),
    Alt::plain("프로폭서"),
    Alt::plain("사이로마진"),
    Alt::plain("플루발리네이트"),
    Alt::plain("쿠마포스"),
    Alt::plain("테트라클로르빈포스"),
    Alt::plain("메토밀"),
    Alt::plain("디노테퓨란"),
    Alt::plain("폭심"),
    Alt::plain("비피엠씨"),
    Alt::plain("셀라멕틴"),
];

const ANTICOCCIDIAL_ALTS: &[Alt] = &[
    Alt::plain("주릴"),
    Alt::plain("암프롤리움"),
    Alt::plain("살리노마이신"),
    Alt::plain("모넨신"),
    Alt::plain("두라마이신"),
    Alt::plain("나라신"),
    Alt::plain("라사로시드"),
    Alt::plain("니카바진"),
    Alt::plain("나이카바진"),
    Alt::plain("클로피돌"),
    Alt::plain("로베니딘"),
    Alt::plain("할로푸지논"),
    Alt::plain("데코퀴네이트"),
    Alt::plain("에토파베이트"),
];

const ANTIFUNGAL_ALTS: &[Alt] = &[
    Alt::plain("코나졸"),
    Alt::plain("클로트리마졸"),
    Alt::plain("테르비나핀"),
    Alt::plain("나이스타틴"),
    Alt::plain("그리세오풀빈"),
];

const DISINFECTANT_ALTS: &[Alt] = &[
    Alt::plain("글루타알"),
    Alt::plain("글루타디"),
    Alt::plain("글루타르알"),
    Alt::plain("글루타르디"),
    Alt::plain("벤잘코늄"),
    Alt {
        lit: "4급 암모늄",
        not_before: &["클린"],
        not_after: &[],
    },
    Alt {
        lit: "4급암모늄",
        not_before: &["클린"],
        not_after: &[],
    },
    Alt::plain("메칠암모늄"),
    Alt::plain("메틸암모늄"),
    Alt::plain("벤질암모늄"),
    Alt::plain("이소시아눌산"),
    Alt::plain("이소시안산"),
    Alt::plain("차아염소산"),
    Alt::plain("이산화염소"),
    Alt::plain("포비돈"),
    Alt::plain("클로르헥시딘"),
    Alt::plain("크레졸"),
    Alt::plain("과초산"),
    Alt::plain("과산화수소"),
    Alt::plain("모노퍼설페이트"),
    Alt::plain("포름알데하이드"),
    Alt::plain("포르말린"),
];

const ANESTHETIC_ALTS: &[Alt] = &[
    Alt::plain("이소플루란"),
    Alt::plain("케타민"),
    Alt::plain("졸라제팜"),
    Alt::plain("프로포폴"),
    Alt::plain("리도카인"),
];

const SEDATIVE_ALTS: &[Alt] = &[
    Alt::plain("자일라진"),
    Alt::plain("메데토미딘"),
    Alt::plain("데토미딘"),
    Alt::plain("아세프로마진"),
    Alt::plain("아자페론"),
];

const ANTIHISTAMINE_ALTS: &[Alt] = &[
    Alt::plain("페닐라민"),
    Alt::plain("페니라민"),
    Alt::plain("디펜하이드라민"),
];

/// 바탕 묶음의 낱말들. Python 각 `_NSAID`·`_STEROID`… 패턴과 같은 뜻이다.
fn base_alts(base: Base) -> &'static [Alt] {
    match base {
        Base::Antibiotic => ANTIBIOTIC_ALTS,
        Base::Nsaid => NSAID_ALTS,
        Base::Steroid => STEROID_ALTS,
        Base::Antipyretic => ANTIPYRETIC_ALTS,
        Base::Dewormer => DEWORMER_ALTS,
        Base::Ectoparasite => ECTOPARASITE_ALTS,
        Base::Anticoccidial => ANTICOCCIDIAL_ALTS,
        Base::Antifungal => ANTIFUNGAL_ALTS,
        Base::Disinfectant => DISINFECTANT_ALTS,
        Base::Anesthetic => ANESTHETIC_ALTS,
        Base::Sedative => SEDATIVE_ALTS,
        Base::Antihistamine => ANTIHISTAMINE_ALTS,
        Base::Nutrition => &[],
    }
}

/// 낱말 하나가 성분 글에 적혀 있는지 (앞·뒤 제외 포함). 대소문자를 무시한다.
fn alt_matches(lower: &str, alt: &Alt) -> bool {
    let mut start = 0;
    while let Some(rel) = lower[start..].find(alt.lit) {
        let pos = start + rel;
        let before_ok = alt.not_before.iter().all(|w| !lower[..pos].ends_with(w));
        let after_ok = alt
            .not_after
            .iter()
            .all(|w| !lower[pos + alt.lit.len()..].starts_with(w));
        if before_ok && after_ok {
            return true;
        }
        start = pos
            + lower[pos..]
                .chars()
                .next()
                .map(|c| c.len_utf8())
                .unwrap_or(1);
    }
    false
}

/// 바탕 묶음이 성분 글에 맞는지. 영양제는 소염·해열·항생제 성분이 없을 때만 본다.
fn base_matches(base: Base, lower: &str) -> bool {
    match base {
        Base::Nutrition => {
            NUTRITION_LITS.iter().any(|w| lower.contains(w))
                && ![Base::Nsaid, Base::Antipyretic, Base::Antibiotic]
                    .iter()
                    .any(|b| base_matches(*b, lower))
        }
        _ => base_alts(base).iter().any(|alt| alt_matches(lower, alt)),
    }
}

/// 성분 정규식(`class_ingredients` 결과)이 성분 글에 맞는지 (코드 대응, 대소문자 무시).
pub fn class_pattern_matches(pattern: &str, ingredients: &str) -> bool {
    let lower = ingredients.to_lowercase();
    CLASS_DEFS
        .iter()
        .find(|def| def.sql_pattern() == pattern)
        .is_some_and(|def| def.bases.iter().any(|base| base_matches(*base, &lower)))
}

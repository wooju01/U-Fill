//! F05 약 봉투 분석 텍스트 규칙 테스트. Python `test_ocr_envelope.py`의 텍스트 케이스 이식이다.
//!
//! 표 우선·문장 병합·개인정보 제외·제안 3개·단위 판정·HTML 줄 변환을
//! 서버·라우터 없이 서비스 함수만으로 확인한다 (`cargo test --no-run`까지만).

use std::cell::RefCell;
use std::collections::HashMap;

use ufill::errors::AppError;
use ufill::providers::drug_label::{CancelledPermit, PermitReport};
use ufill::providers::ocr::{OcrProgress, OcrReading, html_to_lines};
use ufill::repositories::drugs::{closest_by_letters, has_inserted_letters};
use ufill::repositories::ocr_jobs::InMemoryOcrJobsRepository;
use ufill::schemas::ocr::EnvelopeDrug;
use ufill::services::ocr::{
    Catalog, Lookup, NearQuery, OcrSource, analyze_envelope, analyze_envelope_stream,
    check_edited_name, check_names, extract_detailed, extract_envelope_drugs, find_dispense_date,
    front_part, hide_unclear_names, line_scores, name_confidence, name_stem, name_variants,
    public_lines, search_term, unclear_marks, unit_for,
};

/// 흰 100x100 PNG (사진 준비를 통과하는 입력용).
const PNG: [u8; 287] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 100, 0, 0, 0, 100, 8, 2,
    0, 0, 0, 255, 128, 2, 3, 0, 0, 0, 230, 73, 68, 65, 84, 120, 156, 237, 210, 177, 17, 0, 32, 12,
    3, 49, 96, 255, 157, 195, 10, 249, 94, 170, 93, 253, 249, 206, 204, 97, 231, 45, 119, 136, 213,
    120, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32, 86, 32,
    86, 32, 214, 217, 251, 207, 241, 3, 197, 177, 156, 151, 206, 0, 0, 0, 0, 73, 69, 78, 68, 174,
    66, 96, 130,
];

fn lines<S: AsRef<str>>(texts: &[S]) -> Vec<String> {
    texts.iter().map(|s| s.as_ref().to_string()).collect()
}

fn make_reading<S: AsRef<str>>(texts: &[S]) -> OcrReading {
    OcrReading {
        lines: lines(texts),
        tokens: Vec::new(),
    }
}

/// 글자 조각별 점수를 얹은 읽기 결과 (흐린 봉투 실측용).
fn scored_reading<S: AsRef<str>>(texts: &[S], tokens: &[(&str, f32)]) -> OcrReading {
    OcrReading {
        lines: lines(texts),
        tokens: tokens.iter().map(|(t, p)| (t.to_string(), *p)).collect(),
    }
}

/// 비슷한 이름 찾기 가짜 약 데이터.
#[derive(Default)]
struct FakeCatalog {
    similar: HashMap<String, Vec<String>>,
    products: RefCell<Vec<String>>,
    /// `true`면 `names_by_letters`가 빈 목록을 돌려준다 (사진 쪽 Python 더블과 같음).
    no_letters: bool,
}

impl FakeCatalog {
    fn with_products(products: &[&str]) -> Self {
        Self {
            similar: HashMap::new(),
            products: RefCell::new(products.iter().map(|s| s.to_string()).collect()),
            no_letters: false,
        }
    }
}

impl Catalog for FakeCatalog {
    fn similar_names(&self, _kind: &str, name: &str, limit: i64) -> Vec<String> {
        self.similar
            .get(name)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(limit.max(0) as usize)
            .collect()
    }

    fn names_containing(&self, _kind: &str, part: &str, limit: i64) -> Vec<String> {
        let mut out = Vec::new();
        for name in self.products.borrow().iter() {
            if name.contains(part) {
                out.push(name.clone());
                if out.len() >= limit.max(0) as usize {
                    break;
                }
            }
        }
        out
    }

    fn names_starting(&self, _kind: &str, prefix: &str, limit: i64) -> Vec<String> {
        let mut found: Vec<String> = self
            .products
            .borrow()
            .iter()
            .filter(|p| p.starts_with(prefix))
            .cloned()
            .collect();
        found.sort_by(|a, b| {
            a.chars()
                .count()
                .cmp(&b.chars().count())
                .then_with(|| a.cmp(b))
        });
        found.into_iter().take(limit.max(0) as usize).collect()
    }

    fn names_by_letters(&self, _kind: &str, name: &str, limit: i64) -> Vec<String> {
        if self.no_letters {
            return Vec::new();
        }
        closest_by_letters(name, &self.products.borrow(), limit)
    }
}

/// 공공 API 조회 흉내. `add_on`에 있는 검색어가 오면 약을 약 데이터에 넣는다.
///
/// `answerable`에 있는 검색어만 허가정보가 답한 것으로 친다 (Python `_permit_lookup`과 같음).
/// `add_on_near`는 앞의 또렷한 글자·빈칸 모양으로 물을 때 넣는다.
struct FakeLookup<'a> {
    report: Option<PermitReport>,
    answerable: std::collections::HashSet<String>,
    asked: RefCell<Vec<Vec<String>>>,
    nears: RefCell<Vec<Option<HashMap<String, NearQuery>>>>,
    add_on: HashMap<String, Vec<String>>,
    add_on_near: HashMap<String, Vec<String>>,
    catalog: &'a FakeCatalog,
}

impl<'a> FakeLookup<'a> {
    fn plain(catalog: &'a FakeCatalog) -> Self {
        Self {
            report: None,
            answerable: std::collections::HashSet::new(),
            asked: RefCell::new(Vec::new()),
            nears: RefCell::new(Vec::new()),
            add_on: HashMap::new(),
            add_on_near: HashMap::new(),
            catalog,
        }
    }

    fn permit(
        catalog: &'a FakeCatalog,
        answerable: &[&str],
        cancelled: Vec<CancelledPermit>,
    ) -> Self {
        Self {
            report: Some(PermitReport {
                cancelled,
                answered: std::collections::HashSet::new(),
                timed_out: false,
            }),
            answerable: answerable.iter().map(|s| s.to_string()).collect(),
            asked: RefCell::new(Vec::new()),
            nears: RefCell::new(Vec::new()),
            add_on: HashMap::new(),
            add_on_near: HashMap::new(),
            catalog,
        }
    }
}

impl Lookup for FakeLookup<'_> {
    fn lookup(&mut self, terms: Vec<String>, near: Option<HashMap<String, NearQuery>>) {
        {
            let mut catalog = self.catalog.products.borrow_mut();
            for term in &terms {
                if let Some(added) = self.add_on.get(term) {
                    for name in added {
                        if !catalog.contains(name) {
                            catalog.push(name.clone());
                        }
                    }
                }
            }
            if let Some(near) = &near {
                for key in near.keys() {
                    if let Some(added) = self.add_on_near.get(key) {
                        for name in added {
                            if !catalog.contains(name) {
                                catalog.push(name.clone());
                            }
                        }
                    }
                }
            }
        }
        if let Some(report) = self.report.as_mut() {
            for term in &terms {
                if self.answerable.contains(term) {
                    report.answered.insert(term.clone());
                }
            }
        }
        self.asked.borrow_mut().push(terms);
        self.nears.borrow_mut().push(near);
    }

    fn report(&self) -> Option<&PermitReport> {
        self.report.as_ref()
    }
}

/// 글자 읽기 흉내. `larger`가 있으면 크게 다시 읽기를 셈한다.
struct FakeOcr {
    reading: OcrReading,
    larger: Option<OcrReading>,
    rereads: RefCell<usize>,
}

impl FakeOcr {
    fn new(reading: OcrReading) -> Self {
        Self {
            reading,
            larger: None,
            rereads: RefCell::new(0),
        }
    }
}

impl OcrSource for FakeOcr {
    fn read(
        &self,
        _image: &[u8],
        progress: Option<OcrProgress<'_>>,
    ) -> Result<OcrReading, AppError> {
        if let Some(notify) = progress {
            notify("read", None);
            notify("lines", Some(self.reading.lines.len()));
        }
        Ok(self.reading.clone())
    }

    fn read_larger(
        &self,
        _image: &[u8],
        on_start: Option<&dyn Fn()>,
    ) -> Result<Option<OcrReading>, AppError> {
        *self.rereads.borrow_mut() += 1;
        if let Some(start) = on_start {
            start();
        }
        Ok(self.larger.clone())
    }
}

/// 항상 넘어지는 글자 읽기 (스트림 오류 줄용).
struct FailOcr;

impl OcrSource for FailOcr {
    fn read(
        &self,
        _image: &[u8],
        _progress: Option<OcrProgress<'_>>,
    ) -> Result<OcrReading, AppError> {
        Err(AppError::new(
            "OCR_UNAVAILABLE",
            "OCR 서버에 연결할 수 없습니다.",
            503,
        ))
    }

    fn read_larger(
        &self,
        _image: &[u8],
        _on_start: Option<&dyn Fn()>,
    ) -> Result<Option<OcrReading>, AppError> {
        Ok(None)
    }
}

// 실제 Surya가 읽은 봉투 글자 (실측, 글자를 틀리게 읽은 부분 그대로).
fn surya_lines() -> Vec<String> {
    lines(&[
        "4,800 원",
        "· 원자정보:",
        "약품사진 | 약품명 | 목약안내(부약일/보수/일수) | 주의사항",
        "레보프라이트정",
        "백색의 원형 정제 | 【위장문동조율 및 진경제】",
        "위한관 용성 조절제 | 1정복3회7일분",
        "기밀용기, 상온보관,",
        "액체용질",
        "역사던캡슐150mg",
        "종진한 상부 환색, 하부 | 【H2 차단제】",
        "위산화의 회체제, 위적항, 상이지침결정,",
        "위신도 역동결정 하한 자피제 | 1알술박2회7일분",
        "에디약디에스장용갑낼 [정장제]",
        "상·백색·허·백색의... | 분말 운상균제제로장내세균충을 청상화·",
        "장내세균충이 이상에 의한 정장, 번비, 취한 | 1림승제3회3일분",
        "세크런캡슐",
        "각종 감염증 치료 | 1캡슐씩 3회 3일분",
        // 끝 글자를 틀리게 읽었지만 뒤에 [약 종류]가 붙어 있으면 이름으로 본다 (단위는 모르면 비움).
        "에디약디에스장용잡별 [정장제]",
        "장내세균충이 이상에 의한 정장 | 1흡승제3회3일분",
        "1일 3회 3일분 ○식후 즉시",
    ])
}

#[test]
fn extract_pairs_name_with_following_dosage() {
    let drugs = extract_envelope_drugs(&surya_lines())
        .into_iter()
        .map(|d| (d.name, d.amount, d.unit, d.times_per_day, d.days))
        .collect::<Vec<_>>();
    assert_eq!(
        drugs,
        [
            (
                Some("레보프라이트정".to_string()),
                Some("1".to_string()),
                Some("정".to_string()),
                Some(3),
                Some(7)
            ),
            (
                Some("역사던캡슐150mg".to_string()),
                Some("1".to_string()),
                Some("캡슐".to_string()),
                Some(2),
                Some(7)
            ),
            (
                Some("에디약디에스장용갑낼".to_string()),
                Some("1".to_string()),
                Some("캡슐".to_string()),
                Some(3),
                Some(3)
            ),
            (
                Some("세크런캡슐".to_string()),
                Some("1".to_string()),
                Some("캡슐".to_string()),
                Some(3),
                Some(3)
            ),
            (
                Some("에디약디에스장용잡별".to_string()),
                Some("1".to_string()),
                None,
                Some(3),
                Some(3)
            ),
        ]
    );
}

#[test]
fn extract_keeps_unknown_values_empty() {
    // 이름 없이 복용방법만, 복용방법 없이 이름만 읽혔으면 빈 값으로 둔다 (지어내지 않음).
    let drugs = extract_envelope_drugs(&lines(&["약품명", "0.5정씩2회5일분", "타이레놀정(예시)"]));
    assert_eq!(
        (
            drugs[0].name.clone(),
            drugs[0].amount.clone(),
            drugs[0].unit.clone()
        ),
        (None, Some("0.5".to_string()), Some("정".to_string()))
    );
    assert_eq!(
        (
            drugs[1].name.clone(),
            drugs[1].amount.clone(),
            drugs[1].times_per_day
        ),
        (Some("타이레놀정(예시)".to_string()), None, None)
    );
}

// 실제 Surya가 읽은 다른 모양의 봉투: 표의 칸이 나뉘고, 아래에 문장으로 복용방법이 또 있음.
fn split_lines() -> Vec<String> {
    lines(&[
        "정정호(예시) 님 (만 72세 / 여)",
        "약품 | 약품명 | 효능 | 1회 | 횟수 | 일수",
        "트리메부틴정100mg",
        "트리메부틴말레산염 100mg | 위장운동 조절 | 1정 | 3회 | 5일",
        "무코스타정100mg",
        "레바미피드 100mg | 위점막 보호 | 1정 | 3회 | 5일",
        "복용 방법",
        "· 트리메부틴정100mg : 1회 1정, 1일 3회 식후 30분",
        "· 무코스타정100mg : 1회 1정, 1일 3회 식후 30분",
    ])
}

#[test]
fn extract_split_cells_and_sentence_merge() {
    let drugs = extract_envelope_drugs(&split_lines())
        .into_iter()
        .map(|d| (d.name, d.amount, d.unit, d.times_per_day, d.days, d.timing))
        .collect::<Vec<_>>();
    // '1정' 칸은 이름이 아니고, 같은 약이 문장에 또 나와도 하나로 합친다. 일수는 표, 복용 시간은 문장에서.
    assert_eq!(
        drugs,
        [
            (
                Some("트리메부틴정100mg".to_string()),
                Some("1".to_string()),
                Some("정".to_string()),
                Some(3),
                Some(5),
                Some("식후 30분".to_string())
            ),
            (
                Some("무코스타정100mg".to_string()),
                Some("1".to_string()),
                Some("정".to_string()),
                Some(3),
                Some(5),
                Some("식후 30분".to_string())
            ),
        ]
    );
}

#[test]
fn table_wins_over_sentence() {
    // 표에서 읽은 값을 먼저 쓰고, 문장은 빈 값만 채운다.
    let lines = lines(&[
        "약품명",
        "가나정(예시)",
        "효능 | 2정 | 3회 | 5일",
        "· 가나정(예시) : 1회 1정, 1일 2회 식전 30분",
    ]);
    let drug = &extract_envelope_drugs(&lines)[0];
    assert_eq!(
        (
            drug.amount.clone(),
            drug.times_per_day,
            drug.days,
            drug.timing.clone()
        ),
        (
            Some("2".to_string()),
            Some(3),
            Some(5),
            Some("식전 30분".to_string())
        )
    );
}

#[test]
fn sentence_only_has_no_days() {
    let drug = &extract_envelope_drugs(&lines(&[
        "약품명",
        "· 가나캡슐(예시) : 1회 1캡슐, 1일 2회 취침 전",
    ]))[0];
    assert_eq!(
        (
            drug.name.clone(),
            drug.amount.clone(),
            drug.unit.clone(),
            drug.times_per_day,
            drug.days,
            drug.timing.clone()
        ),
        (
            Some("가나캡슐(예시)".to_string()),
            Some("1".to_string()),
            Some("캡슐".to_string()),
            Some(2),
            None,
            Some("취침 전".to_string())
        )
    );
}

// 실제 Surya가 읽은 약제비 영수증: 숫자만 있는 복용방법 표 + 오른쪽 복약안내 칸.
fn receipt_lines() -> Vec<String> {
    lines(&[
        "환자성명 | 홍길동(예시)",
        "약제비충액 | 22,310",
        "비급여[전백분인] ③ | 0",
        "총수납금액 | 현금영수증 0",
        "사업자등록번호 | 000-00-00000",
        "투약량 | 횟수 | 일수",
        "씨레메드캡슬 100mg | 1 | 2 | 7",
        "라베 졸정 10mg | 1 | 2 | 7",
        "액손SR정 | 1 | 2 | 7",
        "복약안내 1일 3회 일분 매",
        "짜레메드캡슬 100mg (소염진통제)",
        "An illustration showing a white capsule with a blue cap on the left",
        "액손SR정 (근아완제)",
    ])
}

#[test]
fn receipt_number_table_and_table_drugs_only() {
    let drugs = extract_envelope_drugs(&receipt_lines())
        .into_iter()
        .map(|d| (d.name, d.amount, d.unit, d.times_per_day, d.days))
        .collect::<Vec<_>>();
    // 금액 줄은 약이 아니고, 표 밖에 이름만 따로 적힌 약('짜레메드캡슬')은 빠진다.
    assert_eq!(
        drugs,
        [
            (
                Some("씨레메드캡슬 100mg".to_string()),
                Some("1".to_string()),
                Some("캡슐".to_string()),
                Some(2),
                Some(7)
            ),
            (
                Some("라베 졸정 10mg".to_string()),
                Some("1".to_string()),
                Some("정".to_string()),
                Some(2),
                Some(7)
            ),
            (
                Some("액손SR정".to_string()),
                Some("1".to_string()),
                Some("정".to_string()),
                Some(2),
                Some(7)
            ),
        ]
    );
}

// 제목이 여러 줄로 나뉘고 숫자 셋이 한 칸에 띄어 읽히며, 약 이름 → (약 종류) 아래에 성분 줄이 있는 봉투.
fn split_header_receipt_lines() -> Vec<String> {
    lines(&[
        "이름과 약을 꼭 확인하세요. + 내복약 +",
        "약품명 및 용량 | 복 용 법 | 1 회",
        "투약량 | 1 일",
        "투여량수 | 투 약",
        "일 수",
        "삼진디아제판정2일리그람 (항불안제)",
        "- 진정 및 안정 효과를 나타내으로써 각종 불안장애를 개선하는 약 | | 1.00 | 3 | 1",
        "라니스정 (위산과다증약)",
        "- 위산 분비를 억제함으로써 각종 위산과다증상을 개선하는 약 | | 1.00 | 3 | 1",
        "동광복시스로마이신정 (항생제)",
        "- 새균의 단백질 항성을 억제하여 항균작용을 나타내는 약 | | 1.00 | 3 | 1",
        "세브론랩솔 (거담제)",
        "- 점액용해 작용을 통해 재담배를 근관증상을 완화시키는 약 | | 1.00 | 3 | 1",
        "○ ○ 약 국",
        "(제기 11호사식) 약제비 계산서·영수증",
        "투 약 일 수 | 1",
        "이간(공휴일)조제 | 여간 [ V ] (공휴일) [ ]",
        "약제내용액(①+②+③) | 6,880 원",
        "현 금 | 2,000 원",
        "현금증액수 | 신생환전액",
    ])
}

#[test]
fn split_header_number_table_reads_all_drugs() {
    let drugs = extract_envelope_drugs(&split_header_receipt_lines())
        .into_iter()
        .map(|d| (d.name, d.amount, d.times_per_day, d.days))
        .collect::<Vec<_>>();
    // 여러 줄 제목도 표로 알아보고 '1.00 | 3 | 1'을 1회 1·하루 3회·1일로 읽는다.
    // 끝 글자를 틀리게 읽은 이름도 숫자 칸 앞에 있으면 이름으로 받는다. 영수증 글자는 약이 아니다.
    assert_eq!(
        drugs,
        [
            (
                Some("삼진디아제판정2일리그람 (항불안제)".to_string()),
                Some("1".to_string()),
                Some(3),
                Some(1)
            ),
            (
                Some("라니스정 (위산과다증약)".to_string()),
                Some("1".to_string()),
                Some(3),
                Some(1)
            ),
            (
                Some("동광복시스로마이신정 (항생제)".to_string()),
                Some("1".to_string()),
                Some(3),
                Some(1)
            ),
            (
                Some("세브론랩솔 (거담제)".to_string()),
                Some("1".to_string()),
                Some(3),
                Some(1)
            ),
        ]
    );
}

#[test]
fn receipt_cells_are_not_names_without_table() {
    // 복용방법 표를 못 알아본 봉투에서도 영수증 칸의 글자는 약 이름으로 넣지 않는다.
    let mut all = lines(&["약품명", "가나정(예시)"]);
    all.extend(split_header_receipt_lines()[14..].to_vec());
    assert_eq!(
        extract_envelope_drugs(&all)
            .into_iter()
            .map(|d| d.name)
            .collect::<Vec<_>>(),
        [Some("가나정(예시)".to_string())]
    );
}

#[test]
fn split_header_public_lines_start_at_title() {
    assert_eq!(
        public_lines(&split_header_receipt_lines())[0],
        "약품명 및 용량 | 복 용 법 | 1 회"
    );
}

#[test]
fn receipt_public_lines_start_at_table() {
    let shown = public_lines(&receipt_lines());
    assert_eq!(shown[0], "투약량 | 횟수 | 일수");
    assert!(
        !shown
            .iter()
            .any(|line| line.contains("사업자") || line.contains("illustration"))
    );
}

#[test]
fn public_lines_drop_private_info() {
    let shown = public_lines(&lines(&[
        "교부번호 : 1234",
        "약품명 | 주의사항",
        "환자정보 : 홍길동(만41세/여)",
        "el. 031-622-7528",
        "레보정",
        "부산광역시 테스트구 가상길 23 (가상주소)",
        "일명로 119",
        "서울시 예시구 예시동 12",
        "예시약국 약사 홍길동",
        "· 다른 약을 함께 드실 때는 약사와 상담하세요.",
    ]));
    assert_eq!(
        shown,
        [
            "약품명 | 주의사항",
            "레보정",
            "· 다른 약을 함께 드실 때는 약사와 상담하세요."
        ]
    );
}

fn drug(name: &str) -> EnvelopeDrug {
    EnvelopeDrug {
        name: Some(name.to_string()),
        amount: None,
        unit: None,
        times_per_day: None,
        days: None,
        timing: None,
        verified: false,
        unclear: false,
        read_text: None,
        truncated: false,
        not_found: false,
        cancelled: None,
        cancelled_date: None,
        lookup_failed: false,
        unclear_fields: Vec::new(),
        suggestions: Vec::new(),
        suggestion_units: HashMap::new(),
    }
}

#[test]
fn check_names_verified_or_suggestions_without_renaming() {
    let catalog = FakeCatalog {
        similar: HashMap::from([
            (
                "라니스정".to_string(),
                vec!["라니스정".to_string(), "라니스정150mg".to_string()],
            ),
            (
                "동광복시스로마이신정".to_string(),
                vec![
                    "동광록시스로마이신정".to_string(),
                    "록시스로마이신정".to_string(),
                    "가나정".to_string(),
                    "다라정".to_string(),
                ],
            ),
        ]),
        products: RefCell::new(Vec::new()),
        no_letters: false,
    };
    let drugs = vec![
        drug("라니스정 (위산과다증약)"),
        drug("동광복시스로마이신정 (항생제)"),
        drug("세브론랩솔"),
        EnvelopeDrug {
            name: None,
            ..drug("이름없음")
        },
    ];
    let checked = check_names(drugs, &catalog);
    // 괄호 속 약 종류는 빼고 찾는다.
    assert_eq!(
        (checked[0].verified, checked[0].suggestions.clone()),
        (true, vec![])
    );
    // 읽은 이름은 그대로 두고 비슷한 이름은 최대 3개.
    assert_eq!(
        checked[1].name.as_deref(),
        Some("동광복시스로마이신정 (항생제)")
    );
    assert_eq!(
        (checked[1].verified, checked[1].suggestions.clone()),
        (
            false,
            vec![
                "동광록시스로마이신정".to_string(),
                "록시스로마이신정".to_string(),
                "가나정".to_string()
            ]
        )
    );
    assert_eq!(
        (checked[2].verified, checked[2].suggestions.clone()),
        (false, vec![])
    );
    assert_eq!(checked[3].suggestions, Vec::<String>::new());
}

#[test]
fn special_chars_around_name_are_trimmed() {
    // 이름 앞뒤의 특수 문자는 떼고 이름으로 본다 (짝이 맞는 괄호는 남김).
    let cells = [
        "*가나정500mg",
        "가나정*",
        "※가나정",
        "▶가나정◀",
        "\"가나정\"",
        "#가나정;",
        "가나정(예시))",
        "가나캡슐 [정장제]*",
    ];
    let names: Vec<Option<String>> = cells
        .iter()
        .map(|c| {
            extract_envelope_drugs(&lines(&[
                "약품명 | 복용법",
                &format!("{c} | 1정씩3회7일분"),
            ]))[0]
                .name
                .clone()
        })
        .collect();
    assert_eq!(
        names,
        [
            Some("가나정500mg".to_string()),
            Some("가나정".to_string()),
            Some("가나정".to_string()),
            Some("가나정".to_string()),
            Some("가나정".to_string()),
            Some("가나정".to_string()),
            Some("가나정(예시)".to_string()),
            Some("가나캡슐".to_string()),
        ]
    );
}

#[test]
fn capsule_misread_is_verified_as_capsule() {
    // '캡술·캡슬·캡 술'은 약 데이터와 견줄 때 '캡슐'로 보고, 확인되면 이름도 '캡슐'로 고친다.
    let catalog = FakeCatalog {
        similar: HashMap::from([("가나캡슐".to_string(), vec!["가나캡슐".to_string()])]),
        products: RefCell::new(Vec::new()),
        no_letters: false,
    };
    let checked = check_names(
        vec![
            drug("가나캡술"),
            drug("가나캡슬 (예시)"),
            drug("가나캡 술"),
            drug("다라캡술"),
        ],
        &catalog,
    );
    assert_eq!(
        checked
            .into_iter()
            .map(|d| (d.name, d.verified))
            .collect::<Vec<_>>(),
        [
            (Some("가나캡슐".to_string()), true),
            (Some("가나캡슐 (예시)".to_string()), true),
            (Some("가나캡슐".to_string()), true),
            (Some("다라캡술".to_string()), false),
        ]
    );
}

#[test]
fn unit_from_name_form_and_clear_read_unit() {
    // 정·캡슐은 이름의 제형 먼저 (OCR이 단위 글자를 자주 틀림).
    assert_eq!(unit_for(Some("가나캡슐"), "정씩"), Some("캡슐".to_string()));
    assert_eq!(unit_for(Some("가나정"), "알술박"), Some("정".to_string()));
    // 가루약·물약·붙이는 약은 이름으로.
    assert_eq!(unit_for(Some("가나산"), ""), Some("포".to_string()));
    assert_eq!(unit_for(Some("가나세립"), ""), Some("포".to_string()));
    assert_eq!(unit_for(Some("가나시럽"), ""), Some("mL".to_string()));
    assert_eq!(unit_for(Some("가나현탁액"), ""), Some("mL".to_string()));
    assert_eq!(unit_for(Some("가나패치"), ""), Some("매".to_string()));
    // 바르는 약은 비움.
    assert_eq!(unit_for(Some("가나연고"), ""), None);
    // 물약·가루약은 봉투에 읽힌 단위 글자 먼저 (스틱 포장 시럽 '1포씩'), 봉은 포.
    assert_eq!(unit_for(Some("가나시럽"), "포씩"), Some("포".to_string()));
    assert_eq!(unit_for(Some("가나과립"), "봉씩"), Some("포".to_string()));
    assert_eq!(unit_for(Some("가나과립"), "mL씩"), Some("mL".to_string()));
    assert_eq!(unit_for(None, "mL"), Some("mL".to_string()));
}

#[test]
fn liquid_dosage_reads_ml_unit() {
    let drugs = extract_envelope_drugs(&lines(&[
        "약품명",
        "가나시럽 | 1포씩3회5일분",
        "다라시럽 | 5mL | 3회 | 5일",
    ]));
    assert_eq!(
        drugs
            .into_iter()
            .map(|d| (d.name, d.amount, d.unit, d.times_per_day, d.days))
            .collect::<Vec<_>>(),
        [
            (
                Some("가나시럽".to_string()),
                Some("1".to_string()),
                Some("포".to_string()),
                Some(3),
                Some(5)
            ),
            (
                Some("다라시럽".to_string()),
                Some("5".to_string()),
                Some("mL".to_string()),
                Some(3),
                Some(5)
            ),
        ]
    );
}

#[test]
fn blurry_read_unit_falls_back_to_name() {
    let text = lines(&["약품명", "가나시럽 | 1포씩3회5일분"]);
    let tokens = [
        ("<td>", 1.0),
        ("가나시럽", 0.99),
        ("</td><td>", 1.0),
        ("1", 0.99),
        ("포", 0.2),
        ("씩3회5일분", 0.99),
        ("</td>", 1.0),
    ];
    let catalog = FakeCatalog {
        similar: HashMap::from([("가나시럽".to_string(), vec!["가나시럽".to_string()])]),
        products: RefCell::new(Vec::new()),
        no_letters: false,
    };
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(scored_reading(&text, &tokens));
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        None::<&mut FakeLookup<'_>>,
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    // 흐린 '포'는 버리고 이름(시럽)으로 mL.
    assert_eq!(
        (result.drugs[0].amount.clone(), result.drugs[0].unit.clone()),
        (Some("1".to_string()), Some("mL".to_string()))
    );
}

#[test]
fn suggestion_units_when_unit_unknown() {
    // 표의 '세브론랩솔'은 제형을 몰라 단위가 비고, 제안 이름마다 단위를 준다 (고르면 화면이 채움).
    let text = lines(&["투약량 | 횟수 | 일수", "세브론랩솔 | 1.00 | 3 | 1"]);
    let catalog = FakeCatalog {
        similar: HashMap::from([(
            "세브론랩솔".to_string(),
            vec![
                "세브론캡슐".to_string(),
                "세브론과립".to_string(),
                "세브론연고".to_string(),
            ],
        )]),
        products: RefCell::new(Vec::new()),
        no_letters: false,
    };
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(make_reading(&text));
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        None::<&mut FakeLookup<'_>>,
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    let found = &result.drugs[0];
    assert_eq!(
        (found.name.clone(), found.amount.clone(), found.unit.clone()),
        (Some("세브론랩솔".to_string()), Some("1".to_string()), None)
    );
    assert_eq!(
        found.suggestion_units,
        HashMap::from([
            ("세브론캡슐".to_string(), "캡슐".to_string()),
            ("세브론과립".to_string(), "포".to_string()),
        ])
    );
}

#[test]
fn no_suggestion_units_when_unit_known() {
    let text = lines(&["투약량 | 횟수 | 일수", "가나정 | 1.00 | 3 | 1"]);
    let catalog = FakeCatalog {
        similar: HashMap::from([("가나정".to_string(), vec!["가다정".to_string()])]),
        products: RefCell::new(Vec::new()),
        no_letters: false,
    };
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(make_reading(&text));
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        None::<&mut FakeLookup<'_>>,
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    assert_eq!(
        (
            result.drugs[0].unit.clone(),
            result.drugs[0].suggestion_units.clone()
        ),
        (Some("정".to_string()), HashMap::new())
    );
}

// 실측 봉투(이름이 칸 폭에 맞춰 '...'으로 잘려 인쇄됨)를 Surya가 읽은 줄의 일부.
fn truncated_lines() -> Vec<String> {
    lines(&[
        "약물사진 | 약품명 | 복약안내(부록방/척수/필수) | 주의사항",
        "카두라액스얼셔방정...",
        "흰색 필름코딩정으로... | 혈입강하제 양성전립선 비대에 의한",
        "필름코딩정으로 넘세는... | 빈노, 노실금 치료제: 방광 근육 경련",
        "울트라셋이알세미...",
        "황색의 염형 필름코딩",
        "가스트랙스과립",
    ])
}

#[test]
fn truncated_names_are_kept_but_descriptions_are_not() {
    let drugs = extract_envelope_drugs(&truncated_lines())
        .into_iter()
        .map(|d| (d.name, d.truncated))
        .collect::<Vec<_>>();
    assert_eq!(
        drugs,
        [
            (Some("카두라액스얼셔방정".to_string()), true),
            (Some("울트라셋이알세미".to_string()), true),
            (Some("가스트랙스과립".to_string()), false),
        ]
    );
}

#[test]
fn truncated_name_suggests_up_to_three_starting_names() {
    let catalog = FakeCatalog::with_products(&[
        "울트라셋이알세미정(트라마돌염산염·아세트아미노펜)",
        "울트라셋이알세미정50mg",
        "울트라셋이알세미정75mg",
        "울트라셋이알세미정100mg",
        "울트라셋정",
    ]);
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(make_reading(&["약품명", "울트라셋이알세미..."]));
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        None::<&mut FakeLookup<'_>>,
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    let found = &result.drugs[0];
    // 4개 넘게 있어도 가장 비슷한(덧붙은 글자가 적은) 3개까지.
    assert_eq!(
        (
            found.name.clone(),
            found.truncated,
            found.verified,
            found.not_found
        ),
        (Some("울트라셋이알세미".to_string()), true, false, false)
    );
    assert_eq!(
        found.suggestions,
        [
            "울트라셋이알세미정50mg",
            "울트라셋이알세미정75mg",
            "울트라셋이알세미정100mg"
        ]
    );
}

#[test]
fn html_to_lines_strips_tokens_and_image_alt() {
    // 모델 답에서 화면 글자가 아닌 부분(특수 토큰·그림 설명)은 빼고 표 칸은 ' | '로 잇는다.
    let text = "<|Text|><|0|><|100|><p>조제약 복약안내</p><|Table|><table><tr><th>약품사진<th>약품명<tr><td><img alt=\"약품사진 1: 지어낸 설명\"/><td>레보정<br/>백색의 원형 정제<td>1정씩3회7일분</table><|im_end!>";
    assert_eq!(
        html_to_lines(text),
        [
            "조제약 복약안내",
            "약품사진 | 약품명",
            "레보정",
            "백색의 원형 정제 | 1정씩3회7일분"
        ]
    );
}

// 실제 Surya 답의 일부와 글자 조각별 확신 점수 (흐린 봉투 사진 실측 값).
fn blurry_tokens() -> Vec<(String, f32)> {
    [
        ("<td><img alt=\"세토펜이압서방정 사진\"/>", 1.0),
        ("<td><b>", 1.0),
        ("알", 0.99),
        ("비", 0.99),
        ("스", 1.0),
        ("정", 1.0),
        ("</b><td><b>", 1.0),
        ("세", 1.0),
        ("토", 0.97),
        ("펜", 0.39),
        ("이", 1.0),
        ("압", 0.15),
        ("서", 1.0),
        ("방", 1.0),
        ("정", 1.0),
        ("</b> (해열", 0.2),
        ("진통제)", 0.2),
    ]
    .iter()
    .map(|(t, p)| (t.to_string(), *p))
    .collect()
}

fn blurry_reading() -> OcrReading {
    OcrReading {
        lines: lines(&["알비스정", "세토펜이압서방정"]),
        tokens: blurry_tokens(),
    }
}

#[test]
fn name_confidence_is_lowest_letter_outside_image_alt() {
    let reading = blurry_reading();
    assert_eq!(name_confidence(&reading, "알비스정"), Some(0.99));
    // 그림 설명(alt) 속 같은 이름은 보지 않고, 괄호 속 약 종류도 보지 않는다.
    assert_eq!(
        name_confidence(&reading, "세토펜이압서방정 (해열진통제)"),
        Some(0.15)
    );
    // 점수가 없는 OCR(mock)이나 답에서 못 찾은 이름은 검사하지 않는다.
    assert_eq!(
        name_confidence(&make_reading::<&str>(&[]), "세토펜이압서방정"),
        None
    );
    assert_eq!(name_confidence(&reading, "가나정"), None);
}

#[test]
fn unclear_name_is_hidden_but_verified_name_is_kept() {
    let reading = blurry_reading();
    let drugs = vec![
        drug("알비스정"),
        EnvelopeDrug {
            amount: Some("1".to_string()),
            suggestions: vec!["세토펜이알서방정".to_string()],
            ..drug("세토펜이압서방정")
        },
    ];
    let hidden = hide_unclear_names(drugs, &reading);
    assert_eq!(
        (hidden[0].name.clone(), hidden[0].unclear),
        (Some("알비스정".to_string()), false)
    );
    // 흐린 글자가 있으면 이름은 지우고 제안·복용방법은 남긴다.
    assert_eq!(
        (
            hidden[1].name.clone(),
            hidden[1].unclear,
            hidden[1].suggestions.clone(),
            hidden[1].amount.clone()
        ),
        (
            None,
            true,
            vec!["세토펜이알서방정".to_string()],
            Some("1".to_string())
        )
    );
    // 비교할 수 있게 흐린 글자('펜' 0.39, '압' 0.15)만 '?'로 바꾼 읽힌 글자를 같이 준다.
    assert_eq!(hidden[1].read_text.as_deref(), Some("세토?이?서방정"));
    assert_eq!(hidden[0].read_text, None);
    // 약 데이터에 똑같은 이름이 있으면 점수가 낮아도 읽은 것으로 본다.
    let verified = hide_unclear_names(
        vec![EnvelopeDrug {
            verified: true,
            ..drug("세토펜이압서방정")
        }],
        &reading,
    );
    assert_eq!(verified[0].name.as_deref(), Some("세토펜이압서방정"));
}

// 숫자 칸 표: 'HTML 답' 조각과 점수. 하루 횟수 '3'만 흐림.
fn table_tokens() -> Vec<(String, f32)> {
    [
        ("<tr><td>", 1.0),
        ("가나정", 0.99),
        ("</td><td>", 1.0),
        ("1.00", 0.98),
        ("</td><td>", 1.0),
        ("3", 0.31),
        ("</td><td>", 1.0),
        ("7", 0.97),
        ("</td></tr>", 1.0),
    ]
    .iter()
    .map(|(t, p)| (t.to_string(), *p))
    .collect()
}

fn table_reading() -> OcrReading {
    OcrReading {
        lines: lines(&["투약량 | 횟수 | 일수", "가나정 | 1.00 | 3 | 7"]),
        tokens: table_tokens(),
    }
}

#[test]
fn line_scores_follow_html_answer() {
    let reading = table_reading();
    let scores = line_scores(&reading, "가나정 | 1.00 | 3 | 7").expect("줄 점수가 있어야 한다");
    assert_eq!(scores[0], Some(0.99));
    let third = "가나정 | 1.00 | 3 | 7"
        .chars()
        .position(|c| c == '3')
        .expect("3이 있어야 한다");
    assert_eq!(scores[third], Some(0.31));
    let pipe = "가나정 | 1.00 | 3 | 7"
        .chars()
        .position(|c| c == '|')
        .expect("|이 있어야 한다");
    assert_eq!(scores[pipe], None);
    // 답에 없는 줄은 None (검사하지 않음).
    assert_eq!(line_scores(&reading, "다라정 | 1 | 2 | 3"), None);
}

#[test]
fn unclear_marks_point_at_blurry_letters_and_repeated_lines_keep_own_scores() {
    let tokens: Vec<(String, f32)> = [
        ("<p>", 1.0),
        ("기체", 0.99),
        ("용기", 0.99),
        ("</p><p>", 1.0),
        ("기체", 0.2),
        ("용기", 0.99),
        ("</p>", 1.0),
    ]
    .iter()
    .map(|(t, p)| (t.to_string(), *p))
    .collect();
    let reading = OcrReading {
        lines: lines(&["기체용기", "기체용기"]),
        tokens,
    };
    // 같은 글자 줄이 두 번 있어도 줄 순서대로 제자리 점수를 쓴다: 두 번째 줄의 '기체'만 흐림.
    assert_eq!(unclear_marks(&reading, &[0, 1], None), [vec![], vec![0, 1]]);
    // 점수를 못 주는 OCR이면 표시 없음.
    assert_eq!(
        unclear_marks(&make_reading(&["기체용기"]), &[0], None),
        vec![Vec::<i64>::new()]
    );
}

#[test]
fn response_has_marks_for_shown_lines() {
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(table_reading());
    let catalog = FakeCatalog::default();
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        None::<&mut FakeLookup<'_>>,
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    assert_eq!(
        result.lines,
        ["투약량 | 횟수 | 일수", "가나정 | 1.00 | 3 | 7"]
    );
    let third = "가나정 | 1.00 | 3 | 7"
        .chars()
        .position(|c| c == '3')
        .expect("3이 있어야 한다");
    assert_eq!(result.line_marks, [vec![], vec![third as i64]]);
}

// 흐린 봉투 실측: '에디약디에스장용잡별'(실제 메디락디에스장용캡슐), '알비스정'은 또렷함.
fn lookup_tokens() -> Vec<(String, f32)> {
    [
        ("<p>약품명</p><p>", 1.0),
        ("알", 0.99),
        ("비", 0.99),
        ("스", 1.0),
        ("정", 1.0),
        ("</p><p>1정씩3회3일분</p><p>", 1.0),
        ("에", 0.97),
        ("디", 0.97),
        ("약", 0.44),
        ("디", 1.0),
        ("에", 0.95),
        ("스", 1.0),
        ("장", 1.0),
        ("용", 0.75),
        ("잡", 0.43),
        ("별", 0.07),
        (" [정장제]</p><p>1캡슐씩3회3일분</p>", 1.0),
    ]
    .iter()
    .map(|(t, p)| (t.to_string(), *p))
    .collect()
}

fn lookup_reading() -> OcrReading {
    OcrReading {
        lines: lines(&[
            "약품명",
            "알비스정",
            "1정씩3회3일분",
            "에디약디에스장용잡별 [정장제]",
            "1캡슐씩3회3일분",
        ]),
        tokens: lookup_tokens(),
    }
}

#[test]
fn search_term_is_longest_well_read_part() {
    let reading = lookup_reading();
    assert_eq!(
        search_term(&reading, "에디약디에스장용잡별").as_deref(),
        Some("디에스장용")
    );
    assert_eq!(
        search_term(&reading, "알비스정").as_deref(),
        Some("알비스정")
    );
    // 점수가 없으면 앞 3글자.
    assert_eq!(
        search_term(&make_reading::<&str>(&[]), "세토펜이압서방정").as_deref(),
        Some("세토펜")
    );
}

#[test]
fn lookup_then_part_match_suggestion_and_not_found() {
    let catalog = FakeCatalog::default();
    let mut lookup = FakeLookup::plain(&catalog);
    lookup.add_on.insert(
        "디에스장용".to_string(),
        vec!["메디락디에스장용캡슐".to_string()],
    );
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(lookup_reading());
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    // 못 찾은 '알비스정'은 앞·뒤 한 글자를 뺀 검색어로 한 번 더 찾는다. 흐린 글자 앞의 '에디'로도 찾는다.
    assert_eq!(
        lookup.asked.borrow().clone(),
        vec![
            vec!["알비스정", "디에스장용", "에디"],
            vec!["비스정", "알비스"]
        ]
    );
    let (first, second) = (&result.drugs[0], &result.drugs[1]);
    // 또렷하게 읽었지만 어디에도 없음 → 이름 + '약 데이터에서 찾지 못했어요'.
    assert_eq!(
        (first.name.clone(), first.not_found, first.unclear),
        (Some("알비스정".to_string()), true, false)
    );
    // 흐린 이름은 가리고, 잘 읽은 부분이 그대로 들어간 약(3개 이하)을 제안.
    assert_eq!(
        (
            second.name.clone(),
            second.unclear,
            second.not_found,
            second.suggestions.clone()
        ),
        (None, true, false, vec!["메디락디에스장용캡슐".to_string()])
    );
    assert_eq!(second.read_text.as_deref(), Some("에디?디에스장용??"));
}

#[test]
fn part_match_skipped_when_too_many() {
    // 잘 읽은 부분이 흔한 말이라 들어간 약이 4개 이상이면 제안에 넣지 않는다.
    let catalog = FakeCatalog::with_products(&[
        "가0디에스장용정",
        "가1디에스장용정",
        "가2디에스장용정",
        "가3디에스장용정",
    ]);
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(lookup_reading());
    let mut lookup = FakeLookup::plain(&catalog);
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    assert_eq!(result.drugs[1].suggestions, Vec::<String>::new());
}

#[test]
fn sentence_dosage_positions_are_recorded() {
    let text = lines(&["약품명", "· 가나정 : 1회 1정, 1일 3회 식후 30분 5일분"]);
    let (_, src) = &extract_detailed(&text)[0];
    let line = &text[1];
    let mut found = HashMap::new();
    for (key, span) in src {
        found.insert(
            key.clone(),
            line.chars()
                .skip(span.start)
                .take(span.end - span.start)
                .collect::<String>(),
        );
    }
    assert_eq!(
        found,
        HashMap::from([
            ("amount".to_string(), "1".to_string()),
            ("read_unit".to_string(), "정".to_string()),
            ("times".to_string(), "3".to_string()),
            ("days".to_string(), "5".to_string()),
        ])
    );
}

#[test]
fn misread_letter_found_by_variant_search() {
    // 사진 읽기가 '엑'을 '액'으로 읽었는데 점수가 높아 가려지지 않은 경우 (실측).
    let text = lines(&["투약량 | 횟수 | 일수", "액손SR정 | 1 | 2 | 7"]);
    let tokens: Vec<(String, f32)> = [
        ("<td>", 1.0),
        ("액손SR정", 0.99),
        ("</td><td>1</td><td>2</td><td>7</td>", 1.0),
    ]
    .iter()
    .map(|(t, p)| (t.to_string(), *p))
    .collect();
    let catalog = FakeCatalog::default();
    let mut lookup = FakeLookup::plain(&catalog);
    lookup.add_on.insert(
        "손SR정".to_string(),
        vec![
            "엑손SR정(에페리손염산염)".to_string(),
            "에릭손SR정(에페리손염산염)".to_string(),
            "세카리손SR정(에페리손염산염)".to_string(),
        ],
    );
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(OcrReading {
        lines: text,
        tokens,
    });
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    assert_eq!(
        lookup.asked.borrow().clone(),
        vec![vec!["액손SR정"], vec!["손SR정", "액손SR"]]
    );
    let found = &result.drugs[0];
    // 이름은 바꾸지 않고, 짧은(덧붙은 글자가 적은) 이름부터 제안.
    assert_eq!(
        (found.name.clone(), found.not_found),
        (Some("액손SR정".to_string()), false)
    );
    assert_eq!(
        found.suggestions,
        [
            "엑손SR정(에페리손염산염)",
            "에릭손SR정(에페리손염산염)",
            "세카리손SR정(에페리손염산염)"
        ]
    );
}

#[test]
fn name_variants_drop_one_letter_each_side() {
    assert_eq!(name_variants("액손SR정"), ["손SR정", "액손SR"]);
    assert_eq!(name_variants("가나"), Vec::<String>::new());
}

// 제목이 한 칸에 붙어 틀리게 읽히고('부약성 항수 일수'), 숫자 셋이 한 칸에 띄어 읽히고('1 6 3'),
// 약 이름 → (약 종류) 아래에 성분 줄이 있는 봉투 (실측 모양, 이름은 예시).
fn ingredient_lines() -> Vec<String> {
    lines(&[
        "김예시 남",
        "약품사진 | 약품명/성분 | 복약안내 | 부약성 항수 일수",
        "해열진통정(예시)",
        "(해열진통제)",
        "예시성분 500mg | 식후에 복용하세요. | 1 3 5",
        "혈당강하서방정5/100-",
        "(당뇨병 치료제)",
        "가나다라성분 5mg",
        "헤로로로임상상정 100mg | 포개기 하세요",
        "식사와 함께 복용하세요. | 1 2 7",
    ])
}

#[test]
fn spaced_numbers_and_ingredient_lines() {
    let drugs = extract_envelope_drugs(&ingredient_lines())
        .into_iter()
        .map(|d| (d.name, d.amount, d.times_per_day, d.days))
        .collect::<Vec<_>>();
    // 숫자 셋을 1회 양·하루 횟수·일수로 읽고, 성분 줄('…정 100mg')은 약 이름으로 보지 않는다.
    assert_eq!(
        drugs,
        [
            (
                Some("해열진통정(예시)".to_string()),
                Some("1".to_string()),
                Some(3),
                Some(5)
            ),
            (
                Some("혈당강하서방정5/100".to_string()),
                Some("1".to_string()),
                Some(2),
                Some(7)
            ),
        ]
    );
}

#[test]
fn ingredient_lines_when_category_closes_with_square_bracket() {
    // 약 종류 줄의 닫는 괄호를 ']'로 읽어도 그 아래 성분 줄은 약 이름으로 보지 않는다.
    let changed: Vec<String> = ingredient_lines()
        .into_iter()
        .map(|line| {
            if line == "(당뇨병 치료제)" {
                "(당뇨병 치료제]".to_string()
            } else {
                line
            }
        })
        .collect();
    assert_eq!(
        format!("{:?}", extract_envelope_drugs(&changed)),
        format!("{:?}", extract_envelope_drugs(&ingredient_lines()))
    );
}

#[test]
fn description_text_is_not_recorded_as_found_drug() {
    // '정'으로 끝나도 약 데이터에 없으면 찾은 약으로 기록하지 않는다.
    let text = lines(&[
        "약품명 | 복약안내 | 투약량 횟수 일수",
        "가나정 | 1 | 3 | 1",
        "원색 서방정 | 1 | 3 | 1",
    ]);
    let catalog = FakeCatalog {
        similar: HashMap::from([("가나정".to_string(), vec!["가나정".to_string()])]),
        products: RefCell::new(Vec::new()),
        no_letters: false,
    };
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(make_reading(&text));
    let mut lookup = FakeLookup::plain(&catalog);
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    assert_eq!(result.extracted_names, ["가나정"]);
    assert_eq!(
        result
            .drugs
            .into_iter()
            .map(|d| (d.name, d.verified, d.not_found, d.suggestions))
            .collect::<Vec<_>>(),
        [
            (Some("가나정".to_string()), true, false, vec![]),
            (Some("원색 서방정".to_string()), false, true, vec![]),
        ]
    );
}

#[test]
fn name_drops_lead_mark_and_cut_tail() {
    // 앞의 비급여 표시와 뒤의 잘린 괄호를 떼고, 복합제 함량('10/5mg')도 뗀 이름으로 찾는다.
    let first =
        &extract_envelope_drugs(&lines(&["약품명 | 복용법", "▶비)푸링정 | 1정씩3회7일분"]))[0];
    let second =
        &extract_envelope_drugs(&lines(&["약품명 | 복용법", "(비)푸링정 | 1정씩3회7일분"]))[0];
    assert_eq!(first.name, second.name);
    assert_eq!(first.name.as_deref(), Some("푸링정"));
    let cut = &extract_envelope_drugs(&lines(&[
        "약품명 | 복용법",
        "▶다진서방정10/5mg_(1정 | 1정씩3회3일분",
    ]))[0];
    assert_eq!(cut.name.as_deref(), Some("다진서방정10/5mg"));
    assert!(
        name_variants("진서방정10/5mg")
            .iter()
            .any(|v| v.contains("진서방정"))
    );
    // 짝이 맞는 괄호는 그대로.
    let kept = &extract_envelope_drugs(&lines(&[
        "약품명 | 복용법",
        "코푸시럽(0.2g,3mg) | 2포씩3회3일분",
    ]))[0];
    assert_eq!(kept.name.as_deref(), Some("코푸시럽(0.2g,3mg)"));
}

#[test]
fn unclear_dosage_value_only_is_hidden() {
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(table_reading());
    let catalog = FakeCatalog::default();
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        None::<&mut FakeLookup<'_>>,
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    let found = &result.drugs[0];
    // 흐린 하루 횟수만 지우고 1회 양·일수는 그대로.
    assert_eq!(
        (
            found.name.clone(),
            found.amount.clone(),
            found.unit.clone(),
            found.times_per_day,
            found.days,
            found.unclear_fields.clone()
        ),
        (
            Some("가나정".to_string()),
            Some("1".to_string()),
            Some("정".to_string()),
            None,
            Some(7),
            vec!["times_per_day".to_string()]
        )
    );
}

#[test]
fn repeated_name_lines_and_spaced_capsule() {
    // Surya가 칸 이름을 두 번씩 읽고 '캡슐'을 '캡 술'로 읽어도 약 5개를 한 번씩 찾는다.
    let drugs = extract_envelope_drugs(&lines(&[
        "(기침약)",
        "임부|레드로피정",
        "임부|레드로피정",
        "흰색 정제 (실온보관)",
        "(가래제거약)",
        "뮤카란캡 술200 mg",
        "흰색 경질캡 술 (실온보관)",
        "(해열진통제)",
        "타이레 놀8시간이알서방정",
        "타이레 놀8시간이알서방정",
        "흰색 서방정 (실온보관)",
        "애니코프캡 술300 mg",
        "애니코프캡 술300 mg",
        "노랑/백색 경질캡 술 (실온보관)",
        "베아티린정",
        "베아티린정",
        "흰색 정제 (차광실온보관)",
    ]));
    assert_eq!(
        drugs.into_iter().map(|d| d.name).collect::<Vec<_>>(),
        [
            Some("레드로피정".to_string()),
            Some("뮤카란캡 술200 mg".to_string()),
            Some("타이레 놀8시간이알서방정".to_string()),
            Some("애니코프캡 술300 mg".to_string()),
            Some("베아티린정".to_string()),
        ]
    );
}

#[test]
fn labeled_dosage_before_or_after_name_and_cut_strength() {
    // '1회투약량 1 / 1일투여횟수 3 총투약일수 3'을 읽고, 이름보다 먼저 읽혀도 다음 이름에 붙인다.
    // 잘린 함량('500밀')과 괄호 속 쉼표('(0.2g,3mg)')가 있어도 이름으로 본다.
    let drugs = extract_envelope_drugs(&lines(&[
        "약품명 약품사진 복약안내",
        "*타이레놀이알서방정",
        "1회투약량 1",
        "1일투여횟수 3 충투약일수 3",
        "흰색 서방정",
        "(헤얼진통제)",
        "실온보관",
        "1회투약량 1",
        "1일투여횟수 3 충투약일수 3",
        "유테란캡셀200밀리그램",
        "흰색 경질캡슐",
        "*중근당아목시실린캡슐500밀",
        "1회투약량 1",
        "1일투여횟수 3 충투약일수 2",
        "주홍/황색 경질캡슐",
        "실온보관",
        "1회투약량 2",
        "1일투여횟수 3 충투약일수 3",
        "*코푸시럽_(0.2g,3mg)",
        "적색 시럽제",
    ]));
    assert_eq!(
        drugs
            .into_iter()
            .map(|d| (d.name, d.amount, d.times_per_day, d.days))
            .collect::<Vec<_>>(),
        [
            (
                Some("타이레놀이알서방정".to_string()),
                Some("1".to_string()),
                Some(3),
                Some(3)
            ),
            (
                Some("유테란캡셀200밀리그램".to_string()),
                Some("1".to_string()),
                Some(3),
                Some(3)
            ),
            (
                Some("중근당아목시실린캡슐500밀".to_string()),
                Some("1".to_string()),
                Some(3),
                Some(2)
            ),
            (
                Some("코푸시럽(0.2g,3mg)".to_string()),
                Some("2".to_string()),
                Some(3),
                Some(3)
            ),
        ]
    );
}

#[test]
fn dosage_header_without_cell_marks() {
    // 줄인 사진: 제목의 '|'가 빠져 표까지 영수증으로 보고 약이 0개였다.
    let drugs = extract_envelope_drugs(&lines(&[
        "약제비 계산서. 영수증 (별지제11호 사색)",
        "약 제 비 출 액 | 22,310",
        "투약량 횟수 일수",
        "세레메드캡슬 100mg | 1 2 7",
        "라베 졸정 10mg | 1 2 7",
        "노랑색 장용정 (실은보관)",
    ]));
    assert_eq!(
        drugs
            .into_iter()
            .map(|d| (d.name, d.amount, d.times_per_day, d.days))
            .collect::<Vec<_>>(),
        [
            (
                Some("세레메드캡슬 100mg".to_string()),
                Some("1".to_string()),
                Some(2),
                Some(7)
            ),
            (
                Some("라베 졸정 10mg".to_string()),
                Some("1".to_string()),
                Some(2),
                Some(7)
            ),
        ]
    );
}

#[test]
fn misread_form_searches_by_name_only() {
    // '캡슐'을 '칼셀'로 또렷하게 읽으면 이름('뮤테란')만으로 DB·공공 API에서 찾는다.
    assert_eq!(name_stem(Some("뮤테란칼셀")).as_deref(), Some("뮤테란"));
    // 제형을 제대로 읽었거나 너무 짧으면 떼지 않는다.
    for term in [
        "뮤테란",
        "뮤테란캡슐",
        "아세락캅셀",
        "타이레놀정",
        "타론칼셀",
    ] {
        assert_eq!(name_stem(Some(term)), None, "{term}은 떼지 않는다");
    }
    assert!(name_variants("유테란칼셀").contains(&"테란".to_string()));

    let catalog = FakeCatalog::default();
    let mut lookup = FakeLookup::plain(&catalog);
    lookup.add_on.insert(
        "뮤테란".to_string(),
        vec![
            "뮤테란캡슐100밀리그램(아세틸시스테인)".to_string(),
            "뮤테란캡슐200밀리그램(아세틸시스테인)".to_string(),
        ],
    );
    let text = lines(&["뮤테란칼셀200mg", "1캡슐씩3회7일분"]);
    let tokens: Vec<(String, f32)> = text
        .join("\n")
        .chars()
        .map(|c| (c.to_string(), 0.99))
        .collect();
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(OcrReading {
        lines: text,
        tokens,
    });
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    // 찾았으므로 앞·뒤 글자를 빼고 또 찾지 않는다.
    assert_eq!(lookup.asked.borrow().clone(), [["뮤테란칼셀", "뮤테란"]]);
    let found = &result.drugs[0];
    // 함량이 같은 약 먼저.
    assert_eq!(
        found.suggestions[0],
        "뮤테란캡슐200밀리그램(아세틸시스테인)"
    );
    assert!(!found.not_found && !found.verified);
    let checked = check_edited_name(&catalog, "뮤테란칼셀200mg", Some(&mut lookup));
    assert_eq!(
        checked.suggestions[0],
        "뮤테란캡슐200밀리그램(아세틸시스테인)"
    );
}

#[test]
fn two_wrong_letters_found_by_splitting_letters() {
    // '액사딘'을 '역사던'으로 또렷하게 읽어도 자음·모음으로 견줘 제안한다.
    let axadin = "액사딘캡슐150㎎(니자티딘)(수출명:비액사딘캡슐150밀리그람)";
    assert_eq!(
        closest_by_letters("역사던캡슐150mg", &[axadin.to_string()], 3),
        [axadin]
    );
    assert_eq!(
        closest_by_letters(
            "알비스정",
            &[
                "알리코프정".to_string(),
                "알레바정".to_string(),
                "아로베스트정".to_string()
            ],
            3
        ),
        Vec::<String>::new()
    );
    let catalog = FakeCatalog::with_products(&[axadin]);
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(make_reading(&["역사던캡슐150mg", "1캡슐씩2회7일분"]));
    let mut lookup = FakeLookup::plain(&catalog);
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    let found = &result.drugs[0];
    assert_eq!(
        (
            found.name.clone(),
            found.suggestions.clone(),
            found.not_found
        ),
        (
            Some("역사던캡슐150mg".to_string()),
            vec![axadin.to_string()],
            false
        )
    );
    // 찾았으면 크게 다시 읽지 않는다.
    assert_eq!(*ocr.rereads.borrow(), 0);
}

#[test]
fn missing_drug_is_read_again_larger_then_db_and_api() {
    // DB에 없으면 사진을 크게 다시 읽은 이름으로 공공 API까지 찾는다. 이름은 바꾸지 않는다.
    let axadin = "액사딘캡슐150㎎(니자티딘)(수출명:비액사딘캡슐150밀리그람)";
    let catalog = FakeCatalog::default();
    let mut lookup = FakeLookup::plain(&catalog);
    lookup
        .add_on
        .insert("액사딘캡슐".to_string(), vec![axadin.to_string()]);
    let first = make_reading(&["역사던캡슐150mg", "1캡슐씩2회7일분"]);
    let larger = OcrReading {
        lines: lines(&["액사딘캡슐150mg"]),
        tokens: [("액", 0.55), ("사딘", 0.9), ("캡", 0.19), ("슐150mg", 0.8)]
            .iter()
            .map(|(t, p)| (t.to_string(), *p))
            .collect(),
    };
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr {
        reading: first,
        larger: Some(larger),
        rereads: RefCell::new(0),
    };
    let kinds = RefCell::new(Vec::new());
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        Some(&|kind: &str, _count: Option<usize>| {
            kinds.borrow_mut().push(kind.to_string());
        }),
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    let found = &result.drugs[0];
    assert_eq!(
        (
            found.name.clone(),
            found.suggestions.clone(),
            found.not_found
        ),
        (
            Some("역사던캡슐150mg".to_string()),
            vec![axadin.to_string()],
            false
        )
    );
    assert_eq!(
        lookup
            .asked
            .borrow()
            .last()
            .cloned()
            .expect("조회가 있어야 한다"),
        ["액사딘캡슐", "액사딘"]
    );
    assert_eq!(
        kinds.borrow().clone(),
        ["prepare", "read", "lines", "match", "reread", "finish"]
    );
    // 다시 읽어도 없으면 처음 결과를 그대로.
    let catalog = FakeCatalog::default();
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr {
        reading: make_reading(&["역사던캡슐150mg", "1캡슐씩2회7일분"]),
        larger: Some(make_reading(&["전혀다른시럽"])),
        rereads: RefCell::new(0),
    };
    let mut lookup = FakeLookup::plain(&catalog);
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    assert!(result.drugs[0].not_found && result.drugs[0].suggestions.is_empty());
}

#[test]
fn one_blurry_letter_becomes_blank() {
    // '푸링정'을 처음엔 '부팅정', 크게 읽으면 '푸밍정'('밍'이 흐림) → '푸○정'인 약이 하나뿐이면 제안.
    fn pair(first: &str, again: &str, low: &str) -> FakeOcr {
        let mk = |name: &str| OcrReading {
            lines: lines(&["약품명".to_string(), name.to_string()]),
            tokens: format!("약품명\n{name}")
                .chars()
                .map(|c| (c.to_string(), if low.contains(c) { 0.2 } else { 0.99 }))
                .collect(),
        };
        FakeOcr {
            reading: mk(first),
            larger: Some(mk(again)),
            rereads: RefCell::new(0),
        }
    }
    let added = ["푸링정(예시성분)", "푸링세미정", "푸로작정"];
    let catalog = FakeCatalog::default();
    let mut lookup = FakeLookup::plain(&catalog);
    lookup.add_on_near.insert(
        "푸".to_string(),
        added.iter().map(|s| s.to_string()).collect(),
    );
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = pair("부팅정", "푸밍정", "부밍");
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    let found = &result.drugs[0];
    assert_eq!(found.suggestions, ["푸링정(예시성분)"]);
    assert!(!found.verified);
    let with_near = lookup.nears.borrow();
    let near = with_near
        .iter()
        .flatten()
        .find_map(|n| n.get("푸"))
        .expect("빈칸 조회가 있어야 한다");
    match near {
        NearQuery::Blanks(queries) => assert_eq!(
            queries.iter().map(|q| q.pattern()).collect::<Vec<_>>(),
            ["푸.정"]
        ),
        NearQuery::Names(_) => panic!("빈칸 모양이어야 한다"),
    }
    // 맞는 약이 4개 이상이면 어느 약인지 알 수 없어 제안하지 않는다.
    let catalog = FakeCatalog::default();
    let mut lookup = FakeLookup::plain(&catalog);
    lookup.add_on_near.insert(
        "푸".to_string(),
        ["푸가정", "푸나정", "푸다정", "푸라정"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    );
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = pair("부팅정", "푸밍정", "부밍");
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    assert_eq!(result.drugs[0].suggestions, Vec::<String>::new());
}

#[test]
fn dispense_date_prefers_receipt() {
    let text = lines(&[
        "김예시 님",
        "조제일 2020.02.07 · 조제약사 예시",
        "약제비 계산서·영수증",
        "조 제 일 자 | 2020.02.13",
    ]);
    assert_eq!(
        find_dispense_date(&make_reading(&text)),
        Some("20200213".to_string())
    );
    // 영수증이 없으면 봉투의 날짜, 없는 날짜·날짜가 없으면 None.
    assert_eq!(
        find_dispense_date(&make_reading(&text[..2])),
        Some("20200207".to_string())
    );
    assert_eq!(
        find_dispense_date(&make_reading(&["조제일자: 2020.13.40"])),
        None
    );
    assert_eq!(find_dispense_date(&make_reading(&["약품명"])), None);
}

#[test]
fn edited_name_verified_suggested_or_not_found() {
    // 직접 고친 이름: 똑같은 약이 있으면 확인됨 (공공 API는 부르지 않음).
    let catalog = FakeCatalog {
        similar: HashMap::from([("가나정".to_string(), vec!["가나정".to_string()])]),
        products: RefCell::new(Vec::new()),
        no_letters: false,
    };
    let mut lookup = FakeLookup::plain(&catalog);
    let checked = check_edited_name(&catalog, " 가나정 ", Some(&mut lookup));
    assert_eq!(
        (
            checked.name.clone(),
            checked.verified,
            checked.suggestions.clone(),
            checked.not_found
        ),
        ("가나정".to_string(), true, vec![], false)
    );
    assert!(lookup.asked.borrow().is_empty());

    // 없으면 공공 API에서 찾아 넣고, 이름이 그대로 들어간 약(3개 이하)을 제안. 단위도 함께.
    let catalog = FakeCatalog::default();
    let mut lookup = FakeLookup::plain(&catalog);
    lookup
        .add_on
        .insert("세브론".to_string(), vec!["세브론캡슐".to_string()]);
    let checked = check_edited_name(&catalog, "세브론 (진해거담제)", Some(&mut lookup));
    assert_eq!(lookup.asked.borrow().clone(), [["세브론"]]);
    assert_eq!(
        (
            checked.verified,
            checked.suggestions.clone(),
            checked.suggestion_units.clone(),
            checked.not_found
        ),
        (
            false,
            vec!["세브론캡슐".to_string()],
            HashMap::from([("세브론캡슐".to_string(), "캡슐".to_string())]),
            false
        )
    );

    // 그래도 없으면 앞·뒤 한 글자를 뺀 검색어로 한 번 더, 아무것도 없으면 '현재 허가 목록에 없는 약'.
    let catalog = FakeCatalog::default();
    let mut lookup = FakeLookup::plain(&catalog);
    let checked = check_edited_name(&catalog, "알비스정", Some(&mut lookup));
    assert_eq!(
        lookup.asked.borrow().clone(),
        vec![vec!["알비스정"], vec!["비스정", "알비스"]]
    );
    assert_eq!(
        (
            checked.verified,
            checked.suggestions.clone(),
            checked.not_found
        ),
        (false, vec![], true)
    );
}

#[test]
fn timed_out_lookup_is_not_called_unlisted() {
    // 시간이 모자라면 '없는 약'이라고 하지 않고 '확인하지 못했어요'.
    let catalog = albis_catalog();
    let mut lookup = FakeLookup::permit(&catalog, &["알비스정"], Vec::new());
    assert!(
        analyze_envelope(
            &FakeOcr::new(albis_reading()),
            &InMemoryOcrJobsRepository::new(),
            &catalog,
            &PNG,
            Some(&mut lookup),
            None,
            None,
            None,
        )
        .expect("테스트용 분석은 성공")
        .drugs[0]
            .not_found
    );
    lookup
        .report
        .as_mut()
        .expect("보고가 있어야 한다")
        .timed_out = true;
    let found = &analyze_envelope(
        &FakeOcr::new(albis_reading()),
        &InMemoryOcrJobsRepository::new(),
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공")
    .drugs[0];
    assert!(found.lookup_failed && !found.not_found);
}

#[test]
fn stream_sends_steps_then_result() {
    // 사진 준비 → 글자 읽기 → 읽은 줄 수 → 약 데이터 찾기 → 정리 → 결과.
    let text: Vec<String> = (0..11).map(|i| format!("줄{i}")).collect();
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(make_reading(&text));
    let catalog = FakeCatalog::default();
    let mut events = Vec::new();
    let result = analyze_envelope_stream(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        None::<&mut FakeLookup<'_>>,
        None,
        &mut |event| events.push((event.event_type.clone(), event.step.clone(), event.count)),
    )
    .expect("테스트용 분석은 성공");
    assert_eq!(
        events,
        [
            ("step".to_string(), Some("prepare".to_string()), None),
            ("step".to_string(), Some("read".to_string()), None),
            ("lines".to_string(), None, Some(11)),
            ("step".to_string(), Some("match".to_string()), None),
            ("step".to_string(), Some("finish".to_string()), None),
            ("done".to_string(), None, None),
        ]
    );
    // 중간 줄에는 읽은 글자 내용이 없다 (개인정보).
    assert_eq!(result.lines.len(), 11);
}

#[test]
fn stream_error_is_last_line() {
    let jobs = InMemoryOcrJobsRepository::new();
    let catalog = FakeCatalog::default();
    let mut events = Vec::new();
    let result = analyze_envelope_stream(
        &FailOcr,
        &jobs,
        &catalog,
        &PNG,
        None::<&mut FakeLookup<'_>>,
        None,
        &mut |event| {
            events.push((
                event.event_type.clone(),
                event.step.clone(),
                event.error.as_ref().map(|e| e.code.clone()),
            ))
        },
    );
    assert!(result.is_err());
    assert_eq!(
        events,
        [
            ("step".to_string(), Some("prepare".to_string()), None),
            (
                "error".to_string(),
                None,
                Some("OCR_UNAVAILABLE".to_string())
            ),
        ]
    );
}

const NEBI: &str = "알비스톨정5밀리그램(네비보롤염산염)";

fn albis_catalog() -> FakeCatalog {
    FakeCatalog {
        similar: HashMap::from([("알비스정".to_string(), vec![NEBI.to_string()])]),
        products: RefCell::new(vec![NEBI.to_string()]),
        no_letters: false,
    }
}

fn albis_reading() -> OcrReading {
    // 글자마다 점수 0.99 (Python `_reading`과 같음).
    let text = ["알비스정", "1정씩3회3일분"];
    OcrReading {
        lines: lines(&text),
        tokens: text
            .join("\n")
            .chars()
            .map(|c| (c.to_string(), 0.99))
            .collect(),
    }
}

#[test]
fn cancelled_permit_is_told_and_no_other_drug_suggested() {
    let catalog = albis_catalog();
    let mut lookup = FakeLookup::permit(
        &catalog,
        &["알비스정"],
        vec![
            CancelledPermit {
                product_name: "리알비스정".to_string(),
                state: "유효기간만료".to_string(),
                date: Some("20240805".to_string()),
            },
            CancelledPermit {
                product_name: "알비스정".to_string(),
                state: "취하".to_string(),
                date: Some("20240207".to_string()),
            },
        ],
    );
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(albis_reading());
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    let found = &result.drugs[0];
    assert_eq!(
        (
            found.name.clone(),
            found.cancelled.clone(),
            found.cancelled_date.clone()
        ),
        (
            Some("알비스정".to_string()),
            Some("취하".to_string()),
            Some("20240207".to_string())
        )
    );
    assert_eq!(
        (
            found.verified,
            found.suggestions.clone(),
            found.not_found,
            found.lookup_failed
        ),
        (false, vec![], false, false)
    );
    // 앞·뒤 글자를 뺀 검색어로 또 찾지도, 사진을 크게 다시 읽지도 않는다.
    assert_eq!(lookup.asked.borrow().clone(), [["알비스정"]]);
    assert_eq!(*ocr.rereads.borrow(), 0);
    let checked = check_edited_name(
        &FakeCatalog::with_products(&[NEBI]),
        "알비스정",
        Some(&mut FakeLookup::permit(
            &FakeCatalog::default(),
            &["알비스정"],
            vec![CancelledPermit {
                product_name: "알비스정".to_string(),
                state: "취하".to_string(),
                date: Some("20240207".to_string()),
            }],
        )),
    );
    assert_eq!(
        (
            checked.cancelled.clone(),
            checked.cancelled_date.clone(),
            checked.suggestions.clone(),
            checked.not_found
        ),
        (
            Some("취하".to_string()),
            Some("20240207".to_string()),
            vec![],
            false
        )
    );
}

#[test]
fn same_name_with_living_permit_stays_verified() {
    let catalog = FakeCatalog {
        similar: HashMap::from([("알비스정".to_string(), vec!["알비스정".to_string()])]),
        products: RefCell::new(Vec::new()),
        no_letters: false,
    };
    let mut lookup = FakeLookup::permit(
        &catalog,
        &["알비스정"],
        vec![CancelledPermit {
            product_name: "알비스정".to_string(),
            state: "취하".to_string(),
            date: None,
        }],
    );
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(albis_reading());
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    assert!(result.drugs[0].verified && result.drugs[0].cancelled.is_none());
}

#[test]
fn lookup_failure_is_not_called_missing() {
    // 허가정보가 답했는데 없으면 '없는 약', 답하지 않았으면 '확인하지 못했어요'.
    let catalog = albis_catalog();
    let mut answered = FakeLookup::permit(&catalog, &["알비스정"], Vec::new());
    let jobs = InMemoryOcrJobsRepository::new();
    let found = &analyze_envelope(
        &FakeOcr::new(albis_reading()),
        &jobs,
        &catalog,
        &PNG,
        Some(&mut answered),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공")
    .drugs[0];
    assert_eq!(
        (
            found.not_found,
            found.lookup_failed,
            found.suggestions.clone()
        ),
        (true, false, vec![])
    );

    let catalog = albis_catalog();
    let mut silent = FakeLookup::permit(&catalog, &[], Vec::new());
    let jobs = InMemoryOcrJobsRepository::new();
    let found = &analyze_envelope(
        &FakeOcr::new(albis_reading()),
        &jobs,
        &catalog,
        &PNG,
        Some(&mut silent),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공")
    .drugs[0];
    assert_eq!((found.not_found, found.lookup_failed), (false, true));

    // 허가정보가 답하지 않은 조회 함수로 고친 이름을 찾으면 '확인하지 못했어요'.
    let catalog = FakeCatalog::default();
    let mut silent = FakeLookup::permit(&catalog, &[], Vec::new());
    let checked = check_edited_name(&catalog, "알비스정", Some(&mut silent));
    assert_eq!((checked.not_found, checked.lookup_failed), (false, true));
}

#[test]
fn inserted_letters_mean_other_drug() {
    assert!(has_inserted_letters("알비스정", NEBI));
    assert!(has_inserted_letters("가다정", "가나다정"));
    for (read, product) in [
        (
            "역사던캡슐150mg",
            "액사딘캡슐150㎎(니자티딘)(수출명:비액사딘캡슐150밀리그람)",
        ),
        ("뮤테란칼셀200mg", "뮤테란캡슐200밀리그램"),
        ("알비스정", "알비스정150밀리그램"),
        ("디아제팜정", "삼진디아제팜정2밀리그람"),
        ("세브론랩솔", "세브론캡슐(아세틸시스테인)"),
        ("액손SR정", "엑손SR정"),
    ] {
        assert!(
            !has_inserted_letters(read, product),
            "{read} → {product}는 다른 약이 아니다"
        );
    }
}

#[test]
fn retry_uses_whole_name_with_unclear_letters() {
    // '모'를 '오'로 틀리게(점수 높음), '톤'은 흐리게 읽음 → 이름 전체에서 앞 글자를 빼 '티리톤정'으로 찾는다.
    let tokens: Vec<(String, f32)> = [
        ("약품명\n오티리", 0.9),
        ("톤", 0.4),
        ("정\n1정씩3회3일분", 0.99),
    ]
    .iter()
    .map(|(t, p)| (t.to_string(), *p))
    .collect();
    let reading = OcrReading {
        lines: lines(&["약품명", "오티리톤정", "1정씩3회3일분"]),
        tokens,
    };
    let catalog = FakeCatalog::default();
    let mut lookup = FakeLookup::plain(&catalog);
    // '티리톤정'으로 물을 때 '모티리톤정'을 넣었다고 본다.
    lookup
        .add_on
        .insert("티리톤정".to_string(), vec!["모티리톤정".to_string()]);
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(reading);
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    assert_eq!(
        lookup.asked.borrow().clone(),
        vec![vec!["오티리"], vec!["티리톤정", "오티리톤"]]
    );
    let found = &result.drugs[0];
    assert!(found.unclear && !found.verified);
    assert_eq!(found.read_text.as_deref(), Some("오티리?정"));
    assert_eq!(found.suggestions, ["모티리톤정"]);
    // 제안이 있으면 크게 다시 읽지 않는다.
    assert_eq!(*ocr.rereads.borrow(), 0);
}

#[test]
fn clear_front_letters_are_used_too() {
    // 가장 긴 '시스로마이신정'뿐 아니라 또렷한 앞글자 '동광'으로도 찾고, 앞글자가 다른 약은 제안하지 않는다.
    let reading = OcrReading {
        lines: lines(&["약품명", "동광복시스로마이신정", "1정씩3회1일분"]),
        tokens: [
            ("약품명\n동광", 0.95),
            ("복", 0.4),
            ("시스로마이신정\n1정씩3회1일분", 0.99),
        ]
        .iter()
        .map(|(t, p)| (t.to_string(), *p))
        .collect(),
    };
    let found_products = [
        "제이알록시스로마이신정(록시트로마이신)",
        "동광클래리트로마이신정",
        "동광록시트로마이신정",
    ];
    let catalog = FakeCatalog {
        similar: HashMap::new(),
        products: RefCell::new(found_products.iter().map(|s| s.to_string()).collect()),
        // 사진 쪽 Python 더블은 자모 검색을 빈 목록으로 둔다.
        no_letters: true,
    };
    let mut lookup = FakeLookup::plain(&catalog);
    let jobs = InMemoryOcrJobsRepository::new();
    let ocr = FakeOcr::new(reading);
    let result = analyze_envelope(
        &ocr,
        &jobs,
        &catalog,
        &PNG,
        Some(&mut lookup),
        None,
        None,
        None,
    )
    .expect("테스트용 분석은 성공");
    let asked = lookup.asked.borrow().clone();
    assert_eq!(asked[0], ["시스로마이신정", "동광"]);
    let near = lookup.nears.borrow()[0]
        .as_ref()
        .expect("앞글자 조회가 있어야 한다")
        .clone();
    assert!(near.contains_key("동광"));
    let found = &result.drugs[0];
    assert!(found.unclear && !found.verified);
    assert_eq!(found.suggestions, ["동광록시트로마이신정"]);
    assert!(front_part(&make_reading(&["라니스정"]), "라니스정").is_none());
}

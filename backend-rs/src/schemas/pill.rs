//! 알약 사진으로 약 찾기 (식약처 의약품 낱알식별 정보 + Qwen2.5-VL) 요청·응답 모델.
//! Python `schemas/pill.py`의 Rust 대응이다.

use serde::{Deserialize, Serialize};

use super::common::default_disclaimer;

/// 낱알식별 정보 한 건 (식약처 `MdcinGrnIdntfcInfoService03` 응답 그대로의 값).
/// 품목일련번호(`ITEM_SEQ`)로 겹치지 않게 저장한다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PillIdentity {
    pub item_seq: String,
    pub item_name: String,
    #[serde(default)]
    pub entp_name: String,
    /// 앞면 각인 (`PRINT_FRONT`).
    #[serde(default)]
    pub print_front: String,
    /// 뒷면 각인 (`PRINT_BACK`).
    #[serde(default)]
    pub print_back: String,
    /// 모양 (`DRUG_SHAPE`, 예: 원형·타원형·장방형).
    #[serde(default)]
    pub drug_shape: String,
    /// 색 (`COLOR_CLASS1`, 예: 하양·노랑).
    #[serde(default)]
    pub color_front: String,
    /// 뒷면 색 (`COLOR_CLASS2`, 앞뒤 색이 다른 캡슐 등).
    #[serde(default)]
    pub color_back: String,
    /// 앞면 분할선 (`LINE_FRONT`).
    #[serde(default)]
    pub line_front: String,
    /// 뒷면 분할선 (`LINE_BACK`).
    #[serde(default)]
    pub line_back: String,
    /// 제형 (`FORM_CODE_NAME`, 예: 필름코팅정·경질캡슐).
    #[serde(default)]
    pub form_name: String,
    /// 생김새 설명 (`CHART`).
    #[serde(default)]
    pub chart: String,
    /// 식약처 알약 사진 (`ITEM_IMAGE`).
    #[serde(default)]
    pub image_url: String,
    /// 전문/일반의약품.
    #[serde(default)]
    pub etc_otc: String,
    /// 약효 분류.
    #[serde(default)]
    pub class_name: String,
    /// 식약처 변경일 (`CHANGE_DATE`).
    #[serde(default)]
    pub change_date: String,
}

impl PillIdentity {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다 (길이·선택지 규칙 없음).
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 사진 한 장에서 읽은 생김새 (Qwen2.5-VL). 못 읽은 값은 빈 글.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PillLook {
    /// 각인 글자.
    #[serde(default)]
    pub imprint: String,
    /// 모양 (식약처 `DRUG_SHAPE`와 같은 이름).
    #[serde(default)]
    pub shape: String,
    /// 색 (식약처 `COLOR_CLASS1`과 같은 이름).
    #[serde(default)]
    pub color: String,
    /// 분할선: '없음'·'-'(한 줄)·'+'(십자).
    #[serde(default)]
    pub line: String,
    /// 제형: '정제'·'경질캡슐'·'연질캡슐'.
    #[serde(default)]
    pub form: String,
}

impl PillLook {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다 (길이·선택지 규칙 없음).
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 일치도 순서로 보여 줄 약 후보.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PillCandidate {
    pub item_seq: String,
    pub item_name: String,
    #[serde(default)]
    pub entp_name: String,
    #[serde(default)]
    pub image_url: String,
    #[serde(default)]
    pub chart: String,
    #[serde(default)]
    pub print_front: String,
    #[serde(default)]
    pub print_back: String,
    #[serde(default)]
    pub drug_shape: String,
    #[serde(default)]
    pub color_front: String,
    #[serde(default)]
    pub color_back: String,
    #[serde(default)]
    pub form_name: String,
    /// 일치도 0~100.
    pub score: i64,
    /// 맞은 칸 이름 (각인·모양·색·분할선·제형).
    #[serde(default)]
    pub matched: Vec<String>,
    /// 다른 칸 이름.
    #[serde(default)]
    pub different: Vec<String>,
}

impl PillCandidate {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다 (`score` 범위는 Python도 검사하지 않음).
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 알약 사진 판별 응답.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PillIdentifyResponse {
    #[serde(default = "default_disclaimer")]
    pub disclaimer: String,
    /// 앞면 사진에서 읽은 것.
    pub front: PillLook,
    /// 뒷면 사진에서 읽은 것 (뒷면을 올렸을 때만).
    #[serde(default)]
    pub back: Option<PillLook>,
    #[serde(default)]
    pub candidates: Vec<PillCandidate>,
    /// 각인을 못 읽어 모양·색으로만 찾았는지 (후보가 많고 정확도가 낮다).
    #[serde(default)]
    pub no_imprint: bool,
    /// 낱알식별 데이터를 뒤에서 다시 받고 있는지 (일치도가 낮고 마지막으로 받은 지 7일이 지남).
    #[serde(default)]
    pub refreshing: bool,
    /// 낱알식별 데이터가 아직 하나도 없는지 (처음 받는 중).
    #[serde(default)]
    pub empty_data: bool,
}

impl PillIdentifyResponse {
    /// 손 검사 자리. 고정 형식이라 항상 통과한다.
    pub fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

//! F01 개인 복약 정보. Python `services/medications.py`의 대응이다.
//!
//! 저장소는 합치기 열거형(`Medications`)과 약 카탈로그(`DrugCatalog`)만 받아
//! DB 종류를 모른다. 가져오기 11컬럼 순서·해시·금액이 아닌 중복 제거 규칙은
//! Python과 한 글자까지 같다.

use std::collections::{HashMap, HashSet};

use chrono::{NaiveDate, Utc};

use crate::{
    errors::AppError,
    schemas::{
        common::normalize_nfkc_basic,
        medications::{
            Medication, MedicationCreate, MedicationDateDeleteResponse, MedicationDeleteResponse,
            MedicationImportPdfRow, MedicationImportResponse, MedicationImportRow,
            MedicationListResponse, MedicationResponse,
        },
    },
    services::{mock_clients::DrugCatalog, repos::Medications},
};

/// 11컬럼 순서 (고정). 공백 정리해 합친다.
const HASH_FIELDS: [&str; 11] = [
    "dispense_date",
    "prescriber",
    "dispenser",
    "product_name",
    "efficacy_class",
    "ingredient_text",
    "item_code",
    "unit",
    "dose_once",
    "doses_daily",
    "days_total",
];

/// 처방·조제 합치기 묶음 (합친 값, 출처들, 묶인 행 수).
type PdfGroup = (HashMap<String, String>, Vec<String>, i64);

/// id 발급→저장을 한 번에 묶는다 (메모리 저장소용. 실DB는 시퀀스·제약이 담당).
/// Python `_add_lock`과 같은 범위다.
static ADD_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 기관·출처를 뺀 약 식별값 (날짜·약품·성분·용량·일수).
const DOSE_IDENTITY_FIELDS: [&str; 6] = [
    "dispense_date",
    "product_name",
    "ingredient_text",
    "dose_once",
    "doses_daily",
    "days_total",
];

/// 칸 하나를 공백 정리 + 한글 자모 합성(NFC)한다 (해시·정체성 비교의 공통 기준).
pub(crate) fn norm_cell(value: &str) -> String {
    nfc_hangul(&value.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// 한글 낱자모(L·V·T 순서)만 합성하는 작은 NFC. 자모 분리형(NFD)으로 보내도
/// 같은 행으로 본다. 한글 외 문자(라틴 결합 문자 등)는 그대로 둔다.
fn pop_lv_syllable(out: &mut String) -> Option<u32> {
    const SBASE: u32 = 0xAC00;
    let c = out.pop()?;
    let code = c as u32;
    if (SBASE..SBASE + 11172).contains(&code) && (code - SBASE).is_multiple_of(28) {
        Some(code)
    } else {
        out.push(c);
        None
    }
}

fn nfc_hangul(text: &str) -> String {
    const SBASE: u32 = 0xAC00;
    const LBASE: u32 = 0x1100;
    const VBASE: u32 = 0x1161;
    const TBASE: u32 = 0x11A7;
    let mut out = String::with_capacity(text.len());
    let mut pending_l: Option<u32> = None;
    let mut pending_lv: Option<u32> = None;
    let flush = |out: &mut String, l: &mut Option<u32>, lv: &mut Option<u32>| {
        if let Some(syll) = lv.take() {
            out.push(char::from_u32(syll).unwrap_or('\u{FFFD}'));
        } else if let Some(lc) = l.take() {
            out.push(char::from_u32(LBASE + lc).unwrap_or('\u{FFFD}'));
        }
    };
    for ch in text.chars() {
        let code = ch as u32;
        if (LBASE..LBASE + 19).contains(&code) {
            flush(&mut out, &mut pending_l, &mut pending_lv);
            pending_l = Some(code - LBASE);
        } else if (VBASE..VBASE + 21).contains(&code) {
            if let Some(l) = pending_l.take() {
                pending_lv = Some(SBASE + l * 588 + (code - VBASE) * 28);
            } else {
                flush(&mut out, &mut pending_l, &mut pending_lv);
                out.push(ch);
            }
        } else if (TBASE + 1..TBASE + 28).contains(&code) {
            if let Some(syll) = pending_lv.take() {
                out.push(char::from_u32(syll + (code - TBASE)).unwrap_or('\u{FFFD}'));
            } else if pending_l.is_none() {
                if let Some(lv) = pop_lv_syllable(&mut out) {
                    // 완성형 LV 음절 뒤 종성 자모도 합성한다 (NFC와 동일).
                    out.push(char::from_u32(lv + (code - TBASE)).unwrap_or('\u{FFFD}'));
                } else {
                    out.push(ch);
                }
            } else {
                flush(&mut out, &mut pending_l, &mut pending_lv);
                out.push(ch);
            }
        } else {
            flush(&mut out, &mut pending_l, &mut pending_lv);
            out.push(ch);
        }
    }
    flush(&mut out, &mut pending_l, &mut pending_lv);
    out
}

/// SHA-256 한 번 (표준 상수·표준 패딩). `sha2` 없이 손으로 계산한다.
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (msg.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

/// 한 행 11컬럼을 하나의 문자열로 합쳐 해시한다 (중복 감지용).
fn row_hash(values: &HashMap<String, String>) -> String {
    let joined = HASH_FIELDS
        .iter()
        .map(|f| norm_cell(values.get(*f).map(String::as_str).unwrap_or("")))
        .collect::<Vec<_>>()
        .join("|");
    sha256_hex(joined.as_bytes())
}

/// 같은 복약인지 가리는 값 (날짜·약품·성분·용량·일수).
fn dose_identity(values: &HashMap<String, String>) -> Vec<String> {
    DOSE_IDENTITY_FIELDS
        .iter()
        .map(|f| norm_cell(values.get(*f).map(String::as_str).unwrap_or("")))
        .collect()
}

/// 엑셀 수식 삽입(CSV 인젝션) 방지. `=,+,-,@`로 시작하면 `'`를 붙여 텍스트로 만든다.
fn neutralize_formula(value: &str) -> String {
    if value
        .trim_start()
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '=' | '+' | '-' | '@'))
    {
        format!("'{value}")
    } else {
        value.to_string()
    }
}

/// PDF 약품명에서 규격 괄호를 뗀 기본 이름.
fn base_product_name(product_name: &str) -> String {
    let base = product_name.split('(').next().unwrap_or("").trim();
    if base.is_empty() {
        product_name.to_string()
    } else {
        base.to_string()
    }
}

/// 글자를 n자까지만 둔다 (Python `[:n]`과 같다).
fn trunc_chars(value: &str, n: usize) -> String {
    value.chars().take(n).collect()
}

/// 오늘 먹는 약인지. 조제일자가 없으면(직접 등록) 먹는 중으로 보고,
/// 있으면 조제일부터 복용일수 동안만. 복용일수가 없으면 조제일 하루.
fn is_current(med: &Medication, today: NaiveDate) -> bool {
    if med.dispense_date.trim().is_empty() {
        return true;
    }
    let digits: String = med
        .dispense_date
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let start = match NaiveDate::parse_from_str(digits.get(..8).unwrap_or(""), "%Y%m%d") {
        Ok(day) => day,
        Err(_) => return false,
    };
    let raw: String = med
        .days_total
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let days = raw.parse::<i64>().unwrap_or(1).max(1);
    start <= today && today < start + chrono::Duration::days(days)
}

/// 저장된 복약을 그대로 돌려준다.
pub async fn list_medications(
    repo: &Medications,
    user_id: &str,
) -> Result<MedicationListResponse, AppError> {
    Ok(MedicationListResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        user_id: user_id.to_string(),
        items: repo.list(user_id).await?,
    })
}

/// 오늘 먹는 약만: 조제일부터 복용일수 동안, 조제일자 없는 직접 등록은 늘 (복용 요약과 같은 기준).
pub async fn list_current_medications(
    repo: &Medications,
    user_id: &str,
) -> Result<MedicationListResponse, AppError> {
    let today = chrono::Local::now().date_naive();
    Ok(MedicationListResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        user_id: user_id.to_string(),
        items: repo
            .list(user_id)
            .await?
            .into_iter()
            .filter(|m| is_current(m, today))
            .collect(),
    })
}

/// 내 약이 아니면 404 (남의 약 id를 찍어도 없는 것으로 나온다).
async fn own_or_404(
    repo: &Medications,
    user_id: &str,
    med_id: i64,
) -> Result<Medication, AppError> {
    match repo.get(user_id, med_id).await? {
        Some(med) => Ok(med),
        None => Err(AppError::not_found_msg(format!(
            "약을 찾을 수 없습니다: {med_id}"
        ))),
    }
}

/// 이름을 직접 쓰면 카탈로그를 거치지 않고 그대로 저장한다 (상호작용 체크는 drug_id 있는 것만).
/// 표시용 이름의 수식은 무력화한다 (가져오기와 같은 규칙).
pub async fn add_medication(
    repo: &Medications,
    catalog: &DrugCatalog,
    user_id: &str,
    data: &MedicationCreate,
) -> Result<MedicationResponse, AppError> {
    let name = normalize_nfkc_basic(&data.product_name);
    let (drug_id, drug_name, product_name) = match data.drug_id {
        None => {
            let neutral = neutralize_formula(&name);
            (None, neutral.clone(), neutral)
        }
        Some(id) => match catalog
            .get_drug(id)
            .await
            .map_err(|_| AppError::internal())?
        {
            None => {
                return Err(AppError::not_found_msg(format!(
                    "약을 찾을 수 없습니다: {id}"
                )));
            }
            Some(drug) => (Some(drug.id), drug.product_name, String::new()),
        },
    };
    // 카탈로그 조회는 잠금 밖, id 발급→저장은 한 번에 묶는다 (Python과 같다).
    let _guard = ADD_LOCK.lock().await;
    let med = Medication {
        id: repo.next_id().await?,
        user_id: user_id.to_string(),
        drug_id,
        origin: String::new(),
        drug_name,
        product_name,
        time_slots: data.time_slots.clone(),
        memo: data.memo.clone(),
        dispense_date: data.dispense_date.clone(),
        days_total: data.days_total.clone(),
        prescriber: String::new(),
        dispenser: String::new(),
        efficacy_class: String::new(),
        ingredient_text: String::new(),
        item_code: String::new(),
        unit: String::new(),
        dose_once: String::new(),
        doses_daily: String::new(),
        row_hash: None,
        created_at: Utc::now(),
    };
    Ok(MedicationResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        item: repo.add(med).await?,
    })
}

/// 약 한 건을 고친다. 이름 규칙은 등록과 같다 (직접 입력은 그대로, 카탈로그는 DB 이름).
pub async fn update_medication(
    repo: &Medications,
    catalog: &DrugCatalog,
    user_id: &str,
    med_id: i64,
    data: &MedicationCreate,
) -> Result<MedicationResponse, AppError> {
    let _guard = ADD_LOCK.lock().await;
    let old = own_or_404(repo, user_id, med_id).await?;
    let name = normalize_nfkc_basic(&data.product_name);
    let (drug_id, drug_name, product_name) = match data.drug_id {
        None => {
            let neutral = neutralize_formula(&name);
            (None, neutral.clone(), neutral)
        }
        Some(id) => match catalog
            .get_drug(id)
            .await
            .map_err(|_| AppError::internal())?
        {
            None => {
                return Err(AppError::not_found_msg(format!(
                    "약을 찾을 수 없습니다: {id}"
                )));
            }
            Some(drug) => (Some(drug.id), drug.product_name, String::new()),
        },
    };
    let new = Medication {
        drug_id,
        drug_name,
        product_name,
        time_slots: data.time_slots.clone(),
        memo: data.memo.clone(),
        dispense_date: data.dispense_date.clone(),
        days_total: data.days_total.clone(),
        ..old
    };
    Ok(MedicationResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        item: repo.update(new).await?,
    })
}

/// 약 한 건을 지운다.
pub async fn delete_medication(
    repo: &Medications,
    user_id: &str,
    med_id: i64,
) -> Result<MedicationDeleteResponse, AppError> {
    let _guard = ADD_LOCK.lock().await;
    own_or_404(repo, user_id, med_id).await?;
    repo.delete(user_id, med_id).await?;
    Ok(MedicationDeleteResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        deleted_id: med_id,
    })
}

/// YYYYMMDD 8자리 실제 날짜만 받는다 (일자 삭제용).
fn clean_day(day: &str) -> Result<String, AppError> {
    let digits: String = day.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 8 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::invalid_request(
            "날짜는 YYYYMMDD 8자리여야 합니다.",
        ));
    }
    let (y, m, d) = (
        digits[0..4].parse::<i32>().unwrap_or(0),
        digits[4..6].parse::<u32>().unwrap_or(0),
        digits[6..8].parse::<u32>().unwrap_or(0),
    );
    if NaiveDate::from_ymd_opt(y, m, d).is_none() {
        return Err(AppError::invalid_request("없는 날짜입니다."));
    }
    Ok(digits)
}

/// 그날 약·진찰·메모를 지운다. 남의 자료는 건드리지 않음.
pub async fn delete_by_date(
    meds_repo: &Medications,
    visits_repo: &crate::services::repos::CareVisits,
    memos_repo: &crate::services::repos::DateMemos,
    user_id: &str,
    day: &str,
) -> Result<MedicationDateDeleteResponse, AppError> {
    let date_key = clean_day(day)?;
    let _guard = ADD_LOCK.lock().await;
    let deleted_meds = meds_repo.delete_by_date(user_id, &date_key).await?;
    // 진료 합치기는 일자 삭제를 직접 노출하지 않으므로 목록에서 골라 지운다 (같은 결과).
    let mut deleted_visits = 0;
    for visit in visits_repo.list(user_id).await? {
        if visit.visit_date == date_key {
            visits_repo.delete(user_id, visit.id).await?;
            deleted_visits += 1;
        }
    }
    let deleted_memo = memos_repo.delete(user_id, &date_key).await?;
    Ok(MedicationDateDeleteResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        deleted_meds,
        deleted_visits,
        deleted_memo,
    })
}

/// 원본 제품명을 약 카탈로그와 맞춘다. 이름 정확히 → 규격 뗀 기본 이름 →
/// 이름 포함 → 성분 단독 순서. 못 찾으면 `None`.
async fn resolve_drug(
    catalog: &DrugCatalog,
    product_name: &str,
    ingredient_text: &str,
) -> Result<Option<(i64, String)>, AppError> {
    let mut candidates = catalog
        .search_drugs("human", product_name)
        .await
        .map_err(|_| AppError::internal())?;
    if let Some(found) = candidates.iter().find(|d| d.product_name == product_name) {
        return Ok(Some((found.id, found.product_name.clone())));
    }
    let base = base_product_name(product_name);
    if base != product_name {
        let base_hits = catalog
            .search_drugs("human", &base)
            .await
            .map_err(|_| AppError::internal())?;
        if let Some(found) = base_hits.iter().find(|d| d.product_name == base) {
            return Ok(Some((found.id, found.product_name.clone())));
        }
        for hit in base_hits {
            if !candidates.iter().any(|c| c.id == hit.id) {
                candidates.push(hit);
            }
        }
    }
    if let Some(found) = candidates
        .iter()
        .find(|d| product_name.contains(&d.product_name) || d.product_name.contains(product_name))
    {
        return Ok(Some((found.id, found.product_name.clone())));
    }
    if !ingredient_text.is_empty() {
        let all = catalog
            .search_drugs("human", "")
            .await
            .map_err(|_| AppError::internal())?;
        let by_ingredient: Vec<_> = all
            .into_iter()
            .filter(|d| {
                d.ingredients
                    .iter()
                    .any(|ing| ingredient_text.contains(ing) || ing.contains(ingredient_text))
            })
            .collect();
        if by_ingredient.len() == 1 {
            let only = &by_ingredient[0];
            return Ok(Some((only.id, only.product_name.clone())));
        }
    }
    Ok(None)
}

/// 11컬럼 값 목록을 저장한다. 같은 약(날짜·약품·용량·일수)은 한 번만, 빈 제품명은 건너뛴다.
async fn import_value_rows(
    repo: &Medications,
    catalog: &DrugCatalog,
    user_id: &str,
    values_list: Vec<HashMap<String, String>>,
    origins: Vec<String>,
) -> Result<(Vec<Medication>, Vec<i64>, Vec<String>), AppError> {
    let _guard = ADD_LOCK.lock().await;
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    let mut duplicates = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut seen_identities: HashSet<Vec<String>> = HashSet::new();
    let existing_rows = repo.list(user_id).await?;
    let existing: HashSet<String> = existing_rows
        .iter()
        .filter_map(|m| m.row_hash.clone())
        .collect();
    // 기관·출처가 달라도 같은 약이면 중복으로 본다 (엑셀→PDF 다시 올리기, 직접 등록 뒤 가져오기)
    let existing_identities: HashSet<Vec<String>> = existing_rows
        .iter()
        .map(|m| {
            let values: HashMap<String, String> = [
                ("dispense_date", m.dispense_date.clone()),
                ("product_name", m.product_name.clone()),
                ("ingredient_text", m.ingredient_text.clone()),
                ("dose_once", m.dose_once.clone()),
                ("doses_daily", m.doses_daily.clone()),
                ("days_total", m.days_total.clone()),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
            dose_identity(&values)
        })
        .collect();
    for (offset, (values, origin)) in values_list.into_iter().zip(origins).enumerate() {
        let index = offset as i64 + 1;
        let cell = |f: &str| {
            values
                .get(f)
                .map(String::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        };
        if cell("product_name").is_empty() {
            skipped.push(index);
            continue;
        }
        let digest = row_hash(&values);
        let identity = dose_identity(&values);
        if existing.contains(&digest)
            || seen.contains(&digest)
            || existing_identities.contains(&identity)
            || seen_identities.contains(&identity)
        {
            duplicates.push(trunc_chars(&neutralize_formula(&cell("product_name")), 200));
            continue;
        }
        seen.insert(digest.clone());
        seen_identities.insert(identity);
        let found = resolve_drug(catalog, &cell("product_name"), &cell("ingredient_text")).await?;
        // 원본 컬럼은 그대로 두고, 표시용 이름의 수식만 무력화한다
        let stored_name = trunc_chars(&cell("product_name"), 300);
        let display_name = trunc_chars(&neutralize_formula(&cell("product_name")), 300);
        items.push(
            repo.add(Medication {
                id: repo.next_id().await?,
                user_id: user_id.to_string(),
                drug_id: found.as_ref().map(|(id, _)| *id),
                origin,
                drug_name: found.map(|(_, name)| name).unwrap_or(display_name),
                time_slots: Vec::new(),
                memo: None,
                dispense_date: cell("dispense_date"),
                prescriber: cell("prescriber"),
                dispenser: cell("dispenser"),
                product_name: stored_name,
                efficacy_class: cell("efficacy_class"),
                ingredient_text: cell("ingredient_text"),
                item_code: cell("item_code"),
                unit: cell("unit"),
                dose_once: cell("dose_once"),
                doses_daily: cell("doses_daily"),
                days_total: cell("days_total"),
                row_hash: Some(digest),
                created_at: Utc::now(),
            })
            .await?,
        );
    }
    Ok((items, skipped, duplicates))
}

/// 편집된 행을 저장한다. 같은 해시는 한 번만, 빈 제품명은 건너뛴다.
pub async fn import_medications(
    repo: &Medications,
    catalog: &DrugCatalog,
    user_id: &str,
    rows: &[MedicationImportRow],
) -> Result<MedicationImportResponse, AppError> {
    if rows.is_empty() {
        return Err(AppError::invalid_request("저장할 행이 없습니다."));
    }
    let values_list: Vec<HashMap<String, String>> = rows
        .iter()
        .map(|row| {
            [
                ("dispense_date", row.dispense_date.clone()),
                ("prescriber", row.prescriber.clone()),
                ("dispenser", row.dispenser.clone()),
                ("product_name", row.product_name.clone()),
                ("efficacy_class", row.efficacy_class.clone()),
                ("ingredient_text", row.ingredient_text.clone()),
                ("item_code", row.item_code.clone()),
                ("unit", row.unit.clone()),
                ("dose_once", row.dose_once.clone()),
                ("doses_daily", row.doses_daily.clone()),
                ("days_total", row.days_total.clone()),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect()
        })
        .collect();
    let (items, skipped, duplicates) = import_value_rows(
        repo,
        catalog,
        user_id,
        values_list,
        vec![String::new(); rows.len()],
    )
    .await?;
    Ok(MedicationImportResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        items,
        skipped,
        duplicates,
    })
}

/// PDF 처방조제정보 행을 11컬럼 값으로 바꿔 저장한다. 약국 행은 조제기관에, 병원 행은 처방기관에 둔다.
pub async fn import_pdf_doses(
    repo: &Medications,
    catalog: &DrugCatalog,
    user_id: &str,
    rows: &[MedicationImportPdfRow],
) -> Result<(Vec<Medication>, Vec<i64>, Vec<String>), AppError> {
    let mut values_list: Vec<HashMap<String, String>> = Vec::new();
    let mut origins: Vec<String> = Vec::new();
    for row in rows {
        let mut values: HashMap<String, String> = HASH_FIELDS
            .iter()
            .map(|f| (f.to_string(), String::new()))
            .collect();
        values.insert(
            "dispense_date".to_string(),
            row.dispense_date.trim().to_string(),
        );
        values.insert(
            "product_name".to_string(),
            row.product_name.trim().to_string(),
        );
        values.insert(
            "ingredient_text".to_string(),
            row.ingredient_text.trim().to_string(),
        );
        values.insert("dose_once".to_string(), row.dose_once.trim().to_string());
        values.insert(
            "doses_daily".to_string(),
            row.doses_daily.trim().to_string(),
        );
        values.insert("days_total".to_string(), row.days_total.trim().to_string());
        let institution = row.institution.trim().to_string();
        // 약국에서 지은 약은 조제기관에, 병·의원에서 처방한 약은 처방기관에 둔다
        if institution.contains("약국") || row.origin.contains("조제") {
            values.insert("dispenser".to_string(), institution);
        } else {
            values.insert("prescriber".to_string(), institution);
        }
        values_list.push(values);
        origins.push(row.origin.trim().to_string());
    }
    if values_list.is_empty() {
        return Err(AppError::invalid_request("저장할 행이 없습니다."));
    }
    // 같은 약의 처방 행·조제 행은 하나로 합친다 (기관만 다르고 약·용량·일수가 같으면 같은 복약)
    let mut order: Vec<Vec<String>> = Vec::new();
    let mut groups: HashMap<Vec<String>, PdfGroup> = HashMap::new();
    for (values, origin) in values_list.into_iter().zip(origins) {
        let key = dose_identity(&values);
        if let Some((target, group_origins, count)) = groups.get_mut(&key) {
            if target
                .get("prescriber")
                .map(String::as_str)
                .unwrap_or("")
                .is_empty()
                && !values
                    .get("prescriber")
                    .map(String::as_str)
                    .unwrap_or("")
                    .is_empty()
            {
                target.insert(
                    "prescriber".to_string(),
                    values.get("prescriber").cloned().unwrap_or_default(),
                );
            }
            if target
                .get("dispenser")
                .map(String::as_str)
                .unwrap_or("")
                .is_empty()
                && !values
                    .get("dispenser")
                    .map(String::as_str)
                    .unwrap_or("")
                    .is_empty()
            {
                target.insert(
                    "dispenser".to_string(),
                    values.get("dispenser").cloned().unwrap_or_default(),
                );
            }
            if !origin.is_empty() && !group_origins.contains(&origin) {
                group_origins.push(origin);
            }
            *count += 1;
        } else {
            groups.insert(
                key.clone(),
                (
                    values,
                    if origin.is_empty() {
                        vec![]
                    } else {
                        vec![origin]
                    },
                    1,
                ),
            );
            order.push(key);
        }
    }
    let merged_values: Vec<HashMap<String, String>> =
        order.iter().map(|key| groups[key].0.clone()).collect();
    // 출처는 합쳐서 남긴다 (예: 외래·처방조제). DB 칸(String(20))을 넘지 않게 자른다
    let merged_origins: Vec<String> = order
        .iter()
        .map(|key| trunc_chars(&groups[key].1.join("·"), 20))
        .collect();
    let (items, skipped, mut duplicates) =
        import_value_rows(repo, catalog, user_id, merged_values, merged_origins).await?;
    // 합쳐져서 저장된 행은 결과에 밝혀 미리보기 행 수와 맞춘다 (이미 있던 약은 기존 중복 안내만 둔다)
    let saved: HashSet<String> = items.iter().filter_map(|m| m.row_hash.clone()).collect();
    for key in &order {
        if groups[key].2 > 1 && saved.contains(&row_hash(&groups[key].0)) {
            let name = groups[key]
                .0
                .get("product_name")
                .map(String::as_str)
                .unwrap_or("")
                .trim();
            duplicates.push(format!(
                "{} (처방·조제 합침)",
                trunc_chars(&neutralize_formula(name), 180)
            ));
        }
    }
    Ok((items, skipped, duplicates))
}

#[cfg(test)]
mod norm_tests {
    use super::norm_cell;

    /// 자모 분리 입력을 Python `unicodedata.normalize("NFC", ...)` 결과와 대조한다.
    /// 기대값은 실제 Python으로 뽑아 고정했다.
    #[test]
    fn 자모_합성이_파이썬과_같다() {
        let cases = [
            // 완성형 그대로
            ("타이레놀", "타이레놀"),
            // NFD 자모 분리형 → 완성형
            ("타이레놀", "타이레놀"),
            // 완성형 LV(U+AC00) + 종성 자모(U+11A8) → 합성
            ("\u{AC00}\u{11A8}", "각"),
            // 낱자모 L+V+T → 합성
            ("각", "각"),
            // 낱자모 L+V → 합성
            ("가", "가"),
            // 홑자모는 그대로
            ("ᄀ", "ᄀ"),
            // LV 뒤 L+T는 막혀서 그대로
            ("\u{AC00}\u{1100}\u{11A8}", "\u{AC00}\u{1100}\u{11A8}"),
            // 공백 정리 + 숫자·영문 그대로
            ("  해열  진통정 500mg ", "해열 진통정 500mg"),
            // 종성 있는 음절 뒤 종성 자모는 막혀서 그대로
            ("\u{AC01}\u{11A8}", "\u{AC01}\u{11A8}"),
            // 빈 입력
            ("   ", ""),
            ("500mg", "500mg"),
        ];
        for (input, want) in cases {
            assert_eq!(norm_cell(input), want, "입력 {input:?}");
        }
    }
}

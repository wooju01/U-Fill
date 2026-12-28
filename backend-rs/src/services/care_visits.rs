//! 진료(기본진료정보) 가져오기. Python `services/care_visits.py`의 대응이다.
//!
//! 저장소는 합치기 열거형(`CareVisits`)만 받아 DB 종류를 모른다.
//! 5컬럼 순서·해시·합치기 규칙은 Python과 한 글자까지 같다.

use std::collections::{HashMap, HashSet};

use chrono::Utc;

use crate::{
    errors::AppError,
    schemas::care_visits::{
        CareVisit, CareVisitCreate, CareVisitDeleteResponse, CareVisitImportResponse,
        CareVisitImportRow, CareVisitListResponse, CareVisitResponse,
    },
    services::{
        medications::{norm_cell, sha256_hex},
        repos::CareVisits,
    },
};

/// 해시 입력 순서 (고정). 진료일자·기관·상병코드·내원일수·본인부담액을 공백 정리해 합친다.
const HASH_FIELDS: [&str; 5] = [
    "visit_date",
    "institution",
    "disease_code",
    "visit_days",
    "self_cost",
];

/// 진료 식별값 (날짜·상병코드·상병명). 병원 청구 행과 약국 청구 행은 같은 진료로 본다.
const VISIT_IDENTITY_FIELDS: [&str; 3] = ["visit_date", "disease_code", "disease_name"];

/// 한 행 5컬럼을 하나의 문자열로 합쳐 해시한다 (중복 감지용).
fn visit_row_hash(values: &HashMap<String, String>) -> String {
    let joined = HASH_FIELDS
        .iter()
        .map(|f| norm_cell(values.get(*f).map(String::as_str).unwrap_or("")))
        .collect::<Vec<_>>()
        .join("|");
    sha256_hex(joined.as_bytes())
}

/// 같은 진료인지 가리는 값 (날짜·상병코드·상병명).
fn visit_identity(values: &HashMap<String, String>) -> Vec<String> {
    VISIT_IDENTITY_FIELDS
        .iter()
        .map(|f| norm_cell(values.get(*f).map(String::as_str).unwrap_or("")))
        .collect()
}

/// 저장 행을 해시용 값으로 바꾼다.
fn values_of(visit: &CareVisit) -> HashMap<String, String> {
    [
        ("visit_date", visit.visit_date.clone()),
        ("institution", visit.institution.clone()),
        ("disease_code", visit.disease_code.clone()),
        ("visit_days", visit.visit_days.clone()),
        ("self_cost", visit.self_cost.clone()),
        ("disease_name", visit.disease_name.clone()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

/// 입력 행을 해시용 값으로 바꾼다.
fn values_of_row(row: &CareVisitImportRow) -> HashMap<String, String> {
    [
        ("visit_date", row.visit_date.clone()),
        ("institution", row.institution.clone()),
        ("department", row.department.clone()),
        ("visit_type", row.visit_type.clone()),
        ("disease_code", row.disease_code.clone()),
        ("disease_name", row.disease_name.clone()),
        ("visit_days", row.visit_days.clone()),
        ("total_cost", row.total_cost.clone()),
        ("benefit_amount", row.benefit_amount.clone()),
        ("self_cost", row.self_cost.clone()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

/// 저장된 진찰 기록을 그대로 돌려준다.
pub async fn list_visits(
    repo: &CareVisits,
    user_id: &str,
) -> Result<CareVisitListResponse, AppError> {
    Ok(CareVisitListResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        user_id: user_id.to_string(),
        items: repo.list(user_id).await?,
    })
}

/// 진찰 1건을 직접 등록한다. 날짜·병원·상병이 다 있어야 한다.
pub async fn add_visit(
    repo: &CareVisits,
    user_id: &str,
    data: &CareVisitCreate,
) -> Result<CareVisitResponse, AppError> {
    if data.visit_date.trim().is_empty()
        || data.institution.trim().is_empty()
        || data.disease_name.trim().is_empty()
    {
        return Err(AppError::invalid_request(
            "날짜·병원·상병명을 모두 입력하세요.",
        ));
    }
    let mut visit = CareVisit {
        id: repo.next_id().await?,
        user_id: user_id.to_string(),
        visit_date: data.visit_date.trim().to_string(),
        institution: data.institution.trim().to_string(),
        department: data.department.trim().to_string(),
        visit_type: data.visit_type.trim().to_string(),
        disease_code: data.disease_code.trim().to_string(),
        disease_name: data.disease_name.trim().to_string(),
        visit_days: data.visit_days.trim().to_string(),
        total_cost: String::new(),
        benefit_amount: String::new(),
        self_cost: String::new(),
        row_hash: None,
        created_at: Utc::now(),
    };
    visit.row_hash = Some(visit_row_hash(&values_of(&visit)));
    Ok(CareVisitResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        item: repo.add(visit).await?,
    })
}

/// 남의 기록이면 404.
async fn own_or_404(
    repo: &CareVisits,
    user_id: &str,
    visit_id: i64,
) -> Result<CareVisit, AppError> {
    match repo.get(user_id, visit_id).await? {
        Some(visit) => Ok(visit),
        None => Err(AppError::not_found_msg(format!(
            "진찰 기록을 찾을 수 없습니다: {visit_id}"
        ))),
    }
}

/// 진찰 1건을 고친다. 금액·등록시각은 그대로 둔다.
pub async fn update_visit(
    repo: &CareVisits,
    user_id: &str,
    visit_id: i64,
    data: &CareVisitCreate,
) -> Result<CareVisitResponse, AppError> {
    let old = own_or_404(repo, user_id, visit_id).await?;
    if data.visit_date.trim().is_empty()
        || data.institution.trim().is_empty()
        || data.disease_name.trim().is_empty()
    {
        return Err(AppError::invalid_request(
            "날짜·병원·상병명을 모두 입력하세요.",
        ));
    }
    let mut new = CareVisit {
        visit_date: data.visit_date.trim().to_string(),
        institution: data.institution.trim().to_string(),
        department: data.department.trim().to_string(),
        visit_type: data.visit_type.trim().to_string(),
        disease_code: data.disease_code.trim().to_string(),
        disease_name: data.disease_name.trim().to_string(),
        visit_days: data.visit_days.trim().to_string(),
        ..old
    };
    new.row_hash = Some(visit_row_hash(&values_of(&new)));
    Ok(CareVisitResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        item: repo.update(new).await?,
    })
}

/// 진찰 1건을 지운다.
pub async fn delete_visit(
    repo: &CareVisits,
    user_id: &str,
    visit_id: i64,
) -> Result<CareVisitDeleteResponse, AppError> {
    own_or_404(repo, user_id, visit_id).await?;
    repo.delete(user_id, visit_id).await?;
    Ok(CareVisitDeleteResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        deleted_id: visit_id,
    })
}

/// 글자를 n자까지만 둔다 (Python `[:n]`과 같다).
fn trunc_chars(value: &str, n: usize) -> String {
    value.chars().take(n).collect()
}

/// 편집된 진료 행을 저장한다. 같은 진료(날짜·상병)는 한 번만, 빈 상병명·기관 행은 건너뛴다.
pub async fn import_visits(
    repo: &CareVisits,
    user_id: &str,
    rows: &[CareVisitImportRow],
) -> Result<CareVisitImportResponse, AppError> {
    if rows.is_empty() {
        return Err(AppError::invalid_request("저장할 행이 없습니다."));
    }
    // 같은 날짜·상병은 같은 진료로 묶는다. 병원 청구 행을 남기고 약국 청구 행은 합친다
    let mut order: Vec<Vec<String>> = Vec::new();
    let mut groups: HashMap<Vec<String>, Vec<usize>> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        let key = visit_identity(&values_of_row(row));
        if let Some(members) = groups.get_mut(&key) {
            members.push(i);
        } else {
            groups.insert(key.clone(), vec![i]);
            order.push(key);
        }
    }
    let mut kept: Vec<usize> = Vec::new();
    for key in &order {
        let mut members = groups[key].clone();
        members.sort_by_key(|i| (rows[*i].institution.contains("약국"), *i));
        kept.push(members[0]);
    }
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    let mut duplicates = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut seen_identities: HashSet<Vec<String>> = HashSet::new();
    let existing_rows = repo.list(user_id).await?;
    let existing: HashSet<String> = existing_rows
        .iter()
        .filter_map(|v| v.row_hash.clone())
        .collect();
    // 기관·금액이 달라도 같은 진료면 중복으로 본다 (직접 등록 뒤 가져오기)
    let existing_identities: HashSet<Vec<String>> = existing_rows
        .iter()
        .map(values_of)
        .map(|v| visit_identity(&v))
        .collect();
    kept.sort_unstable();
    for i in kept {
        let index = i as i64 + 1;
        let values = values_of_row(&rows[i]);
        let cell = |f: &str| {
            values
                .get(f)
                .map(String::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        };
        if cell("disease_name").is_empty() && cell("institution").is_empty() {
            skipped.push(index);
            continue;
        }
        let digest = visit_row_hash(&values);
        let identity = visit_identity(&values);
        if existing.contains(&digest)
            || seen.contains(&digest)
            || existing_identities.contains(&identity)
            || seen_identities.contains(&identity)
        {
            let label = if cell("disease_name").is_empty() {
                cell("institution")
            } else {
                cell("disease_name")
            };
            duplicates.push(trunc_chars(&label, 200));
            continue;
        }
        seen.insert(digest.clone());
        seen_identities.insert(identity);
        items.push(
            repo.add(CareVisit {
                id: repo.next_id().await?,
                user_id: user_id.to_string(),
                visit_date: cell("visit_date"),
                institution: cell("institution"),
                department: cell("department"),
                visit_type: cell("visit_type"),
                disease_code: cell("disease_code"),
                disease_name: cell("disease_name"),
                visit_days: cell("visit_days"),
                total_cost: cell("total_cost"),
                benefit_amount: cell("benefit_amount"),
                self_cost: cell("self_cost"),
                row_hash: Some(digest),
                created_at: Utc::now(),
            })
            .await?,
        );
    }
    // 묶여서 저장된 진료는 결과에 밝혀 미리보기 행 수와 맞춘다 (이미 있던 진료는 기존 중복 안내만 둔다)
    let saved_identities: HashSet<Vec<String>> = items
        .iter()
        .map(values_of)
        .map(|v| visit_identity(&v))
        .collect();
    for key in &order {
        if groups[key].len() > 1 && saved_identities.contains(key) {
            let mut first = groups[key].clone();
            first.sort_unstable();
            let values = values_of_row(&rows[first[0]]);
            let cell = |f: &str| {
                values
                    .get(f)
                    .map(String::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string()
            };
            let label = if cell("disease_name").is_empty() {
                cell("institution")
            } else {
                cell("disease_name")
            };
            duplicates.push(format!("{} (같은 진료 합침)", trunc_chars(&label, 180)));
        }
    }
    Ok(CareVisitImportResponse {
        disclaimer: crate::schemas::common::default_disclaimer(),
        items,
        skipped,
        duplicates,
    })
}

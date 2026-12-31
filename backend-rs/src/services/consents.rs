//! 민감정보 수집·이용 동의. Python `services/consents.py`의 대응이다.

use chrono::Utc;

use crate::{
    errors::AppError,
    schemas::consents::{ConsentForm, PrivacyConsent},
    services::repos::{
        AnalysisPhotos, CareVisits, ChatHistory, ConsentForms, Consents, Medications,
    },
};

/// 건강정보 저장 동의 하나로 심평원 PDF 가져오기·약 봉투 사진을 함께 받는다.
pub const HEALTH_INFO_KEY: &str = "health_info";

/// DB에서 가장 새 버전의 동의서를 읽는다. 없는 동의서면 404.
pub async fn get_form(forms: &ConsentForms, key: &str) -> Result<ConsentForm, AppError> {
    match forms.get(key).await? {
        Some(form) => Ok(form),
        None => Err(AppError::not_found_msg(format!("없는 동의서예요: {key}"))),
    }
}

/// 지금 버전의 동의서에 동의했는지 (예전 버전에만 동의했으면 False — 다시 받는다).
pub async fn has_consent(
    forms: &ConsentForms,
    repo: &Consents,
    user_id: &str,
    key: &str,
) -> Result<bool, AppError> {
    let version = get_form(forms, key).await?.version;
    Ok(repo.get(user_id, key, &version).await?.is_some())
}

/// 버전을 확인하고 동의 기록을 남긴다. 버전이 다르면 422, 같은 기록이 있으면 그대로 둔다.
pub async fn require_consent(
    forms: &ConsentForms,
    repo: &Consents,
    user_id: &str,
    key: &str,
    version: &str,
) -> Result<PrivacyConsent, AppError> {
    if version != get_form(forms, key).await?.version {
        return Err(AppError::invalid_request(
            "동의서가 바뀌었습니다. 새로 고침 뒤 다시 동의하세요.",
        ));
    }
    if let Some(existing) = repo.get(user_id, key, version).await? {
        return Ok(existing);
    }
    let now = Utc::now();
    repo.add(PrivacyConsent {
        id: repo.next_id().await?,
        user_id: user_id.to_string(),
        consent_key: key.to_string(),
        version: version.to_string(),
        agreed_at: now,
        created_at: now,
    })
    .await
}

/// 동의 철회: 약속대로 저장된 진료·투약 정보와 채팅·알약·약봉투 검색에 올린 사진을 함께 지운다.
/// 없으면 0건으로 성공한다. 대화(글)는 남기고 사진만 지운다.
#[allow(clippy::too_many_arguments)]
pub async fn withdraw_consent(
    forms: &ConsentForms,
    repo: &Consents,
    meds: &Medications,
    visits: &CareVisits,
    user_id: &str,
    key: &str,
    chat: &ChatHistory,
    analysis_photos: &AnalysisPhotos,
) -> Result<(i64, i64, i64, i64), AppError> {
    get_form(forms, key).await?; // 없는 동의서면 404
    let deleted_meds = meds.delete_all(user_id).await?;
    let deleted_visits = visits.delete_all(user_id).await?;
    let uid: i64 = user_id.parse().unwrap_or(0);
    let deleted_photos = chat.delete_user_photos(uid).await?;
    let deleted_analysis = analysis_photos.delete_user(uid).await?;
    repo.delete(user_id, key).await?;
    Ok((
        deleted_meds,
        deleted_visits,
        deleted_photos,
        deleted_analysis,
    ))
}

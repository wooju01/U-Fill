//! 알약·약봉투 검색 화면의 사진 저장. Python `services/analysis_photos.py`의 대응이다.
//!
//! 사진에는 이름·병원·약국이 찍혀 있을 수 있어 건강정보 동의가 없으면 분석하지 않는다
//! (라우터가 분석 전에 `require_photo_consent`).
//! 원본은 남기지 않고 채팅 사진과 같은 모양(바로 세운 긴 쪽 1600px JPEG, EXIF 없음)으로 줄여 저장한다.

use crate::{
    errors::AppError,
    services::{
        consents::{self, HEALTH_INFO_KEY},
        images::shrink_photo,
        repos::{AnalysisPhotos, ConsentForms, Consents},
    },
};

/// 지금 버전의 건강정보 동의가 없으면 403 (화면은 분석 전에 동의서를 먼저 띄운다).
pub async fn require_photo_consent(
    forms: &ConsentForms,
    consents: &Consents,
    user_id: i64,
) -> Result<(), AppError> {
    if !consents::has_consent(forms, consents, &user_id.to_string(), HEALTH_INFO_KEY).await? {
        return Err(AppError::new(
            "CONSENT_REQUIRED",
            "사진을 분석하려면 민감정보(건강정보) 수집·이용에 동의해야 해요.",
            403,
        ));
    }
    Ok(())
}

/// 줄인 사진을 저장한다. 그림으로 읽지 못하거나(없거나) 저장에 실패하면 `false` —
/// 분석 결과는 그대로 보여 준다. 줄이기는 CPU 작업이라 별 스레드에서 한다.
pub async fn save_photo(
    repo: &AnalysisPhotos,
    user_id: i64,
    kind: &str,
    data: Option<&[u8]>,
) -> bool {
    let Some(data) = data else {
        return false;
    };
    if data.is_empty() {
        return false;
    }
    let owned = data.to_vec();
    let shrunk = tokio::task::spawn_blocking(move || shrink_photo(&owned)).await;
    let Ok(Some(small)) = shrunk else {
        return false;
    };
    if let Err(e) = repo.add(user_id, kind, small, "image/jpeg").await {
        tracing::warn!("분석 사진을 저장하지 못함 (kind={kind}): {}", e.code);
        return false;
    }
    true
}

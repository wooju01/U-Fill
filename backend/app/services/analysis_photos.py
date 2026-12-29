"""알약·약봉투 검색 화면의 사진 저장 (사용자 결정 2026-12-29: 새 테이블, 분석 전 동의, 줄인 사진, 지금은 저장만).

사진에는 이름·병원·약국이 찍혀 있을 수 있어 건강정보 동의가 없으면 분석하지 않는다(라우터가 분석 전에 require_photo_consent).
원본은 남기지 않고 채팅 사진과 같은 모양(바로 세운 긴 쪽 1600px JPEG, 촬영 위치 등 EXIF 없음)으로 줄여 저장한다.
"""

import logging

from app.core.exceptions import AppError
from app.repositories.analysis_photos import AnalysisPhotosRepository
from app.repositories.consents import ConsentFormsRepository, ConsentsRepository
from app.services import consents as consent_service
from app.services.chat_photo import shrink_photo

logger = logging.getLogger(__name__)


def require_photo_consent(forms: ConsentFormsRepository, consents: ConsentsRepository, user_id: int) -> None:
    """지금 버전의 건강정보 동의가 없으면 403 (화면은 분석 전에 동의서를 먼저 띄운다)."""
    if not consent_service.has_consent(forms, consents, str(user_id), consent_service.HEALTH_INFO_KEY):
        raise AppError("CONSENT_REQUIRED", "사진을 분석하려면 민감정보(건강정보) 수집·이용에 동의해야 해요.", 403)


def save_photo(repo: AnalysisPhotosRepository, user_id: int, kind: str, data: bytes | None) -> bool:
    """줄인 사진을 저장한다. 그림으로 읽지 못하거나(없거나) 저장에 실패하면 False — 분석 결과는 그대로 보여 준다."""
    if not data:
        return False
    small = shrink_photo(data)
    if small is None:
        return False
    try:
        repo.add(user_id, kind, small)
    except Exception:
        logger.exception("분석 사진을 저장하지 못함 (kind=%s)", kind)
        return False
    return True

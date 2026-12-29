"""민감정보 수집·이용 동의. 저장소는 인자로 받아 FastAPI·DB와 분리한다.

동의서 제목·전문·버전은 DB(consent_forms)에 두고 화면은 GET /api/v1/consents/{key}로 받아 보여 준다
(예전엔 코드와 화면에 버전을 따로 적어 반드시 같게 맞춰야 했다).
새 버전은 행을 추가하면 된다 (코드를 고치지 않음).
"""

import threading
from datetime import datetime, timezone

from app.core.exceptions import AppError, NotFoundError
from app.repositories.care_visits import CareVisitsRepository
from app.repositories.analysis_photos import AnalysisPhotosRepository
from app.repositories.chat_history import ChatHistoryRepository
from app.repositories.consents import ConsentFormsRepository, ConsentsRepository
from app.repositories.medications import MedicationsRepository
from app.schemas.consents import ConsentForm, PrivacyConsent


# 건강정보 저장 동의 하나로 심평원 PDF 가져오기·약 봉투 사진을 함께 받는다 (2026-12-14 합침, 예전 키 hira_pdf_import)
HEALTH_INFO_KEY = "health_info"


def get_form(forms: ConsentFormsRepository, consent_key: str) -> ConsentForm:
    """DB에서 가장 새 버전의 동의서를 읽는다. 없는 동의서면 404."""
    form = forms.get(consent_key)
    if form is None:
        raise NotFoundError(f"없는 동의서예요: {consent_key}")
    return form


def has_consent(
    forms: ConsentFormsRepository, repo: ConsentsRepository, user_id: str, consent_key: str
) -> bool:
    """지금 버전의 동의서에 동의했는지 (예전 버전에만 동의했으면 False — 다시 받는다)."""
    return repo.get(user_id, consent_key, get_form(forms, consent_key).version) is not None


_add_lock = threading.Lock()


def require_consent(
    forms: ConsentFormsRepository,
    repo: ConsentsRepository,
    user_id: str,
    consent_key: str,
    version: str,
) -> PrivacyConsent:
    """버전을 확인하고 동의 기록을 남긴다. 버전이 다르면 422, 같은 기록이 있으면 그대로 둔다."""
    if version != get_form(forms, consent_key).version:
        raise AppError("INVALID_REQUEST", "동의서가 바뀌었습니다. 새로 고침 뒤 다시 동의하세요.", 422)
    with _add_lock:
        existing = repo.get(user_id, consent_key, version)
        if existing is not None:
            return existing
        now = datetime.now(timezone.utc)
        return repo.add(
            PrivacyConsent(
                id=repo.next_id(),
                user_id=user_id,
                consent_key=consent_key,
                version=version,
                agreed_at=now,
                created_at=now,
            )
        )


def withdraw_consent(
    forms: ConsentFormsRepository,
    repo: ConsentsRepository,
    meds_repo: MedicationsRepository,
    visits_repo: CareVisitsRepository,
    user_id: str,
    consent_key: str,
    chat_history: ChatHistoryRepository | None = None,
    analysis_photos: AnalysisPhotosRepository | None = None,
) -> dict:
    """동의 철회: 약속대로 저장된 진료·투약 정보와 채팅·알약·약봉투 검색에 올린 사진을 함께 지운다. 없으면 0건으로 성공한다.

    채팅은 대화(글)는 남기고 사진만 지운다 (동의서 2026-12-16 버전: 철회 시 채팅에 올린 사진 삭제).
    """
    get_form(forms, consent_key)  # 없는 동의서면 404
    with _add_lock:
        deleted_meds = meds_repo.delete_all(user_id)
        deleted_visits = visits_repo.delete_all(user_id)
        deleted_photos = chat_history.delete_user_photos(int(user_id)) if chat_history is not None else 0
        deleted_analysis = analysis_photos.delete_user(int(user_id)) if analysis_photos is not None else 0
        repo.delete(user_id, consent_key)
    return {
        "deleted_medications": deleted_meds,
        "deleted_visits": deleted_visits,
        "deleted_chat_photos": deleted_photos,
        "deleted_analysis_photos": deleted_analysis,
    }

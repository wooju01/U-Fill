"""민감정보 수집·이용 동의. 저장소는 인자로 받아 FastAPI·DB와 분리한다."""

import threading
from datetime import datetime, timezone

from app.core.exceptions import AppError
from app.repositories.consents import ConsentsRepository
from app.schemas.consents import PrivacyConsent

# 동의서 버전 (시행일). frontend/src/api/hiraFormat.js의 CONSENT_VERSION과 반드시 같다.
CURRENT_CONSENT_VERSION = "2026-12-10"

# 약 가져오기 동의 항목 키
HIRA_PDF_IMPORT_KEY = "hira_pdf_import"

_add_lock = threading.Lock()


def require_consent(
    repo: ConsentsRepository,
    profile_id: str,
    consent_key: str,
    version: str,
) -> PrivacyConsent:
    """버전을 확인하고 동의 기록을 남긴다. 버전이 다르면 422, 같은 기록이 있으면 그대로 둔다."""
    if version != CURRENT_CONSENT_VERSION:
        raise AppError("INVALID_REQUEST", "동의서가 바뀌었습니다. 새로 고침 뒤 다시 동의하세요.", 422)
    with _add_lock:
        existing = repo.get(profile_id, consent_key, version)
        if existing is not None:
            return existing
        now = datetime.now(timezone.utc)
        return repo.add(
            PrivacyConsent(
                id=repo.next_id(),
                profile_id=profile_id,
                consent_key=consent_key,
                version=version,
                agreed_at=now,
                created_at=now,
            )
        )

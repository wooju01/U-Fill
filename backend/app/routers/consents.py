"""민감정보 동의서 보기·동의하기. 로그인이 필요하며 사용자별로 기록한다."""

from fastapi import APIRouter, Depends

from app.dependencies import (
    analysis_photos_repo_dep,
    care_visits_repo_dep,
    chat_history_repo_dep,
    consent_forms_repo_dep,
    consents_repo_dep,
    current_user_dep,
    medications_repo_dep,
)
from app.repositories.care_visits import CareVisitsRepository
from app.repositories.analysis_photos import AnalysisPhotosRepository
from app.repositories.chat_history import ChatHistoryRepository
from app.repositories.consents import ConsentFormsRepository, ConsentsRepository
from app.repositories.medications import MedicationsRepository
from app.schemas.auth import UserPublic
from app.schemas.consents import ConsentAgreeRequest, ConsentStatus, ConsentWithdrawResponse
from app.services import consents as service

router = APIRouter(prefix="/api/v1/consents", tags=["민감정보 동의"])


def _status(forms: ConsentFormsRepository, repo: ConsentsRepository, user_id: str, key: str) -> ConsentStatus:
    form = service.get_form(forms, key)
    return ConsentStatus(
        key=form.key, version=form.version, title=form.title, intro=form.intro, text=form.text,
        caution_key=form.caution_key, caution_text=form.caution_text,
        agreed=service.has_consent(forms, repo, user_id, key),
    )


@router.get("/{key}", response_model=ConsentStatus)
def consent_status(
    key: str,
    forms: ConsentFormsRepository = Depends(consent_forms_repo_dep),
    repo: ConsentsRepository = Depends(consents_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> ConsentStatus:
    """동의서 전문과 지금 버전에 동의했는지. 동의했으면 화면은 동의서 창을 건너뛴다."""
    return _status(forms, repo, str(user.id), key)


@router.post("/{key}", response_model=ConsentStatus)
def agree(
    key: str,
    body: ConsentAgreeRequest,
    forms: ConsentFormsRepository = Depends(consent_forms_repo_dep),
    repo: ConsentsRepository = Depends(consents_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> ConsentStatus:
    """동의 기록을 남긴다 (이미 있으면 그대로). 보여 준 버전이 지금 버전과 다르면 422."""
    service.require_consent(forms, repo, str(user.id), key, body.version.strip())
    return _status(forms, repo, str(user.id), key)


@router.delete("/{key}", response_model=ConsentWithdrawResponse)
def withdraw(
    key: str,
    forms: ConsentFormsRepository = Depends(consent_forms_repo_dep),
    repo: ConsentsRepository = Depends(consents_repo_dep),
    meds_repo: MedicationsRepository = Depends(medications_repo_dep),
    visits_repo: CareVisitsRepository = Depends(care_visits_repo_dep),
    chat_history: ChatHistoryRepository = Depends(chat_history_repo_dep),
    analysis_photos: AnalysisPhotosRepository = Depends(analysis_photos_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> ConsentWithdrawResponse:
    """동의 철회: 동의 기록과 저장된 진료·투약 정보, 채팅·알약·약봉투 검색에 올린 사진을 함께 지운다. 복구할 수 없다."""
    counts = service.withdraw_consent(forms, repo, meds_repo, visits_repo, str(user.id), key, chat_history, analysis_photos)
    return ConsentWithdrawResponse(key=key, agreed=False, **counts)

"""민감정보 동의서 보기·동의하기. 로그인이 필요하며 사용자별로 기록한다."""

from fastapi import APIRouter, Depends

from app.dependencies import consents_repo_dep, current_user_dep
from app.repositories.consents import ConsentsRepository
from app.schemas.auth import UserPublic
from app.schemas.consents import ConsentAgreeRequest, ConsentStatus
from app.services import consents as service

router = APIRouter(prefix="/api/v1/consents", tags=["민감정보 동의"])


def _status(repo: ConsentsRepository, user_id: str, key: str) -> ConsentStatus:
    form = service.get_form(key)
    return ConsentStatus(
        key=form.key, version=form.version, title=form.title, text=form.text,
        agreed=service.has_consent(repo, user_id, key),
    )


@router.get("/{key}", response_model=ConsentStatus)
def consent_status(
    key: str,
    repo: ConsentsRepository = Depends(consents_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> ConsentStatus:
    """동의서 전문과 지금 버전에 동의했는지. 동의했으면 화면은 동의서 창을 건너뛴다."""
    return _status(repo, str(user.id), key)


@router.post("/{key}", response_model=ConsentStatus)
def agree(
    key: str,
    body: ConsentAgreeRequest,
    repo: ConsentsRepository = Depends(consents_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> ConsentStatus:
    """동의 기록을 남긴다 (이미 있으면 그대로). 보여 준 버전이 지금 버전과 다르면 422."""
    service.require_consent(repo, str(user.id), key, body.version.strip())
    return _status(repo, str(user.id), key)

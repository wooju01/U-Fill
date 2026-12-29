"""알약 사진으로 약 찾기 — 화면이 ① 겉모습 → ② 각인 → ③ 약 찾기를 차례로 부른다.

건강정보 동의가 있어야 ①을 하고, ①이 끝나면 보기용으로 줄인 앞·뒷면 사진을 analysis_photos에 남긴다 (2026-12-29 사용자 결정).
화면은 자른 알약과 함께 원래 사진(브라우저에서 줄인 것)을 front_photo·back_photo로 보낸다. 없으면 자른 알약을 남긴다.

각인을 사용자가 고치면 ③만 다시 부른다 (AI를 다시 부르지 않음).
"""

from collections.abc import Callable
from datetime import datetime, timezone

from fastapi import APIRouter, BackgroundTasks, Depends, File, Form, UploadFile

from app.dependencies import (
    analysis_photos_repo_dep,
    consent_forms_repo_dep,
    consents_repo_dep,
    current_user_dep,
    pill_refresher_dep,
    pill_repo_dep,
    vision_dep,
)
from app.providers.vision.base import VisionProvider
from app.repositories.analysis_photos import AnalysisPhotosRepository
from app.repositories.consents import ConsentFormsRepository, ConsentsRepository
from app.repositories.pill_identities import PillIdentitiesRepository
from app.routers._image import MAX_IMAGE_BYTES, check_image
from app.schemas.auth import UserPublic
from app.schemas.pill import PillCandidatesRequest, PillCandidatesResponse, PillImprintResponse, PillLookResponse
from app.services import analysis_photos as photo_store
from app.services import pill_photo as service

router = APIRouter(prefix="/api/v1/pills", tags=["알약 사진으로 약 찾기"])


def _photos(front: UploadFile, back: UploadFile | None) -> tuple[bytes, bytes | None]:
    front_data = check_image(front, front.file.read(MAX_IMAGE_BYTES + 1))
    back_data = check_image(back, back.file.read(MAX_IMAGE_BYTES + 1)) if back and back.filename else None
    return front_data, back_data


# async가 아닌 def: AI가 읽는 동안(모델을 올리거나 채팅 답을 기다리면 더 걸림) 다른 요청을 막지 않게 스레드에서 돈다
@router.post("/look", response_model=PillLookResponse)
def read_look(
    front: UploadFile = File(..., description="알약 앞면 사진 — 알약 한 알만 자른 것"),
    back: UploadFile | None = File(None, description="알약 뒷면 사진 (선택)"),
    front_photo: UploadFile | None = File(None, description="앞면 원래 사진 (자르기 전, 저장용 — 보기용으로 줄여 저장)"),
    back_photo: UploadFile | None = File(None, description="뒷면 원래 사진 (선택, 저장용)"),
    vision: VisionProvider = Depends(vision_dep),
    photos: AnalysisPhotosRepository = Depends(analysis_photos_repo_dep),
    consents: ConsentsRepository = Depends(consents_repo_dep),
    forms: ConsentFormsRepository = Depends(consent_forms_repo_dep),
    user: UserPublic = Depends(current_user_dep),
) -> PillLookResponse:
    """① 겉모습(모양·색·분할선·제형, Qwen3.5-4B). 끝나면 앞·뒷면 사진을 줄여 저장한다."""
    photo_store.require_photo_consent(forms, consents, user.id)
    front_data, back_data = _photos(front, back)
    full_front, full_back = _photos(front_photo, back_photo) if front_photo and front_photo.filename else (None, None)
    result = service.read_look(vision, front_data, back_data)
    photo_store.save_photo(photos, user.id, "pill_front", full_front or front_data)
    photo_store.save_photo(photos, user.id, "pill_back", full_back or (back_data if not full_front else None))
    return result


@router.post("/imprint", response_model=PillImprintResponse)
def read_imprint(
    front: UploadFile = File(..., description="알약 앞면 사진 — 알약 한 알만 자른 것 (여기서는 저장하지 않음, ①에서 저장)"),
    back: UploadFile | None = File(None, description="알약 뒷면 사진 (선택)"),
    front_turned: bool = Form(False, description="앞면을 알약 기울기만큼 세워 보냈는지 (글자가 거꾸로일 수 있음)"),
    back_turned: bool = Form(False, description="뒷면을 세워 보냈는지"),
    vision: VisionProvider = Depends(vision_dep),
) -> PillImprintResponse:
    """② 각인(Qwen3.5-4B)."""
    return service.read_imprint(vision, *_photos(front, back), front_turned, back_turned)


@router.post("/candidates", response_model=PillCandidatesResponse)
def find_candidates(
    body: PillCandidatesRequest,
    background: BackgroundTasks,
    repo: PillIdentitiesRepository = Depends(pill_repo_dep),
    # 마지막으로 받은 지 7일이 지났을 때 뒤에서 낱알식별 정보를 다시 받는 함수 (mock이거나 키가 없으면 None)
    refresh: Callable[[], None] | None = Depends(pill_refresher_dep),
) -> PillCandidatesResponse:
    """③ 약 찾기 (AI 없음, 식약처 낱알식별 정보)."""
    result = service.search(repo, body.front, body.back, datetime.now(timezone.utc), refresh is not None)
    if result.refreshing and refresh:
        background.add_task(refresh)
    return result

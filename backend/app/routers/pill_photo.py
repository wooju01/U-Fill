"""알약 사진으로 약 찾기 — 화면이 ① 겉모습 → ② 각인 → ③ 약 찾기를 차례로 부른다. 사진은 저장하지 않는다.

각인을 사용자가 고치면 ③만 다시 부른다 (AI를 다시 부르지 않음).
"""

from collections.abc import Callable
from datetime import datetime, timezone

from fastapi import APIRouter, BackgroundTasks, Depends, File, Form, UploadFile

from app.dependencies import pill_refresher_dep, pill_repo_dep, vision_dep
from app.providers.vision.base import VisionProvider
from app.repositories.pill_identities import PillIdentitiesRepository
from app.routers._image import MAX_IMAGE_BYTES, check_image
from app.schemas.pill import PillCandidatesRequest, PillCandidatesResponse, PillImprintResponse, PillLookResponse
from app.services import pill_photo as service

router = APIRouter(prefix="/api/v1/pills", tags=["알약 사진으로 약 찾기"])


def _photos(front: UploadFile, back: UploadFile | None) -> tuple[bytes, bytes | None]:
    front_data = check_image(front, front.file.read(MAX_IMAGE_BYTES + 1))
    back_data = check_image(back, back.file.read(MAX_IMAGE_BYTES + 1)) if back and back.filename else None
    return front_data, back_data


# async가 아닌 def: AI가 읽는 동안(모델을 올리거나 채팅 답을 기다리면 더 걸림) 다른 요청을 막지 않게 스레드에서 돈다
@router.post("/look", response_model=PillLookResponse)
def read_look(
    front: UploadFile = File(..., description="알약 앞면 사진 — 알약 한 알만 자른 것 (저장하지 않음)"),
    back: UploadFile | None = File(None, description="알약 뒷면 사진 (선택, 저장하지 않음)"),
    vision: VisionProvider = Depends(vision_dep),
) -> PillLookResponse:
    """① 겉모습(모양·색·분할선·제형, Qwen3.5-4B)."""
    return service.read_look(vision, *_photos(front, back))


@router.post("/imprint", response_model=PillImprintResponse)
def read_imprint(
    front: UploadFile = File(..., description="알약 앞면 사진 — 알약 한 알만 자른 것 (저장하지 않음)"),
    back: UploadFile | None = File(None, description="알약 뒷면 사진 (선택, 저장하지 않음)"),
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

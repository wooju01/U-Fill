"""알약 사진으로 약 찾기 (앞면 필수, 뒷면 선택). 사진은 저장하지 않는다."""

from collections.abc import Callable
from datetime import datetime, timezone

from fastapi import APIRouter, BackgroundTasks, Depends, File, UploadFile

from app.dependencies import pill_refresher_dep, pill_repo_dep, vision_dep
from app.providers.vision.base import VisionProvider
from app.repositories.pill_identities import PillIdentitiesRepository
from app.routers._image import MAX_IMAGE_BYTES, check_image
from app.schemas.pill import PillIdentifyResponse
from app.services import pill_photo as service

router = APIRouter(prefix="/api/v1/pills", tags=["알약 사진으로 약 찾기"])


# async가 아닌 def: 사진 한 장에 CPU로 약 90초 걸려 다른 요청을 막지 않게 스레드에서 돈다
@router.post("/identify", response_model=PillIdentifyResponse)
def identify_pill(
    background: BackgroundTasks,
    front: UploadFile = File(..., description="알약 앞면 사진 (저장하지 않음)"),
    back: UploadFile | None = File(None, description="알약 뒷면 사진 (선택, 저장하지 않음)"),
    vision: VisionProvider = Depends(vision_dep),
    repo: PillIdentitiesRepository = Depends(pill_repo_dep),
    # 일치도가 낮을 때 뒤에서 낱알식별 정보를 다시 받는 함수 (mock이거나 키가 없으면 None)
    refresh: Callable[[], None] | None = Depends(pill_refresher_dep),
) -> PillIdentifyResponse:
    front_data = check_image(front, front.file.read(MAX_IMAGE_BYTES + 1))
    back_data = check_image(back, back.file.read(MAX_IMAGE_BYTES + 1)) if back and back.filename else None
    result = service.identify_pill(vision, repo, front_data, back_data, datetime.now(timezone.utc), refresh is not None)
    if result.refreshing and refresh:
        background.add_task(refresh)
    return result

"""F01 개인 복약 정보 등록·조회."""

from fastapi import APIRouter, Depends

from app.dependencies import my_meds_repo_dep, profile_id_dep, public_data_dep
from app.providers.public_data.base import PublicDataClient
from app.schemas.my_meds import MyMedCreate, MyMedListResponse, MyMedResponse
from app.services import my_meds as service
from app.repositories.my_meds import MyMedsRepository

router = APIRouter(prefix="/api/v1/my-meds", tags=["F01 내 약 목록"])


@router.get("", response_model=MyMedListResponse)
def list_my_meds(
    repo: MyMedsRepository = Depends(my_meds_repo_dep),
    profile_id: str = Depends(profile_id_dep),
) -> MyMedListResponse:
    return service.list_my_meds(repo, profile_id)


@router.post("", response_model=MyMedResponse, status_code=201)
def add_my_med(
    body: MyMedCreate,
    repo: MyMedsRepository = Depends(my_meds_repo_dep),
    client: PublicDataClient = Depends(public_data_dep),
    profile_id: str = Depends(profile_id_dep),
) -> MyMedResponse:
    return service.add_my_med(repo, client, profile_id, body)

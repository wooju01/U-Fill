"""F01 개인 복약 정보 등록·조회."""

from fastapi import APIRouter, Depends

from app.api.deps import my_meds_store_dep, profile_id_dep, public_data_dep
from app.providers.public_data.base import PublicDataClient
from app.schemas.my_meds import MyMedCreate, MyMedListResponse, MyMedResponse
from app.services import my_meds as service
from app.services.my_meds import MyMedsStore

router = APIRouter(prefix="/api/v1/my-meds", tags=["F01 내 약 목록"])


@router.get("", response_model=MyMedListResponse)
def list_my_meds(
    store: MyMedsStore = Depends(my_meds_store_dep),
    profile_id: str = Depends(profile_id_dep),
) -> MyMedListResponse:
    return service.list_my_meds(store, profile_id)


@router.post("", response_model=MyMedResponse, status_code=201)
def add_my_med(
    body: MyMedCreate,
    store: MyMedsStore = Depends(my_meds_store_dep),
    client: PublicDataClient = Depends(public_data_dep),
    profile_id: str = Depends(profile_id_dep),
) -> MyMedResponse:
    return service.add_my_med(store, client, profile_id, body)

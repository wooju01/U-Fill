"""F01 개인 복약 정보. 저장소는 인자로 받아 FastAPI·DB와 분리한다."""

from datetime import datetime, timezone

from app.core.exceptions import NotFoundError
from app.providers.public_data.base import PublicDataClient
from app.repositories.my_meds import MyMedsRepository
from app.schemas.my_meds import MyMed, MyMedCreate, MyMedListResponse, MyMedResponse


def list_my_meds(repo: MyMedsRepository, profile_id: str) -> MyMedListResponse:
    return MyMedListResponse(profile_id=profile_id, items=repo.list(profile_id))


def add_my_med(repo: MyMedsRepository, client: PublicDataClient, profile_id: str, data: MyMedCreate) -> MyMedResponse:
    drug = client.get_drug(data.drug_id)
    if drug is None:
        raise NotFoundError(f"약을 찾을 수 없습니다: {data.drug_id}")
    med = MyMed(
        id=repo.next_id(),
        profile_id=profile_id,
        drug_id=drug.id,
        drug_name=drug.product_name,
        time_slots=data.time_slots,
        memo=data.memo,
        created_at=datetime.now(timezone.utc),
    )
    return MyMedResponse(item=repo.add(med))

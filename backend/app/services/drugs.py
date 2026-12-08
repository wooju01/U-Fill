"""F02 사람 / F03 동물 / F04 건강기능식품 약 정보 조회."""

from app.core.exceptions import NotFoundError
from app.providers.public_data.base import PublicDataClient
from app.schemas.drugs import DrugDetailResponse, DrugKind, DrugListResponse, DrugSummary


def search_drugs(client: PublicDataClient, kind: DrugKind, query: str) -> DrugListResponse:
    items = [DrugSummary.model_validate(d.model_dump()) for d in client.search_drugs(kind, query)]
    return DrugListResponse(kind=kind, query=query, total=len(items), items=items)


def get_drug_detail(client: PublicDataClient, kind: DrugKind, drug_id: int) -> DrugDetailResponse:
    drug = client.get_drug(drug_id)
    if drug is None or drug.kind != kind:
        raise NotFoundError(f"약을 찾을 수 없습니다: {drug_id}")
    return DrugDetailResponse(item=drug)

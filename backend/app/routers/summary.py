"""F12 복용 상태 2~3줄 요약."""

from fastapi import APIRouter, Depends

from app.dependencies import llm_dep, my_meds_repo_dep, profile_id_dep, public_data_dep
from app.providers.llm.base import LLMProvider
from app.providers.public_data.base import PublicDataClient
from app.schemas.summary import SummaryResponse
from app.services import summary as service
from app.repositories.my_meds import MyMedsRepository

router = APIRouter(prefix="/api/v1/summary", tags=["F12 복용 요약"])


@router.get("", response_model=SummaryResponse)
def summary(
    repo: MyMedsRepository = Depends(my_meds_repo_dep),
    client: PublicDataClient = Depends(public_data_dep),
    llm: LLMProvider = Depends(llm_dep),
    profile_id: str = Depends(profile_id_dep),
) -> SummaryResponse:
    return service.summarize(repo, client, llm, profile_id)

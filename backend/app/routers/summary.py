"""F12 복용 요약. 로그인이 필요하며 사용자별로 분리된다."""

from fastapi import APIRouter, Depends

from app.dependencies import current_user_dep, llm_dep, medications_repo_dep, public_data_dep
from app.providers.llm.base import LLMProvider
from app.providers.public_data.base import PublicDataClient
from app.schemas.auth import UserPublic
from app.schemas.summary import SummaryResponse
from app.services import summary as service
from app.repositories.medications import MedicationsRepository

router = APIRouter(prefix="/api/v1/summary", tags=["F12 복용 요약"])


@router.get("", response_model=SummaryResponse)
def summary(
    repo: MedicationsRepository = Depends(medications_repo_dep),
    client: PublicDataClient = Depends(public_data_dep),
    llm: LLMProvider = Depends(llm_dep),
    user: UserPublic = Depends(current_user_dep),
) -> SummaryResponse:
    return service.summarize(repo, client, llm, str(user.id))

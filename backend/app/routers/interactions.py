"""F08 병용금기 + F09 효능군 중복 경고 (같은 응답). 약 정보는 우리 약 데이터, 판정 근거는 식약처 DUR."""

from fastapi import APIRouter, Depends

from app.dependencies import drugs_repo_dep, dur_lookups_dep, llm_dep
from app.providers.llm.base import LLMProvider
from app.repositories.drugs import DrugsRepository
from app.schemas.interactions import InteractionRequest, InteractionResponse
from app.services import interactions as service
from app.services.interactions import DurLookups

router = APIRouter(prefix="/api/v1/interactions", tags=["F08·F09 조합 경고"])


@router.post("", response_model=InteractionResponse)
def check(
    body: InteractionRequest,
    drugs: DrugsRepository = Depends(drugs_repo_dep),
    dur: DurLookups = Depends(dur_lookups_dep),
    llm: LLMProvider = Depends(llm_dep),
) -> InteractionResponse:
    return service.check_interactions(drugs, dur, llm, body.drug_ids, body.explain)

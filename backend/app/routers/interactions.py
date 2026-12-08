"""F08 병용금기 + F09 효능군 중복 경고 (같은 응답)."""

from fastapi import APIRouter, Depends

from app.dependencies import llm_dep, public_data_dep
from app.providers.llm.base import LLMProvider
from app.providers.public_data.base import PublicDataClient
from app.schemas.interactions import InteractionRequest, InteractionResponse
from app.services import interactions as service

router = APIRouter(prefix="/api/v1/interactions", tags=["F08·F09 조합 경고"])


@router.post("", response_model=InteractionResponse)
def check(
    body: InteractionRequest,
    client: PublicDataClient = Depends(public_data_dep),
    llm: LLMProvider = Depends(llm_dep),
) -> InteractionResponse:
    return service.check_interactions(client, llm, body.drug_ids)

"""F08 병용금기 + F09 효능군 중복. 판정은 rules/interaction_rules.py, AI는 설명만."""

from app.core.exceptions import NotFoundError
from app.providers.llm.base import LLMProvider
from app.providers.public_data.base import PublicDataClient
from app.rules.interaction_rules import MedItem, find_contraindications, find_efficacy_duplicates
from app.schemas.interactions import ContraindicationWarning, DuplicateWarning, InteractionResponse

_SYSTEM = "아래 DUR 판정 결과를 쉬운 말로 설명하라. 복용 중단·변경을 권하지 말고 전문가 상담을 안내하라."


def to_med_items(client: PublicDataClient, drug_ids: list[int]) -> list[MedItem]:
    items = []
    for drug_id in drug_ids:
        drug = client.get_drug(drug_id)
        if drug is None:
            raise NotFoundError(f"약을 찾을 수 없습니다: {drug_id}")
        items.append(MedItem(drug.product_name, tuple(drug.ingredients), drug.efficacy_group))
    return items


def check_interactions(client: PublicDataClient, llm: LLMProvider, drug_ids: list[int]) -> InteractionResponse:
    items = to_med_items(client, drug_ids)
    rules = client.get_dur_rules()
    contra = [
        ContraindicationWarning(
            drug_a=h.item_a, drug_b=h.item_b, ingredient_a=h.ingredient_a,
            ingredient_b=h.ingredient_b, description=h.description, source=h.source,
        )
        for h in find_contraindications(items, rules)
    ]
    dups = [
        DuplicateWarning(efficacy_group=h.efficacy_group, drugs=list(h.item_names),
                         description=h.description, source=h.source)
        for h in find_efficacy_duplicates(items, rules)
    ]
    if contra or dups:
        explanation = llm.generate(_SYSTEM, f"병용금기 {len(contra)}건, 효능군 중복 {len(dups)}건")
    else:
        explanation = "등록된 규칙에서 확인된 경고가 없습니다."
    return InteractionResponse(contraindications=contra, duplicates=dups, explanation=explanation)

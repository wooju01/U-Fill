"""F12 복용 상태 2~3줄 요약. 숫자·경고는 규칙으로 계산하고, AI는 마지막 한 줄만 만든다."""

from app.providers.llm.base import LLMProvider
from app.providers.public_data.base import PublicDataClient
from app.rules.interaction_rules import find_contraindications, find_efficacy_duplicates
from app.schemas.summary import SummaryResponse
from app.services.interactions import to_med_items
from app.repositories.medications import MedicationsRepository
from app.services.schedule import SLOT_ORDER

_SYSTEM = "복용 현황을 한 문장으로 부드럽게 정리하라. 의학적 판단은 하지 마라."


def summarize(repo: MedicationsRepository, client: PublicDataClient, llm: LLMProvider, profile_id: str) -> SummaryResponse:
    meds = repo.list(profile_id)
    if not meds:
        return SummaryResponse(profile_id=profile_id, med_count=0, lines=["등록된 약이 없습니다."])

    used_slots = [s for s in SLOT_ORDER if any(s in m.time_slots for m in meds)]
    if used_slots:
        lines = [f"등록된 약 {len(meds)}개를 {', '.join(used_slots)}에 복용하고 있습니다."]
    else:
        # 가져온 약은 시간대가 없어 조제일자 기준으로만 센다
        lines = [f"등록된 약 {len(meds)}개가 있습니다."]

    items = to_med_items(client, sorted({m.drug_id for m in meds if m.drug_id is not None}))
    rules = client.get_dur_rules()
    warn = len(find_contraindications(items, rules)) + len(find_efficacy_duplicates(items, rules))
    lines.append(f"조합 확인 결과 경고 {warn}건이 있습니다." if warn else "등록된 규칙에서 확인된 조합 경고는 없습니다.")

    lines.append(llm.generate(_SYSTEM, lines[0]))
    return SummaryResponse(profile_id=profile_id, med_count=len(meds), lines=lines)

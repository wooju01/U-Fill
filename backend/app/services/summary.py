"""F12 복용 상태 2~3줄 요약. 숫자·경고는 규칙으로 계산하고, AI는 마지막 한 줄만 만든다."""

import re
from datetime import date, datetime, timedelta

from app.core.exceptions import error_stage
from app.providers.llm.base import LLMProvider
from app.repositories.drugs import DrugsRepository
from app.repositories.medications import MedicationsRepository
from app.schemas.summary import SummaryResponse
from app.schemas.medications import Medication
from app.services.interactions import DurLookups, judge
from app.services.schedule import SLOT_ORDER

_SYSTEM = "복용 현황을 한 문장으로 부드럽게 정리하라. 의학적 판단은 하지 마라."


def is_current(med: Medication, today: date) -> bool:
    """오늘 먹는 약인지. 조제일자가 없으면(직접 등록) 먹는 중으로 보고, 있으면 조제일부터 복용일수 동안만.

    가져온 약은 지난 처방이 모두 쌓여 있어, 몇 년 전 약끼리 조합 경고가 나오지 않게 한다. 복용일수가 없으면 조제일 하루.
    """
    if not med.dispense_date.strip():
        return True
    digits = re.sub(r"\D", "", med.dispense_date)
    try:
        start = datetime.strptime(digits[:8], "%Y%m%d").date()
    except ValueError:
        return False
    days = int(d) if (d := re.sub(r"\D", "", med.days_total)) else 1
    return start <= today < start + timedelta(days=max(days, 1))


def summarize(
    repo: MedicationsRepository, drugs: DrugsRepository, dur: DurLookups, llm: LLMProvider, profile_id: str,
    today: date | None = None,
) -> SummaryResponse:
    meds = repo.list(profile_id)
    if not meds:
        return SummaryResponse(profile_id=profile_id, med_count=0, lines=["등록된 약이 없습니다."])

    used_slots = [s for s in SLOT_ORDER if any(s in m.time_slots for m in meds)]
    if used_slots:
        lines = [f"등록된 약 {len(meds)}개를 {', '.join(used_slots)}에 복용하고 있습니다."]
    else:
        # 가져온 약은 시간대가 없어 조제일자 기준으로만 센다
        lines = [f"등록된 약 {len(meds)}개가 있습니다."]

    # 조합 경고는 조합 경고 화면(F08·F09)과 같은 판정 (약 데이터 + 식약처 DUR), 오늘 먹는 약끼리만
    current = [m for m in meds if is_current(m, today or date.today())]
    if len(current) < 2:
        line = "지금 먹는 약이 2개보다 적어 조합 경고는 확인하지 않았습니다."
    else:
        j = judge(drugs, dur, sorted({m.drug_id for m in current if m.drug_id is not None}), missing_ok=True)
        warn = len(j.contraindications) + len(j.duplicates) + len(j.same_ingredients)
        # 약 데이터와 연결되지 않은 약(가져오기에서 못 찾은 약 등)도 확인하지 못한 약으로 센다
        unchecked = len(j.unchecked) + len({m.drug_name for m in current if m.drug_id is None})
        if warn:
            line = f"지금 먹는 약 {len(current)}개의 조합 확인 결과 경고 {warn}건이 있습니다."
        else:
            line = f"지금 먹는 약 {len(current)}개에서 식약처 DUR로 확인된 조합 경고는 없습니다."
        if unchecked:
            line += f" 약 {unchecked}개는 확인하지 못했습니다."
    lines.append(line)

    with error_stage("복용 요약 문장"):
        lines.append(llm.generate(_SYSTEM, lines[0]))
    return SummaryResponse(profile_id=profile_id, med_count=len(meds), lines=lines)
